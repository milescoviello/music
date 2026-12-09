"""The music server as an MCP server, at `/mcp` (streamable HTTP), for Claude Code, Hermes and
the local models. Every tool is a call to `/v2` made with the caller's own key, so a key's
scopes hold here exactly as they do over HTTP.

Anything that loses something (deleting a playlist, taking songs off one, clearing the
queue, revoking a key, removing a webhook, a deleting Subsonic call, any DELETE) refuses
until it is called again with `confirm=true`, and says to ask the user first: the owner's rule,
12-03, "admin but ask on deleting"."""

from __future__ import annotations

import json
from typing import Any

import httpx
from mcp.server.mcpserver import Context, MCPServer
from mcp.server.mcpserver.exceptions import ToolError
from mcp.types import ToolAnnotations

from .navidrome import deletes

INSTRUCTIONS = """The owner's own music: their Navidrome library, every device that plays it (iPhone, laptops), the
whole listening history since 2019, lyrics, and getting new music from Soulseek.

- "Play X" with no device named plays where music is playing now, else on the device used last.
- Tools that delete or remove anything refuse unless confirm=true. ALWAYS ask the user first and only
  pass confirm=true after they say yes in this conversation.
- Ids come from search, get_* and playlists; songs are Subsonic song objects.
- `api` reaches every endpoint of the music API (see GET /openapi.json) and `subsonic` every Subsonic call,
  for anything the named tools do not cover."""

DESTRUCTIVE = ToolAnnotations(destructiveHint=True)
READ = ToolAnnotations(readOnlyHint=True)


def make_mcp(app_ref) -> MCPServer:
    """`app_ref()` returns the FastAPI app, which the tools call in-process."""
    server = MCPServer(name="music", title="Music", instructions=INSTRUCTIONS, version="2")

    async def call(ctx: Context, method: str, path: str, params: dict | None = None, body: Any = None) -> Any:
        headers = {}
        for name in ("authorization", "x-music-key"):
            value = (ctx.headers or {}).get(name)
            if value:
                headers[name] = value
        transport = httpx.ASGITransport(app=app_ref())
        async with httpx.AsyncClient(transport=transport, base_url="http://music", timeout=60) as client:
            response = await client.request(method, path, params={k: v for k, v in (params or {}).items() if v is not None},
                                            json=body, headers=headers)
        try:
            answer = response.json()
        except ValueError:
            answer = {"body": response.text[:2000]}
        if response.status_code >= 400:
            detail = answer.get("detail") if isinstance(answer, dict) else answer
            raise ToolError(f"{response.status_code}: {detail}")
        return answer

    def refuse(what: str) -> str:
        return (f"Not done: this would {what}. Ask the user whether to go ahead, and only if they say yes "
                f"call this again with confirm=true.")

    # MARK: - Playback

    @server.tool(annotations=READ)
    async def now_playing(ctx: Context) -> Any:
        """What is playing now and on which device, with the shared queue."""
        return await call(ctx, "GET", "/v2/now")

    @server.tool(annotations=READ)
    async def devices(ctx: Context) -> Any:
        """Every device (iPhone, laptops): online or not, what each plays, which one is active."""
        return await call(ctx, "GET", "/v2/devices")

    @server.tool()
    async def play(ctx: Context, query: str = "", kind: str = "search", id: str = "", device: str = "",
                   shuffle: bool = False) -> Any:
        """Play something. kind: search (default; uses query: a song, album or artist name), song, album,
        artist, playlist, radio (id = a seed song, or empty for library radio), liked. device: a name or id
        ("phone", "laptop"); empty = where music plays now."""
        return await call(ctx, "POST", "/v2/play", body={"kind": kind, "id": id or None, "query": query or None,
                                                          "device": device or None, "shuffled": shuffle})

    @server.tool()
    async def control(ctx: Context, action: str, device: str = "", seconds: float | None = None,
                      value: float | None = None, index: int | None = None, to: int | None = None,
                      repeat_mode: str | None = None, on: bool | None = None, confirm: bool = False) -> Any:
        """Control playback. action: play, pause, toggle, next, previous, seek (seconds), skip (seconds,
        +/-), volume (value 0-1), speed (value 0.5-2), startOver, jump (index), remove (index), move (index,
        to), shuffle (on), repeat (repeat_mode off|all|one), clearQueue (needs confirm)."""
        if action == "clearQueue" and not confirm:
            return refuse("clear the whole queue")
        command: dict[str, Any] = {"action": action, "device": device or None}
        for name, item in (("seconds", seconds), ("value", value), ("index", index), ("to", to),
                           ("repeatMode", repeat_mode), ("shuffled", on)):
            if item is not None:
                command[name] = item
        return await call(ctx, "POST", "/v2/control", body=command)

    @server.tool(annotations=READ)
    async def queue(ctx: Context) -> Any:
        """The shared queue: songs, position, shuffle, repeat, where it came from."""
        return await call(ctx, "GET", "/v2/queue")

    @server.tool()
    async def add_to_queue(ctx: Context, query: str = "", kind: str = "search", id: str = "", where: str = "later",
                           device: str = "") -> Any:
        """Add to the queue without replacing it. where: next (right after this song), later (Up Next), end."""
        action = {"next": "playNext", "later": "addToUpNext", "end": "append"}.get(where, "addToUpNext")
        return await call(ctx, "POST", "/v2/queue", body={"action": action, "kind": kind, "id": id or None,
                                                           "query": query or None, "device": device or None})

    # MARK: - Library

    @server.tool(annotations=READ)
    async def search(ctx: Context, query: str, songs: int = 20, albums: int = 10, artists: int = 5) -> Any:
        """Search the library: artists, albums and songs."""
        return await call(ctx, "GET", "/v2/search", {"q": query, "songs": songs, "albums": albums, "artists": artists})

    @server.tool(annotations=READ)
    async def get_item(ctx: Context, kind: str, id: str) -> Any:
        """One artist (with albums and top songs), album (with songs), song, or playlist (with songs) by id."""
        path = {"artist": "artists", "album": "albums", "song": "songs", "playlist": "playlists"}.get(kind)
        if not path:
            raise ValueError("kind is artist, album, song or playlist")
        return await call(ctx, "GET", f"/v2/{path}/{id}")

    @server.tool(annotations=READ)
    async def albums(ctx: Context, list: str = "newest", size: int = 20, genre: str = "", from_year: int | None = None,
                     to_year: int | None = None) -> Any:
        """Albums by list: newest (added), recent (played), frequent, random, starred, alphabeticalByName,
        byYear (from_year/to_year), byGenre (genre)."""
        return await call(ctx, "GET", "/v2/albums", {"type": list, "size": size, "genre": genre or None,
                                                     "fromYear": from_year, "toYear": to_year})

    @server.tool(annotations=READ)
    async def playlists(ctx: Context) -> Any:
        """Every playlist."""
        return await call(ctx, "GET", "/v2/playlists")

    @server.tool()
    async def create_playlist(ctx: Context, name: str, song_ids: list[str] | None = None) -> Any:
        """Make a playlist, optionally with songs (ids)."""
        return await call(ctx, "POST", "/v2/playlists", body={"name": name, "songs": song_ids or []})

    @server.tool()
    async def edit_playlist(ctx: Context, id: str, name: str | None = None, add_song_ids: list[str] | None = None,
                            remove_indexes: list[int] | None = None, confirm: bool = False) -> Any:
        """Rename a playlist, add songs, or take songs off by their 0-based places (removing needs confirm)."""
        if remove_indexes and not confirm:
            return refuse(f"take {len(remove_indexes)} song(s) off the playlist")
        return await call(ctx, "PATCH", f"/v2/playlists/{id}", body={"name": name, "add": add_song_ids or [],
                                                                     "remove": remove_indexes or []})

    @server.tool(annotations=DESTRUCTIVE)
    async def delete_playlist(ctx: Context, id: str, confirm: bool = False) -> Any:
        """Delete a playlist (needs confirm)."""
        if not confirm:
            return refuse("delete this playlist")
        return await call(ctx, "DELETE", f"/v2/playlists/{id}")

    @server.tool()
    async def like(ctx: Context, id: str, kind: str = "song", liked: bool = True) -> Any:
        """Like (or with liked=false, un-like) a song, album or artist."""
        if liked:
            return await call(ctx, "POST", "/v2/likes", body={"kind": kind, "id": id})
        return await call(ctx, "DELETE", "/v2/likes", {"kind": kind, "id": id})

    @server.tool()
    async def rate(ctx: Context, id: str, rating: int) -> Any:
        """Rate a song, album or artist 1-5 (0 clears). Refused for anything rated in the app:
        its score and stars change only there."""
        return await call(ctx, "PUT", "/v2/ratings", body={"id": id, "rating": rating})

    @server.tool(annotations=READ)
    async def liked(ctx: Context) -> Any:
        """Everything liked: artists, albums, songs."""
        return await call(ctx, "GET", "/v2/starred")

    @server.tool(annotations=READ)
    async def lyrics(ctx: Context, song_id: str) -> Any:
        """A song's lyrics (timed where there are)."""
        return await call(ctx, "GET", f"/v2/songs/{song_id}/lyrics")

    @server.tool(annotations=READ)
    async def about(ctx: Context, kind: str, id: str) -> Any:
        """What a song, album or artist is about: summary, Genius and Wikipedia background."""
        path = {"song": "tracks", "album": "albums", "artist": "artists"}.get(kind)
        if not path:
            raise ToolError("kind is song, album or artist")
        return await call(ctx, "GET", f"/v2/sonic/{path}/{id}/about")

    @server.tool(annotations=READ)
    async def similar(ctx: Context, kind: str, id: str, limit: int = 20) -> Any:
        """Sonically similar songs, albums or artists (by how they sound)."""
        path = {"song": "tracks", "album": "albums", "artist": "artists"}.get(kind)
        if not path:
            raise ToolError("kind is song, album or artist")
        return await call(ctx, "GET", f"/v2/sonic/{path}/{id}/similar", {"limit": limit})

    # MARK: - Listening history

    @server.tool(annotations=READ)
    async def stats(ctx: Context, period: str = "week", start: str = "", end: str = "", top: int = 10) -> Any:
        """Listening totals and top artists, albums, songs. period: today, yesterday, week, month, year,
        last-year, all; or start/end dates YYYY-MM-DD."""
        return await call(ctx, "GET", "/v2/stats", {"period": period, "start": start or None, "end": end or None,
                                                    "top": top})

    @server.tool(annotations=READ)
    async def listening_of(ctx: Context, artist: str = "", album: str = "", song: str = "") -> Any:
        """One artist, album or song across the whole history: plays, time, first and last play, by year."""
        return await call(ctx, "GET", "/v2/stats/about", {"artist": artist or None, "album": album or None,
                                                          "song": song or None})

    @server.tool(annotations=READ)
    async def history(ctx: Context, limit: int = 50, since: float = 0, artist: str = "") -> Any:
        """Recent plays, newest first (since = unix seconds)."""
        return await call(ctx, "GET", "/v2/history", {"limit": limit, "since": since, "artist": artist or None})

    # MARK: - Getting music

    @server.tool(annotations=READ)
    async def find_music(ctx: Context, query: str) -> Any:
        """Search what can be got (YouTube Music's catalog), marked when the library already has it."""
        return await call(ctx, "GET", "/v2/catalog/search", {"q": query})

    @server.tool()
    async def get_music(ctx: Context, artist: str, title: str, kind: str = "album", album_id: str = "",
                        with_album: bool = False) -> Any:
        """Request an album or song from Soulseek (lossless, checked, added to the library).
        album_id = the catalog's albumId from find_music, when there is one."""
        return await call(ctx, "POST", "/v2/requests", body={"kind": kind, "artist": artist, "title": title,
                                                              "albumId": album_id or None, "album_too": with_album})

    @server.tool(annotations=READ)
    async def requests(ctx: Context) -> Any:
        """Soulseek requests and where each stands."""
        return await call(ctx, "GET", "/v2/requests")

    # MARK: - Everything else

    @server.tool(annotations=READ)
    async def recent_events(ctx: Context, since: int = 0, types: str = "", limit: int = 50) -> Any:
        """What happened lately: playback, likes, playlists, new albums, requests, recaps (types = prefixes)."""
        return await call(ctx, "GET", "/v2/events", {"since": since, "types": types, "limit": limit})

    @server.tool()
    async def subsonic(ctx: Context, method: str, params: dict[str, Any] | None = None, confirm: bool = False) -> Any:
        """Any Subsonic/OpenSubsonic API call (e.g. getAlbumList2, getSimilarSongs2, startScan), signed in as
        the owner. Deleting methods need confirm."""
        if deletes(method, params) and not confirm:
            return refuse(f"call {method}, which deletes or removes something")
        return await call(ctx, "POST", f"/v2/subsonic/{method}", body=params or {})

    @server.tool()
    async def api(ctx: Context, method: str, path: str, params: dict[str, Any] | None = None, body: Any = None,
                  confirm: bool = False) -> Any:
        """Any music API call: method GET/POST/PUT/PATCH/DELETE, path under /v2 (e.g. /v2/keys, /v2/webhooks,
        /v2/navidrome/user, /v2/sonic/radio). The list is GET /openapi.json. DELETE needs confirm."""
        if not path.startswith("/v2/"):
            raise ToolError("path starts with /v2/")
        if method.upper() == "DELETE" and not confirm:
            return refuse(f"DELETE {path}")
        if isinstance(body, str):
            try:
                body = json.loads(body)
            except ValueError:
                pass
        return await call(ctx, method.upper(), path, params, body)

    return server
