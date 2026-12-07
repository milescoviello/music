"""SonicClient: the one way the CLI, the TUI and the player talk to the music API (sonic, /v2; docs/openapi.json).

OWNER: the core agent (qwen/cli-core). The method names and signatures below are the CONTRACT the other three agents
code against (they mock this class in their tests): keep them; add methods freely; change one only after telling the
others (wsx agent send). Every call sends `Authorization: Bearer <key>`; errors raise SonicError. httpx underneath.
"""

from __future__ import annotations

import json
from collections.abc import Iterator

import httpx

from .models import Album, Artist, Device, Event, Lyrics, NowPlaying, Playlist, SearchResults, Song


class SonicError(Exception):
    """A failed call: HTTP status (0 = could not connect) and the server's message."""

    def __init__(self, status: int, message: str):
        super().__init__(f"{status}: {message}" if status else message)
        self.status = status
        self.message = message


def _server_message(response: httpx.Response) -> str:
    """The server's own words: its JSON body's "error" or "detail", else the body text."""
    try:
        body = response.json()
    except ValueError:
        body = None
    if isinstance(body, dict):
        for field in ("error", "detail", "message"):
            value = body.get(field)
            if isinstance(value, str) and value:
                return value
    text = response.text.strip()
    return text[:200] if text else f"HTTP {response.status_code}"


class SonicClient:
    def __init__(self, server: str, key: str, timeout: float = 10.0):
        """server: base URL such as http://host:8650 (no trailing /v2). key: an API key (smk_...)."""
        self.server = server.rstrip("/")
        self.key = key
        self._client = httpx.Client(timeout=timeout)

    def auth_headers(self) -> dict[str, str]:
        """The header dict mpv and anything fetching stream_url or cover_url needs."""
        return {"Authorization": f"Bearer {self.key}"}

    # --- the wire ---

    def _url(self, path: str) -> str:
        return f"{self.server}/v2{path}"

    def _request(self, method: str, path: str, *, params: dict | None = None, json_body: dict | None = None) -> dict:
        """One call: the key on every request, the server's message on every failure."""
        try:
            response = self._client.request(method, self._url(path), params=params, json=json_body,
                                            headers=self.auth_headers())
        except httpx.TransportError as error:
            raise SonicError(0, f"cannot reach {self.server}: {error}") from error
        if response.status_code >= 400:
            raise SonicError(response.status_code, _server_message(response))
        return response.json()

    # --- reading (scope: read) ---
    def me(self) -> dict:
        """GET /v2/me: this key's name and scopes."""
        return self._request("GET", "/me")

    def status(self) -> dict:
        """GET /v2/status."""
        return self._request("GET", "/status")

    def now(self) -> NowPlaying:
        """GET /v2/now."""
        return NowPlaying.from_json(self._request("GET", "/now"))

    def devices(self) -> list[Device]:
        """GET /v2/devices: every device, linked now or before."""
        answer = self._request("GET", "/devices")
        return [Device.from_json(d) for d in answer.get("items", []) if isinstance(d, dict)]

    def search(self, query: str, limit: int = 20) -> SearchResults:
        """GET /v2/search. The server's own knob for how many songs comes back is `songs`."""
        answer = self._request("GET", "/search", params={"q": query, "songs": limit})
        return SearchResults.from_json(answer)

    def song(self, song_id: str) -> Song:
        """GET /v2/songs/{id}."""
        return Song.from_json(self._request("GET", f"/songs/{song_id}"))

    def album(self, album_id: str) -> Album:
        """GET /v2/albums/{id}, with .songs."""
        return Album.from_json(self._request("GET", f"/albums/{album_id}"))

    def artist(self, artist_id: str) -> Artist:
        """GET /v2/artists/{id}, with .albums."""
        return Artist.from_json(self._request("GET", f"/artists/{artist_id}"))

    def albums(self, sort: str = "recent", limit: int = 50, offset: int = 0) -> list[Album]:
        """GET /v2/albums (the server calls the sort `type`)."""
        answer = self._request("GET", "/albums", params={"type": sort, "size": limit, "offset": offset})
        return [Album.from_json(a) for a in answer.get("items", []) if isinstance(a, dict)]

    def artists(self) -> list[Artist]:
        """GET /v2/artists."""
        answer = self._request("GET", "/artists")
        return [Artist.from_json(a) for a in answer.get("items", []) if isinstance(a, dict)]

    def playlists(self) -> list[Playlist]:
        """GET /v2/playlists."""
        answer = self._request("GET", "/playlists")
        return [Playlist.from_json(p) for p in answer.get("items", []) if isinstance(p, dict)]

    def playlist(self, playlist_id: str) -> Playlist:
        """GET /v2/playlists/{id}, with .songs."""
        return Playlist.from_json(self._request("GET", f"/playlists/{playlist_id}"))

    def queue(self, device: str | None = None) -> NowPlaying:
        """GET /v2/queue: the shared queue (the server answers with the session itself; `device` is noted, not sent)."""
        return NowPlaying.from_json(self._request("GET", "/queue"))

    def starred(self, limit: int = 50) -> list[Song]:
        """GET /v2/starred: everything liked. The server sends them all; `limit` cuts here."""
        answer = self._request("GET", "/starred")
        return [Song.from_json(s) for s in answer.get("songs", []) if isinstance(s, dict)][:limit]

    def history(self, limit: int = 50) -> list[dict]:
        """GET /v2/history: plays, newest first."""
        answer = self._request("GET", "/history", params={"limit": limit})
        return answer.get("items", [])

    def stats(self) -> dict:
        """GET /v2/stats."""
        return self._request("GET", "/stats")

    def lyrics(self, song_id: str) -> Lyrics | None:
        """GET /v2/songs/{id}/lyrics; None when the song has none (404)."""
        try:
            answer = self._request("GET", f"/songs/{song_id}/lyrics")
        except SonicError as error:
            if error.status == 404:
                return None
            raise
        return Lyrics.from_json(answer)

    def stream_url(self, song_id: str) -> str:
        """GET /v2/songs/{id}/stream — a URL, fetched with auth_headers()."""
        return self._url(f"/songs/{song_id}/stream")

    def cover_url(self, cover_id: str, size: int = 300) -> str:
        """GET /v2/cover/{cover_id} — a URL, fetched with auth_headers()."""
        return self._url(f"/cover/{cover_id}") + f"?size={size}"

    def events(self, types: list[str] | None = None) -> Iterator[Event]:
        """GET /v2/events/stream (server-sent events), blocking. Reconnect is the caller's job:
        each call opens a fresh stream (the server resumes from Last-Event-ID when given one)."""
        params = {"types": ",".join(types)} if types else None

        def stream() -> Iterator[Event]:
            try:
                with self._client.stream("GET", self._url("/events/stream"), params=params,
                                         headers=self.auth_headers()) as response:
                    if response.status_code >= 400:
                        response.read()                      # the body is unread inside .stream()
                        raise SonicError(response.status_code, _server_message(response))
                    data: list[str] = []
                    for line in response.iter_lines():
                        if not line:
                            if data:
                                try:
                                    yield Event.from_json(json.loads("\n".join(data)))
                                except ValueError:
                                    pass
                                data = []
                            continue
                        if line.startswith(":"):          # a ping comment
                            continue
                        if line.startswith("data:"):
                            data.append(line[len("data:"):].lstrip(" "))
                        # id:, event:, retry: lines are the server's; the data carries the same.
            except httpx.TransportError as error:
                raise SonicError(0, f"cannot reach {self.server}: {error}") from error

        return stream()

    # --- playing (scope: play) ---
    def play(self, kind: str, id: str | None = None, query: str | None = None, device: str | None = None,
             shuffle: bool = False) -> dict:
        """POST /v2/play: kind = song|album|artist|playlist|radio|search|liked."""
        body: dict = {"kind": kind, "shuffled": shuffle}
        if id is not None:
            body["id"] = id
        if query is not None:
            body["query"] = query
        if device is not None:
            body["device"] = device
        return self._request("POST", "/play", json_body=body)

    def control(self, action: str, device: str | None = None, value: float | None = None) -> dict:
        """POST /v2/control: action = play|pause|toggle|next|previous|seek|volume;
        value = seconds for seek, 0..100 for volume."""
        body: dict = {"action": action}
        if value is not None:
            body["value"] = value
        if device is not None:
            body["device"] = device
        return self._request("POST", "/control", json_body=body)

    def enqueue(self, song_ids: list[str], next: bool = False, device: str | None = None) -> dict:
        """POST /v2/queue: add songs to the shared queue, now or next."""
        body: dict = {"action": "playNext" if next else "addToUpNext", "songs": list(song_ids)}
        if device is not None:
            body["device"] = device
        return self._request("POST", "/queue", json_body=body)

    # --- the library (scope: library) ---
    def like(self, song_id: str) -> None:
        """POST /v2/likes."""
        self._request("POST", "/likes", json_body={"kind": "song", "id": song_id})

    def unlike(self, song_id: str) -> None:
        """DELETE /v2/likes."""
        self._request("DELETE", "/likes", params={"kind": "song", "id": song_id})

    def rate(self, song_id: str, stars: int) -> None:
        """PUT /v2/ratings (0..5; 0 clears)."""
        self._request("PUT", "/ratings", json_body={"id": song_id, "rating": stars})