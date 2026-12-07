"""SonicClient: the one way the CLI, the TUI and the player talk to the music API (sonic, /v2; docs/openapi.json).

OWNER: the core agent (qwen/cli-core). The method names and signatures below are the CONTRACT the other three agents
code against (they mock this class in their tests): keep them; add methods freely; change one only after telling the
others (wsx agent send). Every call sends `Authorization: Bearer <key>`; errors raise SonicError. httpx underneath.
"""

from __future__ import annotations

from collections.abc import Iterator

from .models import Album, Artist, Device, Event, Lyrics, NowPlaying, Playlist, SearchResults, Song


class SonicError(Exception):
    """A failed call: HTTP status (0 = could not connect) and the server's message."""

    def __init__(self, status: int, message: str):
        super().__init__(f"{status}: {message}" if status else message)
        self.status = status
        self.message = message


class SonicClient:
    def __init__(self, server: str, key: str, timeout: float = 10.0):
        """server: base URL such as http://host:8650 (no trailing /v2). key: an API key (smk_...)."""
        raise NotImplementedError

    # --- reading (scope: read) ---
    def me(self) -> dict: ...                                   # GET /v2/me: this key's name and scopes
    def status(self) -> dict: ...                               # GET /v2/status
    def now(self) -> NowPlaying: ...                            # GET /v2/now
    def devices(self) -> list[Device]: ...                      # GET /v2/devices
    def search(self, query: str, limit: int = 20) -> SearchResults: ...   # GET /v2/search
    def song(self, song_id: str) -> Song: ...
    def album(self, album_id: str) -> Album: ...                # with .songs
    def artist(self, artist_id: str) -> Artist: ...             # with .albums
    def albums(self, sort: str = "recent", limit: int = 50, offset: int = 0) -> list[Album]: ...
    def artists(self) -> list[Artist]: ...
    def playlists(self) -> list[Playlist]: ...
    def playlist(self, playlist_id: str) -> Playlist: ...       # with .songs
    def queue(self, device: str | None = None) -> NowPlaying: ...   # GET /v2/queue
    def starred(self, limit: int = 50) -> list[Song]: ...
    def history(self, limit: int = 50) -> list[dict]: ...
    def stats(self) -> dict: ...
    def lyrics(self, song_id: str) -> Lyrics | None: ...       # None when the song has none
    def stream_url(self, song_id: str) -> str: ...              # GET /v2/songs/{id}/stream (needs the auth header)
    def cover_url(self, cover_id: str, size: int = 300) -> str: ...
    def auth_headers(self) -> dict[str, str]: ...               # for mpv / anything fetching stream_url or cover_url
    def events(self, types: list[str] | None = None) -> Iterator[Event]: ...   # GET /v2/events/stream (SSE), blocking

    # --- playing (scope: play) ---
    def play(self, kind: str, id: str | None = None, query: str | None = None, device: str | None = None,
             shuffle: bool = False) -> dict: ...                 # POST /v2/play: kind = song|album|artist|playlist|radio|search|liked
    def control(self, action: str, device: str | None = None, value: float | None = None) -> dict: ...
    #   POST /v2/control: action = play|pause|toggle|next|previous|seek|volume; value = seconds for seek, 0..100 for volume
    def enqueue(self, song_ids: list[str], next: bool = False, device: str | None = None) -> dict: ...   # POST /v2/queue

    # --- the library (scope: library) ---
    def like(self, song_id: str) -> None: ...                   # POST /v2/likes
    def unlike(self, song_id: str) -> None: ...                 # DELETE /v2/likes
    def rate(self, song_id: str, stars: int) -> None: ...       # PUT /v2/ratings (0..5)
