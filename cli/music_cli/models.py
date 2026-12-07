"""The data the whole client shares: plain dataclasses built from the music API's JSON (docs/SHAPES.md).

OWNER: the core agent (qwen/cli-core). Other agents read these; ask the core agent (wsx agent send) before changing a
field, since the CLI, the TUI and the player all use them. Every model has `from_json(d: dict)` that tolerates missing
fields (the server adds fields over time) and keeps the raw dict in `raw` for anything not modelled yet.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any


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
        raise NotImplementedError  # core agent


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
        raise NotImplementedError  # core agent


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
        raise NotImplementedError  # core agent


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
        raise NotImplementedError  # core agent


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
        raise NotImplementedError  # core agent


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
        raise NotImplementedError  # core agent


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
        raise NotImplementedError  # core agent


@dataclass
class SearchResults:
    songs: list[Song] = field(default_factory=list)
    albums: list[Album] = field(default_factory=list)
    artists: list[Artist] = field(default_factory=list)

    @classmethod
    def from_json(cls, d: dict) -> "SearchResults":
        raise NotImplementedError  # core agent


@dataclass
class Event:
    type: str                  # e.g. playback.started, like.added (GET /v2/events/types lists them)
    at: float
    data: dict[str, Any] = field(default_factory=dict)

    @classmethod
    def from_json(cls, d: dict) -> "Event":
        raise NotImplementedError  # core agent
