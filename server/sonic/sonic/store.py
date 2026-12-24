"""Everything the service knows, on disk: one row per Navidrome track."""

from __future__ import annotations

import sqlite3
import threading
import time
from pathlib import Path

from .config import ANALYSIS_VERSION
from .index import stored_levels
from .library import LibraryTrack

SCHEMA = """
create table if not exists tracks (
    id text primary key,
    path text not null,
    album_id text not null default '',
    artist_id text not null default '',
    track_artist_id text not null default '',
    title text not null default '',
    artist text not null default '',
    album text not null default '',
    duration real not null default 0,
    year integer not null default 0,
    plays integer not null default 0,
    fingerprint text not null default '',
    vector blob,
    levels blob,
    loudness real,
    lra real,
    analysed_at real,
    version integer,
    error text
);

create table if not exists same_recording (
    id text primary key,
    grp integer not null
);
"""

COLUMNS = {
    "bpm": "real",
    "beat_confidence": "real",
    "beats": "blob",
    "key": "text",
    "scale": "text",
    "key_strength": "real",
    "analysis": "blob",
    # How long the audio decoded to, where `duration` is the length the library gives.
    "heard": "real",
    "voice": "real",
    "instrumental": "integer",
    "print": "blob",
    "bandwidth": "text",
    "end_beats": "text",
}


class Store:
    def __init__(self, path: Path):
        path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.Lock()
        self._db = sqlite3.connect(path, check_same_thread=False)
        self._db.execute("pragma journal_mode = wal")
        self._db.executescript(SCHEMA)
        existing = {row[1] for row in self._db.execute("pragma table_info(tracks)")}
        for name, kind in COLUMNS.items():
            if name not in existing:
                self._db.execute(f"alter table tracks add column {name} {kind}")
        self._db.commit()

    def sync(self, tracks: list[LibraryTrack]) -> tuple[int, int, int]:
        """Makes the table match the library: new tracks added, metadata refreshed, gone
        tracks removed, and a changed file's results cleared so it is analysed again.
        Returns (added, changed, removed)."""
        with self._lock:
            known = {row[0]: row[1] for row in self._db.execute("select id, fingerprint from tracks")}
            seen = set()
            added = changed = 0
            for track in tracks:
                seen.add(track.id)
                metadata = (track.path, track.album_id, track.artist_id, track.track_artist_id, track.title,
                            track.artist, track.album, track.duration, track.year, track.plays, track.fingerprint)
                if track.id not in known:
                    added += 1
                    self._db.execute(
                        "insert into tracks (path, album_id, artist_id, track_artist_id, title, artist, album, "
                        "duration, year, plays, fingerprint, id) values (?,?,?,?,?,?,?,?,?,?,?,?)",
                        (*metadata, track.id),
                    )
                else:
                    # A fingerprint from before they described the audio ("size:updated_at")
                    # says nothing about it: take the new one without analysing again.
                    legacy = not known[track.id].startswith("audio:")
                    reset = ", vector = null, levels = null, analysed_at = null, error = null, end_beats = null" \
                        if known[track.id] != track.fingerprint and not legacy else ""
                    if reset:
                        changed += 1
                    self._db.execute(
                        "update tracks set path=?, album_id=?, artist_id=?, track_artist_id=?, title=?, artist=?, "
                        f"album=?, duration=?, year=?, plays=?, fingerprint=? {reset} where id=?",
                        (*metadata, track.id),
                    )
            gone = [track_id for track_id in known if track_id not in seen]
            self._db.executemany("delete from tracks where id = ?", [(track_id,) for track_id in gone])
            self._db.commit()
            return added, changed, len(gone)

    def pending(self) -> list[tuple[str, str, float]]:
        """Tracks still to analyse, as worker jobs. An error is retried when the file changes
        or the analysis version moves on; an old analysis version is analysed again."""
        with self._lock:
            return list(self._db.execute(
                "select id, path, duration from tracks "
                "where (analysed_at is null and error is null) or coalesce(version, 0) < ? "
                "order by album_id, id",
                (ANALYSIS_VERSION,),
            ))

    def requeue_unreadable_levels(self) -> int:
        """Marks every track whose stored loudness has a reading that is not a finite
        number to be analysed again, and returns how many. Version 0 is older than any
        analysis, so `pending` takes them up while the old vector, beats and key go on
        being served; only the levels were wrong."""
        with self._lock:
            broken = [(track_id,) for track_id, blob in
                      self._db.execute("select id, levels from tracks where levels is not null")
                      if stored_levels(blob) is None]
            self._db.executemany("update tracks set version = 0 where id = ?", broken)
            self._db.commit()
            return len(broken)

    def save(self, result: dict) -> None:
        with self._lock:
            if "error" in result:
                self._db.execute("update tracks set error = ?, analysed_at = null, version = ? where id = ?",
                                 (result["error"], ANALYSIS_VERSION, result["id"]))
            else:
                self._db.execute(
                    "update tracks set vector=?, levels=?, loudness=?, lra=?, heard=?, analysed_at=?, "
                    "version=?, error=null, bpm=?, beat_confidence=?, beats=?, key=?, scale=?, key_strength=?, "
                    "analysis=?, voice=?, instrumental=?, print=?, bandwidth=? where id=?",
                    (result["vector"], result["levels"], result["loudness"], result["lra"],
                     result["duration"], time.time(), ANALYSIS_VERSION,
                     result.get("bpm"), result.get("beat_confidence"), result.get("beats"),
                     result.get("key"), result.get("scale"), result.get("key_strength"),
                     result.get("analysis"), result.get("voice"), result.get("instrumental"), result.get("print"),
                     result.get("bandwidth"), result["id"]),
                )
            self._db.commit()

    def counts(self) -> dict:
        with self._lock:
            total, analysed, failed = self._db.execute(
                "select count(*), count(analysed_at), count(error) from tracks"
            ).fetchone()
            return {"tracks": total, "analysed": analysed, "failed": failed}

    def rows(self) -> list[tuple]:
        """Everything the in-memory index needs, for analysed tracks with a vector."""
        with self._lock:
            return list(self._db.execute(
                "select id, album_id, artist_id, track_artist_id, title, artist, plays, vector from tracks "
                "where vector is not null"
            ))

    def rhythm(self, track_id: str) -> tuple | None:
        with self._lock:
            return self._db.execute(
                "select bpm, beat_confidence, beats, key, scale, key_strength, coalesce(heard, duration), loudness, "
                "end_beats from tracks "
                "where id = ? and analysed_at is not null",
                (track_id,),
            ).fetchone()

    def voices(self) -> tuple[list[str], int]:
        """The ids of the tracks mostly without a voice, and how many tracks are known either way."""
        with self._lock:
            ids = [row[0] for row in self._db.execute("select id from tracks where instrumental = 1 order by id")]
            known = self._db.execute("select count(*) from tracks where instrumental in (0, 1)").fetchone()[0]
            return ids, known

    def voices_missing(self, limit: int) -> list[tuple[str, bytes]]:
        """Analysed tracks whose voice was not taken from their document yet."""
        with self._lock:
            return list(self._db.execute(
                "select id, analysis from tracks where analysis is not null and instrumental is null limit ?",
                (limit,),
            ))

    def set_voices(self, rows: list[tuple[float | None, int | None, str]]) -> None:
        with self._lock:
            self._db.executemany("update tracks set voice = ?, instrumental = ? where id = ?", rows)
            self._db.commit()

    def loudness_average(self) -> float | None:
        """The analysed tracks' average integrated loudness, LUFS."""
        with self._lock:
            return self._db.execute(
                "select avg(loudness) from tracks where loudness is not null and analysed_at is not null"
            ).fetchone()[0]

    def path(self, track_id: str) -> str | None:
        """Where the track's file is, as the worker reads it."""
        with self._lock:
            row = self._db.execute("select path from tracks where id = ?", (track_id,)).fetchone()
        return None if row is None else row[0]

    def copies(self, track_id: str) -> list[tuple[str, str, str, str, str]]:
        """(id, title, artist, album, path) of the track's other copies of its recording."""
        with self._lock:
            return list(self._db.execute(
                "select t.id, t.title, t.artist, t.album, t.path from same_recording a "
                "join same_recording b on b.grp = a.grp join tracks t on t.id = b.id "
                "where a.id = ? and b.id != a.id order by t.album, t.id",
                (track_id,),
            ))

    def prints_missing(self, limit: int) -> list[tuple[str, bytes]]:
        """Analysed tracks whose fingerprint was not taken from their document yet."""
        with self._lock:
            return list(self._db.execute(
                "select id, analysis from tracks where analysis is not null and print is null limit ?", (limit,)
            ))

    def set_prints(self, rows: list[tuple[bytes, str]]) -> None:
        with self._lock:
            self._db.executemany("update tracks set print = ? where id = ?", rows)
            self._db.commit()

    def prints(self) -> list[tuple[str, float, bytes]]:
        """(id, seconds heard, fingerprint words) of every track with a fingerprint."""
        with self._lock:
            return list(self._db.execute(
                "select id, coalesce(heard, duration), print from tracks where length(print) > 0 order by id"
            ))

    def set_same_recordings(self, groups: list[list[str]]) -> None:
        """The copies of one recording, as the last search found them, replacing the earlier ones."""
        with self._lock:
            self._db.execute("delete from same_recording")
            self._db.executemany("insert into same_recording (id, grp) values (?, ?)",
                                 [(track_id, number) for number, group in enumerate(groups) for track_id in group])
            self._db.commit()

    def same_recordings(self) -> list[list[tuple[str, str, str]]]:
        """Each group's (id, title, artist), the groups and their members in order."""
        with self._lock:
            rows = list(self._db.execute(
                "select s.grp, t.id, t.title, t.artist from same_recording s join tracks t on t.id = s.id "
                "order by s.grp, t.id"
            ))
        groups: dict[int, list] = {}
        for number, track_id, title, artist in rows:
            groups.setdefault(number, []).append((track_id, title, artist))
        return [members for members in groups.values() if len(members) > 1]

    def short(self) -> list[tuple]:
        """(id, title, artist, album, path, duration, heard) of every track whose audio ends
        more than five seconds and five percent before the length the library gives it: a
        file cut off, which plays only that far."""
        with self._lock:
            return list(self._db.execute(
                "select id, title, artist, album, path, duration, heard from tracks "
                "where heard is not null and duration - heard > max(5, duration * 0.05) "
                "order by artist, album, title"
            ))

    def features(self, ids: list[str]) -> dict[str, tuple]:
        """(bpm, key, scale, loudness, beat confidence) of each analysed track among `ids`, for
        Smooth Shuffle."""
        found: dict[str, tuple] = {}
        unique = list(dict.fromkeys(ids))
        with self._lock:
            for start in range(0, len(unique), 900):
                chunk = unique[start:start + 900]
                marks = ",".join("?" * len(chunk))
                for row in self._db.execute(
                    f"select id, bpm, key, scale, loudness, beat_confidence from tracks "
                    f"where analysed_at is not null and id in ({marks})",
                    chunk,
                ):
                    found[row[0]] = tuple(row[1:])
        return found

    def bandwidth_missing(self, limit: int) -> list[tuple[str, str]]:
        """(id, path) of analysed tracks whose spectrum was never checked."""
        with self._lock:
            return list(self._db.execute(
                "select id, path from tracks where analysis is not null and bandwidth is null order by id limit ?",
                (limit,),
            ))

    def set_bandwidth(self, rows: list[tuple[str, str]]) -> None:
        """(the check as JSON, id) for each track checked."""
        with self._lock:
            self._db.executemany("update tracks set bandwidth = ? where id = ?", rows)
            self._db.commit()

    def bandwidth(self, track_id: str) -> str | None:
        with self._lock:
            row = self._db.execute("select bandwidth from tracks where id = ?", (track_id,)).fetchone()
            return row[0] if row else None

    def end_beats_missing(self, limit: int) -> list[tuple[str, str]]:
        with self._lock:
            return list(self._db.execute(
                "select id, path from tracks where analysed_at is not null and end_beats is null "
                "order by plays desc, id limit ?",
                (limit,),
            ))

    def set_end_beats(self, rows: list[tuple[str, str]]) -> None:
        with self._lock:
            self._db.executemany("update tracks set end_beats = ? where id = ?", rows)
            self._db.commit()

    def analysis(self, track_id: str) -> bytes | None:
        with self._lock:
            row = self._db.execute("select analysis from tracks where id = ?", (track_id,)).fetchone()
            return row[0] if row else None

    def levels(self, track_id: str) -> bytes | None:
        with self._lock:
            row = self._db.execute("select levels from tracks where id = ?", (track_id,)).fetchone()
            return row[0] if row else None
