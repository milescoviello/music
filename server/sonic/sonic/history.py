"""Every play there is: the devices' shared log (`taste.db`, imports included) and Navidrome's
own play log (`scrobbles`), merged the way the apps merge them, for the API's history and
stats, the recaps and the milestones.

Merging: the same song (by id, else by title and artist) started within 90 seconds is one
play, Navidrome's copy first (`PlayMerge.sameStart` in the apps). A minute holding more than
20 plays is a replayed log (the 2026-08-29 Plex burst), not listening, and is left out."""

from __future__ import annotations

import json
import re
import sqlite3
import threading
import time
from collections import Counter, defaultdict
from dataclasses import dataclass
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

SAME_START = 90
BURST = 20
ZONE = ZoneInfo("America/Los_Angeles")


@dataclass(frozen=True)
class Play:
    at: float
    song_id: str | None
    title: str
    artist: str
    album: str
    album_id: str | None
    artist_id: str | None
    duration: int
    source: str          # a device id, "import-…", or "server"

    def key(self) -> str:
        return self.song_id or _plain(f"{self.artist}|{self.title}")

    def json(self) -> dict:
        return {"at": self.at, "song": {"id": self.song_id, "title": self.title, "artist": self.artist,
                                       "album": self.album, "albumId": self.album_id, "artistId": self.artist_id,
                                       "duration": self.duration}, "source": self.source}


def _plain(text: str) -> str:
    return re.sub(r"\W+", "", text.lower())


def _who(artist: str) -> str:
    """One key for every name the library files an artist under ("Other Name" is Test Artist)."""
    from .imports import ALIASES
    found = _plain(artist)
    return ALIASES.get(found, found)


def _names(plays: list[Play]) -> dict[str, str]:
    """Each artist key's name, as most of its plays have it."""
    seen: dict[str, Counter] = defaultdict(Counter)
    for play in plays:
        seen[_who(play.artist)][play.artist] += 1
    return {key: names.most_common(1)[0][0] for key, names in seen.items()}


class History:
    def __init__(self, taste_db: Path, navidrome_db: Path):
        self.taste_db, self.navidrome_db = taste_db, navidrome_db
        self._lock = threading.Lock()
        self._cache: tuple[float, list[Play]] | None = None

    def plays(self) -> list[Play]:
        """All of them, oldest first; read again at most once a minute."""
        with self._lock:
            if self._cache and time.time() - self._cache[0] < 60:
                return self._cache[1]
            plays = merge(self._taste(), self._server())
            self._cache = (time.time(), plays)
            return plays

    def _taste(self) -> list[Play]:
        try:
            connection = sqlite3.connect(f"file:{self.taste_db}?mode=ro", uri=True, timeout=5)
        except sqlite3.Error:
            return []
        try:
            rows = connection.execute("select device, body from events where kind = 'play'").fetchall()
        except sqlite3.Error:
            return []
        finally:
            connection.close()
        plays = []
        for device, body in rows:
            try:
                event = json.loads(body)
                plays.append(Play(float(event["at"]), event.get("songID"), event.get("title") or "",
                                  event.get("artist") or "", event.get("album") or "", event.get("albumID"),
                                  event.get("artistID"), int(event.get("duration") or 0), device))
            except (ValueError, KeyError, TypeError):
                continue
        return plays

    def _server(self) -> list[Play]:
        try:
            connection = sqlite3.connect(f"file:{self.navidrome_db}?mode=ro", uri=True, timeout=5)
            rows = connection.execute(
                "select s.submission_time, m.id, m.title, m.artist, m.album, m.album_id, m.artist_id, m.duration "
                "from scrobbles s join media_file m on m.id = s.media_file_id").fetchall()
            connection.close()
        except sqlite3.Error:
            return []
        return [Play(float(r[0]), r[1], r[2] or "", r[3] or "", r[4] or "", r[5], r[6], int(r[7] or 0), "server")
                for r in rows]


def merge(device_plays: list[Play], server_plays: list[Play]) -> list[Play]:
    ordered = sorted(server_plays, key=lambda p: p.at) + sorted(device_plays, key=lambda p: p.at)
    kept: list[Play] = []
    last_by_key: dict[str, list[float]] = defaultdict(list)
    for play in ordered:
        starts = last_by_key[play.key()]
        if any(abs(play.at - start) <= SAME_START for start in starts):
            continue
        starts.append(play.at)
        kept.append(play)
    kept.sort(key=lambda p: p.at)
    per_minute = Counter(int(p.at // 60) for p in kept)
    return [p for p in kept if per_minute[int(p.at // 60)] <= BURST]


# MARK: - Periods and stats

def period(name: str, start: str | None = None, end: str | None = None, now: datetime | None = None) -> tuple[float, float, str]:
    """`today`, `yesterday`, `week` (the last 7 days), `month` (30), `year` (this calendar
    year), `last-year`, `all`, or dates (`start`/`end`, YYYY-MM-DD, end inclusive), in
    Pacific time. Returns (from, to, label)."""
    now = now or datetime.now(ZONE)
    midnight = now.replace(hour=0, minute=0, second=0, microsecond=0)
    if start or end:
        begin = datetime.fromisoformat(start).replace(tzinfo=ZONE) if start else datetime(2000, 1, 1, tzinfo=ZONE)
        finish = (datetime.fromisoformat(end).replace(tzinfo=ZONE) + timedelta(days=1)) if end else now
        return begin.timestamp(), finish.timestamp(), f"{start or 'the start'} to {end or 'now'}"
    table = {
        "today": (midnight, now),
        "yesterday": (midnight - timedelta(days=1), midnight),
        "week": (now - timedelta(days=7), now),
        "month": (now - timedelta(days=30), now),
        "year": (midnight.replace(month=1, day=1), now),
        "last-year": (midnight.replace(year=now.year - 1, month=1, day=1), midnight.replace(month=1, day=1)),
        "all": (datetime(2000, 1, 1, tzinfo=ZONE), now),
    }
    if name not in table:
        raise ValueError(f"period is one of {', '.join(table)}, or start/end dates")
    begin, finish = table[name]
    return begin.timestamp(), finish.timestamp(), name


def stats(plays: list[Play], begin: float, end: float, top: int = 10) -> dict:
    chosen = [p for p in plays if begin <= p.at < end]
    seconds = sum(p.duration for p in chosen)
    artists, albums, songs = Counter(), Counter(), Counter()
    artist_seconds = Counter()
    names: dict[str, dict] = {}
    artist_names = _names(chosen)
    days = set()
    for play in chosen:
        who = _who(play.artist)
        artists[who] += 1
        artist_seconds[who] += play.duration
        albums[(play.album, artist_names[who])] += 1
        songs[play.key()] += 1
        names.setdefault(play.key(), {"id": play.song_id, "title": play.title, "artist": play.artist, "album": play.album})
        days.add(datetime.fromtimestamp(play.at, ZONE).date())
    return {
        "from": begin, "to": end, "plays": len(chosen), "minutes": round(seconds / 60), "hours": round(seconds / 3600, 1),
        "days": len(days), "artists": len(artists), "songs": len(songs),
        "topArtists": [{"name": artist_names[k], "plays": c, "minutes": round(artist_seconds[k] / 60)}
                       for k, c in artists.most_common(top)],
        "topAlbums": [{"name": a, "artist": r, "plays": c} for (a, r), c in albums.most_common(top)],
        "topSongs": [{**names[k], "plays": c} for k, c in songs.most_common(top)],
    }


def about(plays: list[Play], artist: str | None = None, song: str | None = None, album: str | None = None) -> dict:
    """One artist, album or song in the whole history: plays, time, first and last, by year."""
    want = _plain(artist or song or album or "")
    if not want:
        raise ValueError("name an artist, album or song")
    if artist:
        want = _who(artist)
        chosen = [p for p in plays if _who(p.artist) == want or p.artist_id == artist]
    elif album:
        chosen = [p for p in plays if _plain(p.album) == want or p.album_id == album]
    else:
        chosen = [p for p in plays if _plain(p.title) == want or p.song_id == song]
    if not chosen:
        return {"plays": 0}
    by_year = Counter(datetime.fromtimestamp(p.at, ZONE).year for p in chosen)
    ranked = Counter(_who(p.artist) for p in plays) if artist else None
    return {
        "plays": len(chosen), "minutes": round(sum(p.duration for p in chosen) / 60),
        "first": chosen[0].json(), "last": chosen[-1].json(),
        "byYear": dict(sorted(by_year.items())),
        "rank": (sorted(ranked.values(), reverse=True).index(len(chosen)) + 1) if ranked else None,
        "topSongs": [{"title": t, "plays": c} for t, c in Counter(p.title for p in chosen).most_common(10)]
        if not song else None,
    }


# MARK: - Milestones

ROUND = (100, 250, 500, 1000, 1500, 2000, 2500, 3000, 4000, 5000)


def milestones(before: list[Play], after: list[Play]) -> list[dict]:
    """Round numbers crossed between two readings of the history: an artist's or a song's
    play count, and the total hours."""
    found = []
    old_artists, new_artists = Counter(_who(p.artist) for p in before), Counter(_who(p.artist) for p in after)
    names = _names(after)
    for who, count in new_artists.items():
        for mark in ROUND:
            if old_artists.get(who, 0) < mark <= count:
                found.append({"kind": "artist", "name": names[who], "plays": mark})
    old_songs, new_songs = Counter((p.title, p.artist) for p in before), Counter((p.title, p.artist) for p in after)
    for (title, artist), count in new_songs.items():
        for mark in (50, 100, 200, 300, 400, 500):
            if old_songs.get((title, artist), 0) < mark <= count:
                found.append({"kind": "song", "title": title, "artist": artist, "plays": mark})
    old_hours = sum(p.duration for p in before) // 3600
    new_hours = sum(p.duration for p in after) // 3600
    for mark in range((old_hours // 250 + 1) * 250, new_hours + 1, 250):
        found.append({"kind": "hours", "hours": mark})
    return found
