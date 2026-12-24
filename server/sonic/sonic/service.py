"""The running service: keeps the store in step with Navidrome, analyses what is new, and
keeps the in-memory index current for the HTTP layer."""

from __future__ import annotations

import base64
import json
from collections import Counter
import logging
import os
import sqlite3
import subprocess
import threading
import time
import urllib.request
import zlib

import numpy as np

from . import alike, duplicates, imports, library, lrclib, lyricsfile, opinions, serverplays, smooth, taste as taste_store
from .standing import Standing
from .twin import Twins
from . import lyrics as lyric_files
from .config import ANALYSIS_VERSION, MODEL_NAME, MODEL_URL, Config
from .index import Index, bucket_levels, stored_levels
from .lyrics import LyricIndex
from .about import SongAbout
from .catalog import Catalog, GrabRelay
from .flags import AboutFlags
from .record_about import RecordAbout
from .words import Readings, Translations
from .radar import Radar
from .search_meanings import SearchMeanings
from .shows import Shows
from .spectrogram import Spectrograms
from . import wordsync
from .wordsync import WordTimings
from .store import Store
from .taste import TasteStore
from .video import Videos
from .addresses import also_at

log = logging.getLogger("sonic")

# Each holds about 280 MB while it runs the network, and compose.yaml allows the service 6 GB.
MOST_BEAT_THREADS = 12
BEAT_BATCH = 200
NO_ANSWER = json.dumps({"error": "no answer from the worker"})


class Service:
    def __init__(self, config: Config):
        self.config = config
        self.store = Store(config.database)
        self.taste = TasteStore(config.data_dir / "taste.db")
        self.opinions = TasteStore(config.data_dir / "opinions.db", opinions.KINDS, opinions.EVENT_BYTES)
        self.radar = Radar(config.navidrome_db, config.data_dir / "radar.json")
        self.shows = Shows(config.ticketmaster_key, config.shows_place, config.shows_radius,
                           self.radar.artists, config.data_dir / "shows.json")
        self.word_timings = WordTimings(config.data_dir / "word-timings.db")
        self.song_about = SongAbout(config.data_dir)
        self.record_about = RecordAbout(config.data_dir)
        self.about_flags = AboutFlags(config.data_dir)
        self.songs: dict = {}
        self._duplicates: tuple[float, list] | None = None
        self._loudness: tuple[float, float | None] | None = None
        self.index = Index(self.store.rows())
        self.lyrics = LyricIndex([])
        self.readings = Readings()
        self.translations = Translations(config.data_dir, config.ollama, config.translate_model)
        self.search_meanings = SearchMeanings(config.data_dir, config.navidrome_db)
        threading.Thread(target=self.search_meanings.run_forever, name="search-meanings", daemon=True).start()
        self.videos = Videos(config.data_dir)
        self.spectrograms = Spectrograms(config.data_dir / "spectrograms", config.analyser)
        self.standing = Standing(config.data_dir, config.navidrome_db)
        self.twins = Twins(config.data_dir, config.navidrome_db, self.standing)
        self.catalog = Catalog(self.videos, lambda: list(self.songs.values()), self.artist_mbid)
        self.grab = GrabRelay(config.grab_url)
        self.analysing = False
        self._done = 0
        self._last_refresh = 0.0
        self.library_tracks = 0
        self.last_sync: float | None = None
        self._wake = threading.Event()


    def status(self) -> dict:
        counts = self.store.counts()
        return {
            "tracks": counts["tracks"],
            "analysed": counts["analysed"],
            "failed": counts["failed"],
            "indexed": len(self.index),
            "analysing": self.analysing,
            "model": MODEL_NAME,
            "version": ANALYSIS_VERSION,
            "lastSync": self.last_sync,
            "alsoAt": also_at(self.config.also_at),
        }

    def levels(self, track_id: str, points: int) -> dict | None:
        blob = self.store.levels(track_id)
        readings = None if blob is None else stored_levels(blob)
        if readings is None:
            return None
        return {"id": track_id, "hop": 0.1, "levels": bucket_levels(readings, points)}

    def smooth(self, ids: list[str], start: str | None = None, seed: int | None = None) -> dict:
        """`ids` in Smooth Shuffle's order (`smooth`): each next song the best fit for the one
        before, from the next few dozen of a plain shuffle."""
        features = self.store.features(ids)
        index = self.index
        songs, unknown = [], []
        for track_id in ids:
            row = features.get(track_id)
            if row is None:
                unknown.append(track_id)
                continue
            bpm, key, scale, loudness, confidence = row
            at = index.row.get(track_id)
            songs.append(smooth.Song(
                id=track_id, bpm=bpm, key=key, scale=scale, loudness=loudness,
                artist=None if at is None else (index.track_artist[at] or index.artist[at]),
                vector=None if at is None else index.unit[at], confidence=confidence,
            ))
        return {"ids": smooth.order(songs, unknown, start=start, seed=seed), "known": len(songs)}

    def analysis(self, track_id: str) -> dict | None:
        """Everything the analysis found for a track (the Rust worker's document). 404
        until analysed by a worker that makes one."""
        blob = self.store.analysis(track_id)
        return None if blob is None else json.loads(zlib.decompress(blob))

    def served_analysis(self, track_id: str, detail: bool = False) -> dict | None:
        """The analysis document as the apps get it, with what the library around it says
        under `library`: its average loudness, and the track's other copies of its recording.
        With `detail`, for a player that shows it, its spectrogram is the detailed one
        (`Spectrograms`) when the worker can make it."""
        document = self.analysis(track_id)
        if document is None:
            return None
        path = self.store.path(track_id) if detail else None
        picture = self.spectrograms.detail(track_id, path) if path else None
        if picture is not None:
            document["spectrogram"] = picture
        if "bandwidth" not in document and (check := self.bandwidth(track_id)) is not None:
            document["bandwidth"] = {"reach": check["reach"]}
        if self._loudness is None or time.time() - self._loudness[0] > 600:
            self._loudness = (time.time(), self.store.loudness_average())
        document["library"] = {
            "loudnessAverage": None if self._loudness[1] is None else round(self._loudness[1], 2),
            "copies": [
                {"id": copy_id, "title": title, "artist": artist, "album": album,
                 "format": os.path.splitext(path)[1].lstrip(".").upper()}
                for copy_id, title, artist, album, path in self.store.copies(track_id)
            ],
        }
        return document

    def voices(self) -> dict:
        """Which tracks are mostly without a voice, for the apps' instrumental filter."""
        ids, known = self.store.voices()
        return {"instrumental": ids, "known": known}

    def backfill_voices(self) -> None:
        done = backfill_voices(self.store)
        if done:
            log.info("voices taken from %d stored analyses", done)
        done = backfill_prints(self.store)
        if done:
            log.info("fingerprints taken from %d stored analyses", done)
            self.find_same_recordings()
        done = self.check_bandwidth()
        if done:
            log.info("spectrum checked for %d tracks analysed before the check", done)

    def check_bandwidth(self) -> int:
        """The spectrum check (`music-analyse bandwidth`) for the tracks analysed before it was
        part of the analysis, a batch at a time at the lowest CPU priority; returns how many
        were checked. One the worker cannot read is kept with its error, not tried again."""
        done = 0
        while rows := self.store.bandwidth_missing(200):
            try:
                output = self._ask_worker(rows, "bandwidth", str(self.config.workers))
            except (OSError, subprocess.SubprocessError) as error:
                log.warning("could not check the spectrum of %d tracks: %s", len(rows), error)
                return done
            checked = bandwidth_rows(output)
            answered = {track_id for _, track_id in checked}
            checked += [(NO_ANSWER, track_id) for track_id, _ in rows if track_id not in answered]
            self.store.set_bandwidth(checked)
            done += len(checked)
        return done

    def _ask_worker(self, rows: list[tuple[str, str]], *arguments: str) -> str:
        lines = "".join(json.dumps({"id": track_id, "path": path}) + "\n" for track_id, path in rows)
        return subprocess.run([str(self.config.analyser), *arguments], input=lines, capture_output=True, text=True,
                              timeout=3600, preexec_fn=_lowest_priority, check=True).stdout

    def find_end_beats(self) -> None:
        network = self.config.beat_network
        if not network.exists():
            log.warning("no beat network at %s: fades use the beats of the whole track", network)
            return
        threads = min(self.config.workers, MOST_BEAT_THREADS)
        done = 0
        while not self._wake.is_set() and (rows := self.store.end_beats_missing(BEAT_BATCH)):
            try:
                output = self._ask_worker(rows, "end-beats", str(network), str(threads))
            except (OSError, subprocess.SubprocessError) as error:
                log.warning("could not find the beats at the ends of %d tracks: %s", len(rows), error)
                return
            found = {track_id: answer for answer, track_id in worker_rows(output, "endBeats")}
            self.store.set_end_beats([(found.get(track_id, NO_ANSWER), track_id) for track_id, _ in rows])
            done += len(rows)
            log.info("beats at the ends of %d tracks", done)

    def bandwidth(self, track_id: str) -> dict | None:
        """`GET /v1/tracks/<id>/bandwidth`: `{id, reach}`, where the track's spectrum stops; None
        until it has been checked, or when its file could not be read."""
        stored = self.store.bandwidth(track_id)
        check = json.loads(stored) if stored else None
        if not isinstance(check, dict) or "reach" not in check:
            return None
        return {"id": track_id, "reach": check["reach"]}

    def find_same_recordings(self) -> None:
        """The copies of one recording across the library, by their fingerprints
        (`music-analyse duplicates`), kept for `/v1/tracks/duplicates`."""
        tracks = self.store.prints()
        if not tracks:
            return
        lines = "".join(
            json.dumps({"id": track_id, "seconds": seconds, "fingerprint": base64.b64encode(words).decode()}) + "\n"
            for track_id, seconds, words in tracks
        )
        started = time.time()
        try:
            done = subprocess.run([str(self.config.analyser), "duplicates"], input=lines, capture_output=True,
                                  text=True, timeout=3600, preexec_fn=_lowest_priority, check=True)
            groups = json.loads(done.stdout)["groups"]
        except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
            log.warning("could not look for copies of one recording: %s", error)
            return
        self.store.set_same_recordings(groups)
        log.info("%d recordings with more than one copy (%d tracks) in %.0f s", len(groups),
                 sum(len(g) for g in groups), time.time() - started)

    def same_recordings(self) -> dict:
        """The copies of one recording, each group with each copy's title and artist."""
        return {"groups": [[{"id": track_id, "title": title, "artist": artist} for track_id, title, artist in group]
                           for group in self.store.same_recordings()]}

    def short_tracks(self) -> dict:
        """Tracks whose audio ends well before the length the library gives them."""
        return {"items": [
            {"id": track_id, "title": title, "artist": artist, "album": album, "path": path,
             "listed": listed, "heard": round(heard, 2)}
            for track_id, title, artist, album, path, listed, heard in self.store.short()
        ]}

    def alike(self, track_id: str, limit: int = 12) -> dict | None:
        """More like this (`alike`): the nearest by sound, in order with the tempo and the
        key, each with why. 404 until the track is analysed."""
        near = self.index.similar(track_id, limit=60)
        if near is None:
            return None
        features = self.store.features([track_id] + [hit.id for hit in near])
        mine = features.get(track_id) or (None, None, None)
        return {"items": alike.ordered(mine, [(hit.id, hit.distance) for hit in near], features, limit)}

    def rhythm(self, track_id: str) -> dict | None:
        row = self.store.rhythm(track_id)
        if row is None:
            return None
        bpm, confidence, beats, key, scale, strength, duration, loudness, stored = row
        ends = json.loads(stored) if stored else {}
        sections = (self.analysis(track_id) or {}).get("sections") or []
        return {
            "id": track_id,
            "sectionStarts": [round(section["start"], 3) for section in sections[1:]],
            "startBeats": ends["start"]["beats"] if "start" in ends else None,
            "endBeats": ends["end"]["beats"] if "end" in ends else None,
            "startDownbeats": ends["start"]["downbeats"] if "start" in ends else [],
            "endDownbeats": ends["end"]["downbeats"] if "end" in ends else [],
            "bpm": None if bpm is None else round(bpm, 2),
            "confidence": None if confidence is None else round(confidence, 3),
            "beats": [] if beats is None else [round(float(t), 3) for t in np.frombuffer(beats, dtype=np.float32)],
            "key": key,
            "scale": scale,
            "keyStrength": None if strength is None else round(strength, 3),
            "duration": duration,
            "loudness": loudness,
        }

    def save_lyrics(self, body: dict) -> dict:
        """Lyrics fixed in the app, into the song's file: see `lyricsfile`. Raises
        `lyricsfile.Refused`."""
        fix = lyricsfile.request(body)
        lyricsfile.check_admin(self.config.navidrome_url, fix.auth)
        song = library.locate(self.config, fix.track_id)
        if song is None:
            raise lyricsfile.Refused(404, "The music server doesn't know this song.")
        changed = lyricsfile.write(song.path, fix.original, fix.synced, fix.lines)
        log.info("lyrics saved into %s: %s", fix.track_id, ", ".join(changed))
        if not any(name.endswith("beside the song") for name in changed):
            lyricsfile.ask_scan(self.config.navidrome_url, fix.auth)
        self._index_lyrics(fix.track_id, song, lyricsfile.lrc(fix.lines))
        timed = bool(fix.lines) and all(line.start is not None for line in fix.lines)
        self.word_timings.set_line_source(fix.track_id, "manual" if timed else None)
        return {"ok": True, "changed": changed}

    def save_words(self, body: dict) -> dict:
        """`POST /v1/lyrics/words/save {id, lines, auth}`: words timed by hand in the apps, kept
        before LRCLIB's (`wordsync`). Each line `{start, end, text, words: [{start, end, text}]}`,
        in milliseconds from the song's start. Raises `lyricsfile.Refused`."""
        track_id = body.get("id")
        if not isinstance(track_id, str) or not 0 < len(track_id) <= 64:
            raise lyricsfile.Refused(400, "id must be a song id")
        auth = body.get("auth")
        if not isinstance(auth, dict) or not all(isinstance(auth.get(key), str) and auth.get(key) for key in "uts"):
            raise lyricsfile.Refused(401, "Sign in to the server to save word timing.")
        lines = wordsync.checked(body.get("lines"))
        lyricsfile.check_admin(self.config.navidrome_url, {key: auth[key] for key in "uts"})
        self.word_timings.save_manual(track_id, lines)
        log.info("word timing by hand saved for %s: %d lines", track_id, len(lines))
        return {"ok": True, "lines": len(lines)}

    def find_lyrics(self, body: dict) -> dict:
        """`POST /v1/lyrics/find {id, auth}`: LRCLIB's lyrics for a song with none, written
        beside it as a `.lrc` (`lrclib`). Raises `lyricsfile.Refused`."""
        track_id = body.get("id")
        if not isinstance(track_id, str) or not 0 < len(track_id) <= 64:
            raise lyricsfile.Refused(400, "id must be a song id")
        auth = body.get("auth")
        if not isinstance(auth, dict) or not all(isinstance(auth.get(key), str) and auth.get(key) for key in "uts"):
            raise lyricsfile.Refused(401, "Sign in to the server to find lyrics.")
        auth = {key: auth[key] for key in "uts"}
        lyricsfile.check_admin(self.config.navidrome_url, auth)
        song = library.locate(self.config, track_id)
        if song is None:
            raise lyricsfile.Refused(404, "The music server doesn't know this song.")
        found, lines = lrclib.save_for(song.path, song.title, song.artist, song.album, song.duration)
        if found is None:
            log.info("lyrics for %s: none on LRCLIB", track_id)
            return {"found": False, "instrumental": False}
        if found.instrumental:
            log.info("lyrics for %s: instrumental on LRCLIB", track_id)
            return {"found": False, "instrumental": True}
        log.info("lyrics for %s: %d lines from LRCLIB, %s", track_id, len(lines), "timed" if found.synced else "not timed")
        self._index_lyrics(track_id, song, found.text)
        self.word_timings.set_line_source(track_id, "lrclib" if found.synced else None)
        return {
            "found": True,
            "synced": found.synced,
            "lines": [{"start": start, "value": value} if found.synced else {"value": value} for start, value in lines],
        }

    def artist_mbid(self, artist_id: str) -> str | None:
        """An artist's MusicBrainz id as Navidrome has it from the tags, or None."""
        connection = sqlite3.connect(f"file:{self.config.navidrome_db}?mode=ro", uri=True)
        try:
            row = connection.execute("select mbz_artist_id from artist where id = ?", (artist_id,)).fetchone()
        finally:
            connection.close()
        return (row[0] or None) if row else None

    def server_plays(self, after: int, user: str, limit: int) -> dict:
        """Navidrome's own play log, a page at a time (`serverplays`). Read straight from the
        live database, read-only: a page is one indexed query, not worth a 170 MB copy."""
        connection = sqlite3.connect(f"file:{self.config.navidrome_db}?mode=ro", uri=True)
        try:
            return serverplays.page(connection, after, user, limit)
        finally:
            connection.close()

    def rated(self, user: str) -> dict:
        """Everything with stars in Navidrome (`opinions.rated`), read-only from the live database."""
        connection = sqlite3.connect(f"file:{self.config.navidrome_db}?mode=ro", uri=True)
        try:
            return {"items": opinions.rated(connection, user)}
        finally:
            connection.close()

    def server_plays_summary(self, user: str) -> dict:
        """How many plays the server's log holds and how long they ran (`serverplays.summary`)."""
        connection = sqlite3.connect(f"file:{self.config.navidrome_db}?mode=ro", uri=True)
        try:
            return serverplays.summary(connection, user)
        finally:
            connection.close()

    def import_history(self, blob: bytes, name: str) -> dict:
        """A YouTube (Takeout) or Apple Music (data export) history read into the taste log, where
        every app takes it in (`imports`). Raises imports.Unreadable for anything else."""
        source, plays, counts = imports.read(blob, name)
        connection = sqlite3.connect(f"file:{self.config.navidrome_db}?mode=ro", uri=True)
        try:
            library = imports.Library(connection)
        finally:
            connection.close()
        events, matched = imports.events(source, plays, library)
        added = 0
        for start in range(0, len(events), taste_store.BATCH):
            added += self.taste.add(f"import-{source}", events[start:start + taste_store.BATCH])["added"]
        times = [event["at"] for event in events]
        return {"source": source, "plays": len(events), "matched": matched, "added": added,
                "first": min(times) if times else None, "last": max(times) if times else None, **counts}

    def duplicate_albums(self) -> dict:
        """Albums in both libraries, side by side (`duplicates`); worked out at most every
        ten minutes, as it reads a copy of the whole database."""
        if self._duplicates is None or time.time() - self._duplicates[0] > 600:
            with library._snapshot(self.config) as connection:
                self._duplicates = (time.time(), duplicates.find(connection))
        pairs = self._duplicates[1]
        return {"items": pairs, "count": len(pairs)}

    def words(self, track_id: str) -> dict | None:
        """When each word of the song's lyrics is sung, from LRCLIB (`wordsync`); None for
        a song unknown, or with no word timing to be had."""
        song = self.songs.get(track_id)
        if song is None:
            located = library.locate(self.config, track_id)
            if located is None:
                return None
            title, artist, duration = located.title, located.artist, located.duration
        else:
            title, artist, duration = song.title, song.artist, song.duration
        lines = self.word_timings.answer(track_id, title, artist, duration)
        return None if lines is None else {"id": track_id, "lines": lines}

    def timing_sources(self, track_id: str) -> dict:
        """`GET /v1/lyrics/<id>/timing`: where the song's line and word timing came from
        (`wordsync.WordTimings.sources`)."""
        return {"id": track_id, **self.word_timings.sources(track_id)}

    def about(self, track_id: str, refresh: bool = False, stored_only: bool = False) -> dict | None:
        """What the song is about (`about`): quoted background, Genius's notes on lines, and the summary
        written ahead of time; None for a song unknown."""
        song = self.songs.get(track_id)
        if song is None:
            song = library.locate(self.config, track_id)
            if song is None:
                return None
        language = None
        try:
            language = json.loads((self.translations.songs / f"{track_id}.json").read_text()).get("language")
        except (OSError, ValueError, AttributeError):
            pass
        answer = self.song_about.answer(track_id, song.title, song.artist, song.album, language, refresh, stored_only)
        return None if answer is None else self._flagged("song", answer)

    def album_about(self, album_id: str, refresh: bool = False, name: str = "", artist: str = "",
                    stored_only: bool = False) -> dict | None:
        """What the album is about (`record_about`): its Genius and Wikipedia background and the summary written
        ahead of time. Named as the library names it; the app's names only for an album newer than the last pass."""
        tracks = [track for track in self.songs.values() if track.album_id == album_id]
        if tracks:
            name = tracks[0].album
            artist = Counter(t.album_artist or t.artist for t in tracks).most_common(1)[0][0]
        if not name.strip():
            return None
        answer = self.record_about.answer("album", album_id, name, artist, refresh, stored_only=stored_only)
        return None if answer is None else self._flagged("album", answer)

    def artist_about(self, artist_id: str, refresh: bool = False, name: str = "") -> dict | None:
        """Who the artist is (`record_about`), as `album_about`. An album artist's id, or a track artist's."""
        names = Counter(t.album_artist for t in self.songs.values() if t.artist_id == artist_id and t.album_artist)
        if not names:
            names = Counter(t.artist for t in self.songs.values() if t.track_artist_id == artist_id and t.artist)
        if names:
            name = names.most_common(1)[0][0]
        if not name.strip():
            return None
        # a few of the artist's most played songs, to tell them from a namesake on Genius
        theirs = sorted((t for t in self.songs.values() if artist_id in (t.artist_id, t.track_artist_id)),
                        key=lambda t: -t.plays)
        titles = tuple(dict.fromkeys(t.title for t in theirs if t.title))[:3]
        return self._flagged("artist", self.record_about.answer("artist", artist_id, name, refresh=refresh,
                                                                titles=titles))

    def _flagged(self, kind: str, answer: dict) -> dict:
        """An About answer with its open flag (`flags`), so the app shows it as flagged."""
        flag = self.about_flags.state(kind, answer["id"])
        if flag:
            answer["flagged"] = flag
        return answer

    def _index_lyrics(self, track_id: str, song, text: str) -> None:
        """Lyrics just written, into the search at once rather than at the next pass."""
        track = lyric_files.from_text(track_id, song.title, song.artist, text)
        if track is not None:
            self.lyrics = self.lyrics.with_track(track)


    def run_forever(self) -> None:
        """Sync, analyse everything pending, rebuild the index; then wait for the next
        resync (or a nudge) and do it again."""
        self._ensure_model()
        while True:
            try:
                self.sync()
                self.analyse_pending()
                self.find_same_recordings()
                self.find_end_beats()
            except Exception:  # noqa: BLE001 — keep serving whatever the library does
                log.exception("analysis pass failed")
            self._wake.wait(timeout=self.config.resync_hours * 3600)
            self._wake.clear()

    def nudge(self) -> None:
        self._wake.set()

    def sync(self) -> None:
        tracks, lyric_tracks = library.read_with_lyrics(self.config)
        self.songs = {track.id: track for track in tracks}
        # The tags' lyrics at once on a first start, while the files beside the songs are
        # read: that is minutes the first time, and a search meanwhile finds something.
        if not len(self.lyrics):
            self.lyrics = LyricIndex(lyric_tracks)
        added, changed, removed = self.store.sync(tracks)
        self.library_tracks = len(tracks)
        self.last_sync = time.time()
        log.info("library: %d tracks (%d new, %d changed, %d gone)", len(tracks), added, changed, removed)
        if removed or changed:
            self.refresh_index()
        self.lyrics = LyricIndex(lyric_files.with_sidecars(tracks, lyric_tracks, self.config.data_dir / "lyric-files.db"))
        log.info("lyrics: %d tracks", len(self.lyrics))

    def analyse_pending(self) -> None:
        """Every track waiting, through the Rust worker (`music-analyse serve`): one process
        on as many threads as the config says, at the lowest CPU priority, answering a line
        per track as each finishes.

        A file can still take the worker down with it. Then the tracks it was holding are
        run again one at a time, and the one that stops its worker alone is marked as having
        crashed the analyser; the rest are analysed."""
        jobs = self.store.pending()
        if not jobs:
            return
        threads = self.config.workers
        log.info("analysing %d tracks on %d threads", len(jobs), threads)
        self.analysing = True
        self._done = 0
        self._last_refresh = time.time()
        try:
            left = self._run(jobs, len(jobs), threads)
            if left:
                log.warning("the analyser stopped; trying %d tracks one at a time", len(left))
                for job in left:
                    if self._run([job], len(jobs), 1):
                        self.store.save({"id": job[0], "error": "crashed the analyser"})
                        log.warning("%s: crashed the analyser", job[0])
        finally:
            self.analysing = False
            self.refresh_index()
            log.info("analysis pass finished: %d tracks", self._done)

    def _run(self, jobs: list, total: int, threads: int) -> list:
        """Runs `jobs` through one worker, saving each result as it comes. The jobs left
        without a result when it stopped."""
        process = subprocess.Popen(
            [str(self.config.analyser), "serve", str(self.config.model), str(threads)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1,
            preexec_fn=_lowest_priority,
        )

        def feed():
            try:
                for track_id, path, duration in jobs:
                    process.stdin.write(json.dumps({"id": track_id, "path": path, "duration": duration}) + "\n")
                process.stdin.close()
            except OSError:
                pass

        threading.Thread(target=feed, name="analysis jobs", daemon=True).start()
        saved = set()
        for line in process.stdout:
            result = stored_result(json.loads(line))
            if "id" not in result:
                log.warning("analyser: %s", result.get("error"))
                continue
            self.store.save(result)
            saved.add(result["id"])
            self._done += 1
            if "error" in result:
                log.warning("%s: %s", result["id"], result["error"])
            # New vectors join the index every couple of minutes, so the service is
            # useful long before the first pass over a big library finishes.
            if time.time() - self._last_refresh > 120:
                self.refresh_index()
                self._last_refresh = time.time()
                log.info("analysed %d of %d", self._done, total)
        process.wait()
        return [job for job in jobs if job[0] not in saved]

    def refresh_index(self) -> None:
        self.index = Index(self.store.rows())

    def _ensure_model(self) -> None:
        if self.config.model.exists():
            return
        self.config.model.parent.mkdir(parents=True, exist_ok=True)
        log.info("downloading %s", MODEL_URL)
        partial = self.config.model.with_suffix(".part")
        urllib.request.urlretrieve(MODEL_URL, partial)
        partial.rename(self.config.model)


def _lowest_priority() -> None:
    """In the worker's process before it starts: the least CPU priority there is."""
    os.nice(19)


def stored_result(result: dict) -> dict:
    """A worker's line as the store keeps it: the binary columns from base64, and the
    document compressed."""
    if "error" in result:
        return result
    out = dict(result)
    for name in ("vector", "levels", "beats"):
        if out.get(name) is not None:
            out[name] = base64.b64decode(out[name])
    if out.get("analysis") is not None:
        out["voice"], out["instrumental"] = voice_of(out["analysis"])
        out["print"] = print_of(out["analysis"])
        if isinstance(out["analysis"].get("bandwidth"), dict):
            out["bandwidth"] = json.dumps(out["analysis"]["bandwidth"], separators=(",", ":"))
        out["analysis"] = zlib.compress(json.dumps(out["analysis"], separators=(",", ":")).encode(), 6)
    return out


def bandwidth_rows(output: str) -> list[tuple[str, str]]:
    return worker_rows(output, "bandwidth")


def worker_rows(output: str, name: str) -> list[tuple[str, str]]:
    rows = []
    for line in output.splitlines():
        try:
            answer = json.loads(line)
        except ValueError:
            continue
        if not isinstance(answer, dict) or not isinstance(answer.get("id"), str):
            continue
        found = answer[name] if isinstance(answer.get(name), dict) else {"error": str(answer.get("error"))}
        rows.append((json.dumps(found, separators=(",", ":")), answer["id"]))
    return rows


def backfill_voices(store) -> int:
    """Takes the voice from the documents stored before it had a column of its own; returns
    how many were read."""
    done = 0
    while rows := store.voices_missing(500):
        values = []
        for track_id, blob in rows:
            voice, instrumental = voice_of(json.loads(zlib.decompress(blob)))
            # -1: read, and the document has no voice detection, so it is not read again.
            values.append((voice, -1 if instrumental is None else instrumental, track_id))
        store.set_voices(values)
        done += len(values)
    return done


def print_of(document: dict) -> bytes:
    """The fingerprint's words from an analysis document; empty when it has none."""
    data = (document.get("fingerprint") or {}).get("data")
    return base64.b64decode(data) if isinstance(data, str) else b""


def backfill_prints(store) -> int:
    """Takes the fingerprint from the documents stored before it had a column of its own;
    returns how many were read."""
    done = 0
    while rows := store.prints_missing(500):
        store.set_prints([(print_of(json.loads(zlib.decompress(blob))), track_id) for track_id, blob in rows])
        done += len(rows)
    return done


def voice_of(document: dict) -> tuple[float | None, int | None]:
    """(the part with a voice, 1 when mostly without one) from an analysis document; both
    None when it has no voice detection."""
    vocals = document.get("vocals")
    if not isinstance(vocals, dict) or not isinstance(vocals.get("instrumental"), bool):
        return None, None
    share = vocals.get("share")
    return (float(share) if isinstance(share, (int, float)) else None), int(vocals["instrumental"])
