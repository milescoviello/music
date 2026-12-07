"""The data the whole client shares: plain dataclasses built from the music API's JSON (docs/SHAPES.md).

OWNER: the core agent (qwen/cli-core). Other agents read these; ask the core agent (wsx agent send) before changing a
field, since the CLI, the TUI and the player all use them. Every model has `from_json(d: dict)` that tolerates missing
fields (the server adds fields over time) and keeps the raw dict in `raw` for anything not modelled yet.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any


def _int(value: Any) -> int:
    try:
        return int(value)
    except (TypeError, ValueError):
        return 0


def _float(value: Any) -> float:
    try:
        return float(value)
    except (TypeError, ValueError):
        return 0.0


def _list(value: Any) -> list:
    """A list field, or [] when missing or a single object slipped in."""
    if isinstance(value, list):
        return value
    return []


@dataclass
class Song:
    id: str
    title: str
    artist: str = ""
    album: str = ""
    album_id: str = ""
    artist_id: str = ""
    duration: int = 0          # seconds
    track: int = 0
    year: int = 0
    cover_art: str = ""        # cover id for GET /v2/cover/{cover_id}
    suffix: str = ""           # flac, mp3, ...
    bit_rate: int = 0
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "Song":
        return cls(
            id=str(d.get("id") or ""),
            title=str(d.get("title") or ""),
            artist=str(d.get("artist") or d.get("displayArtist") or ""),
            album=str(d.get("album") or ""),
            album_id=str(d.get("albumId") or ""),
            artist_id=str(d.get("artistId") or ""),
            duration=_int(d.get("duration")),
            track=_int(d.get("track")),
            year=_int(d.get("year")),
            cover_art=str(d.get("coverArt") or ""),
            suffix=str(d.get("suffix") or ""),
            bit_rate=_int(d.get("bitRate")),
            raw=d,
        )


@dataclass
class Album:
    id: str
    name: str
    artist: str = ""
    artist_id: str = ""
    year: int = 0
    song_count: int = 0
    duration: int = 0
    cover_art: str = ""
    songs: list[Song] = field(default_factory=list)   # filled by GET /v2/albums/{id}
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "Album":
        # The detail endpoint's album carries its songs under "song" (Subsonic's shape).
        songs = [Song.from_json(s) for s in _list(d.get("song")) if isinstance(s, dict)]
        return cls(
            id=str(d.get("id") or ""),
            name=str(d.get("name") or ""),
            artist=str(d.get("artist") or d.get("displayArtist") or ""),
            artist_id=str(d.get("artistId") or ""),
            year=_int(d.get("year")),
            song_count=_int(d.get("songCount")),
            duration=_int(d.get("duration")),
            cover_art=str(d.get("coverArt") or ""),
            songs=songs,
            raw=d,
        )


@dataclass
class Artist:
    id: str
    name: str
    album_count: int = 0
    cover_art: str = ""
    albums: list[Album] = field(default_factory=list)  # filled by GET /v2/artists/{id}
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "Artist":
        # The detail endpoint's artist carries its albums under "album" (Subsonic's shape).
        albums = [Album.from_json(a) for a in _list(d.get("album")) if isinstance(a, dict)]
        return cls(
            id=str(d.get("id") or ""),
            name=str(d.get("name") or ""),
            album_count=_int(d.get("albumCount")),
            cover_art=str(d.get("coverArt") or ""),
            albums=albums,
            raw=d,
        )


@dataclass
class Playlist:
    id: str
    name: str
    song_count: int = 0
    duration: int = 0
    owner: str = ""
    cover_art: str = ""
    songs: list[Song] = field(default_factory=list)    # filled by GET /v2/playlists/{id}
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "Playlist":
        # A playlist's songs come under "entry" (Subsonic's shape).
        songs = [Song.from_json(s) for s in _list(d.get("entry")) if isinstance(s, dict)]
        return cls(
            id=str(d.get("id") or ""),
            name=str(d.get("name") or ""),
            song_count=_int(d.get("songCount")),
            duration=_int(d.get("duration")),
            owner=str(d.get("owner") or ""),
            cover_art=str(d.get("coverArt") or ""),
            songs=songs,
            raw=d,
        )


@dataclass
class Device:
    id: str
    name: str
    kind: str = ""             # iphone, linux, mac, watch, cli, ...
    online: bool = False
    playing: bool = False
    song: Song | None = None
    elapsed: float = 0.0       # seconds into `song`
    volume: int = 0            # 0..100
    last_seen: float = 0.0     # unix time
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "Device":
        song = d.get("song")
        return cls(
            id=str(d.get("id") or ""),
            name=str(d.get("name") or ""),
            kind=str(d.get("kind") or ""),
            online=bool(d.get("online")),
            playing=bool(d.get("playing")),
            song=Song.from_json(song) if isinstance(song, dict) else None,
            elapsed=_float(d.get("elapsed")),
            volume=_int(d.get("volume")),
            last_seen=_float(d.get("lastSeen")),
            raw=d,
        )


@dataclass
class NowPlaying:
    playing: bool
    device: Device | None = None
    queue: list[Song] = field(default_factory=list)    # session.queue.songs
    position: int = 0                                  # index of the current song in `queue`
    elapsed: float = 0.0
    repeat_mode: str = ""
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "NowPlaying":
        """GET /v2/now ({playing, device, session}) and GET /v2/queue (the session itself)."""
        if isinstance(d.get("session"), dict):
            session = d["session"]
        elif isinstance(d.get("queue"), dict):
            session = d                                  # /v2/queue answers with the session
        else:
            session = {}
        queue = session.get("queue") if isinstance(session.get("queue"), dict) else {}
        playing = bool(session.get("isPlaying", d.get("playing", False)))
        device = d.get("device")
        return cls(
            playing=playing,
            device=Device.from_json(device) if isinstance(device, dict) else None,
            queue=[Song.from_json(s) for s in _list(queue.get("songs")) if isinstance(s, dict)],
            position=_int(queue.get("position")),
            elapsed=_float(session.get("elapsed")),
            repeat_mode=str(queue.get("repeatMode") or ""),
            raw=d,
        )


@dataclass
class LyricLine:
    start: float | None        # seconds; None for unsynced lyrics
    text: str


@dataclass
class Lyrics:
    synced: bool
    lines: list[LyricLine] = field(default_factory=list)
    translation: list[LyricLine] = field(default_factory=list)   # English lines when the server has them
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @classmethod
    def from_json(cls, d: dict) -> "Lyrics":
        """GET /v2/songs/{id}/lyrics: {"items": [{lang, synced, line: [{start?, value}]}]}.
        `start` is milliseconds; the first item is the song's own lyrics, an English ("eng"/"en")
        item is the translation."""
        items = _list(d.get("items"))
        if not items and "line" in d:
            items = [d]
        primary = items[0] if items and isinstance(items[0], dict) else {}

        def lines_of(item: dict) -> list[LyricLine]:
            out = []
            for line in _list(item.get("line")):
                if not isinstance(line, dict):
                    continue
                start = line.get("start")
                out.append(LyricLine(start=_float(start) / 1000.0 if start is not None else None,
                                     text=str(line.get("value") or "")))
            return out

        translation: list[LyricLine] = []
        for extra in items[1:]:
            if isinstance(extra, dict) and str(extra.get("lang") or "").lower() in ("eng", "en"):
                translation.extend(lines_of(extra))
        return cls(synced=bool(primary.get("synced")), lines=lines_of(primary), translation=translation, raw=d)


@dataclass
class SearchResults:
    songs: list[Song] = field(default_factory=list)
    albums: list[Album] = field(default_factory=list)
    artists: list[Artist] = field(default_factory=list)

    @classmethod
    def from_json(cls, d: dict) -> "SearchResults":
        return cls(
            songs=[Song.from_json(s) for s in _list(d.get("songs")) if isinstance(s, dict)],
            albums=[Album.from_json(a) for a in _list(d.get("albums")) if isinstance(a, dict)],
            artists=[Artist.from_json(a) for a in _list(d.get("artists")) if isinstance(a, dict)],
        )


@dataclass
class Event:
    type: str                  # e.g. playback.started, like.added (GET /v2/events/types lists them)
    at: float
    data: dict[str, Any] = field(default_factory=dict)

    @classmethod
    def from_json(cls, d: dict) -> "Event":
        """An event is {"id", "type", "at", "data"}; the id only grows and is not kept here."""
        data = d.get("data")
        return cls(
            type=str(d.get("type") or ""),
            at=_float(d.get("at")),
            data=dict(data) if isinstance(data, dict) else {},
        )