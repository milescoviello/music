"""`/v2`: the music API. Every call takes a key (`Authorization: Bearer smk_...`, or
`X-Music-Key`, or `?key=` for addresses a player fetches) and needs the scope named on it
(see `keys`). The interactive reference is at `/docs`."""

from __future__ import annotations

import asyncio
import json
import random
import time
from typing import Any

from fastapi import APIRouter, Body, Depends, HTTPException, Query, Request, WebSocket, WebSocketDisconnect
from fastapi.responses import JSONResponse, Response, StreamingResponse
from starlette.concurrency import run_in_threadpool, iterate_in_threadpool

from . import history as hist
from .devices import Unreachable
from .events import TYPES, matches
from .keys import SCOPES, Key, KeyError_
from .navidrome import BINARY_METHODS, SubsonicError, deletes, scope_for

SSE_HEADERS = {"Cache-Control": "no-store", "X-Accel-Buffering": "no"}


def token_of(request: Request | WebSocket) -> str | None:
    header = request.headers.get("authorization", "")
    if header.lower().startswith("bearer "):
        return header[7:].strip()
    return request.headers.get("x-music-key") or request.query_params.get("key")


def make_router(music) -> APIRouter:
    router = APIRouter(prefix="/v2")

    def authenticate(request: Request) -> Key:
        try:
            key = music.keys.check(token_of(request))
        except KeyError_ as error:
            raise HTTPException(error.status, error.message) from error
        request.state.key = key
        return key

    def need(scope: str):
        def check(key: Key = Depends(authenticate)) -> Key:
            if not key.allows(scope):
                raise HTTPException(403, f"this key cannot do that: it needs the '{scope}' scope")
            return key
        return check

    read, play, library, get, admin = (Depends(need(s)) for s in SCOPES)

    async def subsonic(method: str, **params) -> dict:
        try:
            return await run_in_threadpool(music.navidrome.call_params, method, params)
        except SubsonicError as error:
            raise HTTPException(error.status, error.message) from error

    # MARK: - Signing in, keys

    @router.post("/auth/app", tags=["keys"], summary="Link an app: its music-server sign-in for a device key")
    async def link_app(body: dict = Body(...)):
        """`{device, name, kind, version?, u, p}` (or `t` and `s` instead of `p`). The sign-in is
        checked with the music server; an admin's gets a key with every scope. Asking again
        for the same device returns a fresh key and retires the old one."""
        device, name, user = str(body.get("device") or ""), str(body.get("name") or ""), str(body.get("u") or "")
        if not 0 < len(device) <= 64 or not user:
            raise HTTPException(400, "device and u are needed")
        try:
            details = await run_in_threadpool(music.navidrome.adopt, user, body.get("p"), body.get("t"), body.get("s"))
        except SubsonicError as error:
            raise HTTPException(error.status, error.message) from error
        scopes = list(SCOPES) if details.get("adminRole") else ["read", "play", "library", "get"]
        old = music.keys.device_key(device)
        if old:
            music.keys.revoke(old.id)
        key, token = music.keys.create(f"{name or 'Device'} (app)", scopes, kind="device", device=device)
        return {"key": token, "id": key.id, "scopes": sorted(key.scopes, key=SCOPES.index), "device": device}

    @router.get("/me", tags=["keys"], summary="The key this request used")
    def me(key: Key = read):
        return key.json()

    @router.get("/keys", tags=["keys"], summary="Every key (never their tokens)")
    def keys_list(revoked: bool = False, key: Key = admin):
        return {"items": [k.json() for k in music.keys.all(include_revoked=revoked)], "scopes": list(SCOPES)}

    @router.post("/keys", tags=["keys"], summary="Make a key; its token is shown once")
    def keys_create(body: dict = Body(...), key: Key = admin):
        try:
            made, token = music.keys.create(str(body.get("name") or ""), body.get("scopes") or ["read"],
                                            kind=str(body.get("kind") or "integration"))
        except ValueError as error:
            raise HTTPException(400, str(error)) from error
        music.bus.emit("key.created", {"id": made.id, "name": made.name, "scopes": sorted(made.scopes)})
        return {**made.json(), "key": token}

    @router.patch("/keys/{key_id}", tags=["keys"], summary="Rename a key or change its scopes")
    def keys_update(key_id: str, body: dict = Body(...), key: Key = admin):
        try:
            changed = music.keys.update(key_id, body.get("name"), body.get("scopes"))
        except ValueError as error:
            raise HTTPException(400, str(error)) from error
        if changed is None:
            raise HTTPException(404, "no such key")
        return changed.json()

    @router.delete("/keys/{key_id}", tags=["keys"], summary="Revoke a key")
    def keys_revoke(key_id: str, key: Key = admin):
        if not music.keys.revoke(key_id):
            raise HTTPException(404, "no such key, or already revoked")
        music.bus.emit("key.revoked", {"id": key_id})
        return {"revoked": key_id}

    # MARK: - Status

    @router.get("/status", tags=["server"], summary="The server, its parts, and what is linked")
    def status(key: Key = read):
        return {
            "server": "music-server/2", "sonic": music.service.status() if music.service else None,
            "navidrome": {"url": music.navidrome.base_url, "signedIn": music.navidrome.signed_in,
                          "user": music.navidrome.user, "nativeApi": bool(music.navidrome.password)},
            "devices": music.hub.listing(), "events": {"types": len(TYPES)},
            "time": time.time(),
        }

    # MARK: - Library (Subsonic, passed through and made plain)

    @router.get("/search", tags=["library"], summary="Artists, albums and songs matching words")
    async def search(q: str, artists: int = 5, albums: int = 10, songs: int = 20, key: Key = read):
        answer = await subsonic("search3", query=q, artistCount=artists, albumCount=albums, songCount=songs)
        found = answer.get("searchResult3", {})
        return {"artists": found.get("artist", []), "albums": found.get("album", []), "songs": found.get("song", [])}

    @router.get("/artists", tags=["library"], summary="Every artist, A to Z")
    async def artists(key: Key = read):
        answer = await subsonic("getArtists")
        return {"items": [a for index in answer.get("artists", {}).get("index", []) for a in index.get("artist", [])]}

    @router.get("/artists/{artist_id}", tags=["library"], summary="An artist, its albums, its top songs")
    async def artist(artist_id: str, key: Key = read):
        answer = (await subsonic("getArtist", id=artist_id)).get("artist", {})
        try:
            top = (await subsonic("getTopSongs", artist=answer.get("name", ""), count=20)).get("topSongs", {}).get("song", [])
        except HTTPException:
            top = []
        return {**answer, "topSongs": top}

    @router.get("/albums", tags=["library"], summary="Albums by a list: newest, recent, frequent, random, starred, byYear, byGenre…")
    async def albums(type: str = "newest", size: int = 20, offset: int = 0, fromYear: int | None = None,
                     toYear: int | None = None, genre: str | None = None, key: Key = read):
        answer = await subsonic("getAlbumList2", type=type, size=min(size, 500), offset=offset,
                                fromYear=fromYear, toYear=toYear, genre=genre)
        return {"items": answer.get("albumList2", {}).get("album", [])}

    @router.get("/albums/{album_id}", tags=["library"], summary="An album and its songs")
    async def album(album_id: str, key: Key = read):
        return (await subsonic("getAlbum", id=album_id)).get("album", {})

    @router.get("/songs/{song_id}", tags=["library"], summary="A song")
    async def song(song_id: str, key: Key = read):
        return (await subsonic("getSong", id=song_id)).get("song", {})

    @router.get("/songs/{song_id}/lyrics", tags=["library"], summary="A song's lyrics, timed where there are")
    async def lyrics(song_id: str, key: Key = read):
        answer = await subsonic("getLyricsBySongId", id=song_id)
        return {"items": answer.get("lyricsList", {}).get("structuredLyrics", [])}

    @router.get("/songs/{song_id}/stream", tags=["library"], summary="The song's audio (byte ranges work)")
    async def stream(song_id: str, request: Request, format: str | None = None, maxBitRate: int | None = None,
                     key: Key = read):
        return await binary("stream", {"id": song_id, "format": format, "maxBitRate": maxBitRate}, request)

    @router.get("/cover/{cover_id}", tags=["library"], summary="Cover art")
    async def cover(cover_id: str, request: Request, size: int | None = None, key: Key = read):
        return await binary("getCoverArt", {"id": cover_id, "size": size}, request)

    async def binary(method: str, params: dict, request: Request) -> Response:
        try:
            upstream = await run_in_threadpool(music.navidrome.open_binary, method,
                                               {k: v for k, v in params.items() if v is not None},
                                               request.headers.get("range"))
        except SubsonicError as error:
            raise HTTPException(error.status, error.message) from error
        headers = {name: upstream.headers[name] for name in ("Content-Length", "Content-Range", "Accept-Ranges",
                                                              "Cache-Control", "ETag", "Last-Modified")
                   if upstream.headers.get(name)}

        def chunks():
            with upstream:
                while chunk := upstream.read(65536):
                    yield chunk
        return StreamingResponse(iterate_in_threadpool(chunks()), status_code=upstream.status,
                                 media_type=upstream.headers.get("Content-Type"), headers=headers)

    @router.get("/starred", tags=["library"], summary="Everything liked")
    async def starred(key: Key = read):
        answer = (await subsonic("getStarred2")).get("starred2", {})
        return {"artists": answer.get("artist", []), "albums": answer.get("album", []), "songs": answer.get("song", [])}

    @router.post("/likes", tags=["library"], summary="Like a song, album or artist")
    async def like(body: dict = Body(...), key: Key = library):
        await subsonic("star", **_annotate(body))
        return {"liked": True}

    @router.delete("/likes", tags=["library"], summary="Take a like back")
    async def unlike(kind: str = "song", id: str = Query(...), key: Key = library):
        await subsonic("unstar", **_annotate({"kind": kind, "id": id}))
        return {"liked": False}

    @router.put("/ratings", tags=["library"], summary="Rate 0 to 5 (0 clears)")
    async def rate(body: dict = Body(...), key: Key = library):
        rating = int(body.get("rating", 0))
        if not 0 <= rating <= 5:
            raise HTTPException(400, "rating is 0 to 5")
        item_id = str(body.get("id"))
        await refuse_if_rated(item_id)
        await subsonic("setRating", id=item_id, rating=rating)
        return {"rating": rating}

    @router.get("/playlists", tags=["playlists"], summary="Every playlist")
    async def playlists(key: Key = read):
        return {"items": (await subsonic("getPlaylists")).get("playlists", {}).get("playlist", [])}

    @router.get("/playlists/{playlist_id}", tags=["playlists"], summary="A playlist and its songs")
    async def playlist(playlist_id: str, key: Key = read):
        return (await subsonic("getPlaylist", id=playlist_id)).get("playlist", {})

    @router.post("/playlists", tags=["playlists"], summary="Make a playlist: {name, songs: [ids]}")
    async def playlist_create(body: dict = Body(...), key: Key = library):
        answer = await subsonic("createPlaylist", name=str(body.get("name") or "New Playlist"),
                                songId=[str(s) for s in body.get("songs") or []])
        return answer.get("playlist", {})

    @router.patch("/playlists/{playlist_id}", tags=["playlists"],
                  summary="Rename, comment, add songs ({add: [ids]}) or take some off ({remove: [indexes]}, admin)")
    async def playlist_update(playlist_id: str, body: dict = Body(...), key: Key = library):
        remove = [int(i) for i in body.get("remove") or []]
        if remove and not key.allows("admin"):
            raise HTTPException(403, "taking songs off a playlist needs the 'admin' scope")
        await subsonic("updatePlaylist", playlistId=playlist_id, name=body.get("name"), comment=body.get("comment"),
                       public=body.get("public"), songIdToAdd=[str(s) for s in body.get("add") or []],
                       songIndexToRemove=remove)
        return (await subsonic("getPlaylist", id=playlist_id)).get("playlist", {})

    @router.delete("/playlists/{playlist_id}", tags=["playlists"], summary="Delete a playlist")
    async def playlist_delete(playlist_id: str, key: Key = admin):
        await subsonic("deletePlaylist", id=playlist_id)
        return {"deleted": playlist_id}

    @router.post("/library/scan", tags=["library"], summary="Ask the music server to scan the library")
    async def scan(full: bool = False, key: Key = admin):
        return (await subsonic("startScan", fullScan=full)).get("scanStatus", {})

    @router.api_route("/subsonic/{method}", methods=["GET", "POST"], tags=["passthrough"],
                      summary="Any Subsonic/OpenSubsonic call, signed in as the user")
    async def subsonic_any(method: str, request: Request, key: Key = Depends(authenticate)):
        """Query parameters (repeat a name for a list) are passed on; the scope needed follows the
        method: reading is `read`, likes/ratings/playlists `library`, the rest `admin`."""
        scope = scope_for(method)
        if not key.allows(scope):
            raise HTTPException(403, f"{method} needs the '{scope}' scope")
        params: dict[str, Any] = {}
        for name, value in request.query_params.multi_items():
            if name in ("key", "u", "t", "s", "p", "c", "v", "f"):
                continue
            params.setdefault(name, []).append(value)
        if request.method == "POST" and request.headers.get("content-type", "").startswith("application/json"):
            body = await request.json()
            if isinstance(body, dict):
                params.update(body)
        if method == "setRating":
            for item_id in params.get("id") or []:
                await refuse_if_rated(str(item_id))
        if method in BINARY_METHODS:
            return await binary(method, params, request)
        try:
            answer = await run_in_threadpool(music.navidrome.call_params, method, params)
        except SubsonicError as error:
            raise HTTPException(error.status, error.message) from error
        return {k: v for k, v in answer.items() if k not in ("status", "version", "type", "serverVersion", "openSubsonic")}

    @router.api_route("/navidrome/{path:path}", methods=["GET", "POST", "PUT", "PATCH", "DELETE"],
                      tags=["passthrough"], summary="Navidrome's own API (its web page's): users, players, settings")
    async def navidrome_any(path: str, request: Request, key: Key = admin):
        body = await request.json() if request.method in ("POST", "PUT", "PATCH") and await request.body() else None
        try:
            status_code, answer = await run_in_threadpool(music.navidrome.native, request.method, path, body,
                                                          request.url.query)
        except SubsonicError as error:
            raise HTTPException(error.status, error.message) from error
        return JSONResponse(answer, status_code=status_code)

    # MARK: - Devices and playback

    @router.get("/devices", tags=["playback"], summary="Every device, linked now or before")
    def devices(key: Key = read):
        return {"items": music.hub.listing(), "active": (music.hub.active() or None) and music.hub.active().id}

    @router.get("/now", tags=["playback"], summary="What plays now, and where")
    def now(key: Key = read):
        device = music.hub.active()
        if device is None:
            return {"playing": False, "device": None}
        return {"playing": bool(device.state and device.state.get("isPlaying")), "device": device.json(),
                "session": music.hub.session}

    @router.post("/devices/{device}/command", tags=["playback"],
                 summary="One RemoteCommand to a device: {action: play|pause|toggle|next|previous|seek|skip|volume|…}")
    async def device_command(device: str, command: dict = Body(...), key: Key = play):
        return await send_command(device, command)

    async def send_command(device_name: str | None, command: dict) -> dict:
        target = music.hub.find(device_name)
        if target is None:
            raise HTTPException(404, f"no device called {device_name!r}" if device_name else "no devices yet")
        try:
            status_code, answer = await music.hub.ask(target.id, "command", command=command)
        except Unreachable as error:
            raise HTTPException(504, str(error)) from error
        if status_code >= 400:
            raise HTTPException(409, f"{target.name} could not do that now")
        return {"device": target.id, "deviceName": target.name, "done": True}

    @router.post("/control", tags=["playback"], summary="Play, pause, next, seek… where music is (or a named device)")
    async def control(body: dict = Body(...), key: Key = play):
        command = {k: v for k, v in body.items() if k != "device"}
        if "action" not in command:
            raise HTTPException(400, "action is needed")
        return await send_command(body.get("device"), command)

    @router.post("/play", tags=["playback"],
                 summary="Play something somewhere: {kind: song|album|artist|playlist|radio|search|liked, id?, query?, device?, shuffled?}")
    async def play_this(body: dict = Body(...), key: Key = play):
        songs, source = await resolve(body)
        if not songs:
            raise HTTPException(404, "nothing to play there")
        command = {"action": "playSongs", "songs": songs, "index": int(body.get("index") or 0), "source": source,
                   "shuffled": bool(body.get("shuffled"))}
        result = await send_command(body.get("device"), command)
        return {**result, "songs": len(songs), "source": source, "first": songs[0].get("title")}

    @router.post("/queue", tags=["playback"],
                 summary="Add to the queue: {action: playNext|addToUpNext|append, kind/id or songs: [ids], device?}")
    async def queue_add(body: dict = Body(...), key: Key = play):
        action = body.get("action", "addToUpNext")
        if action not in ("playNext", "addToUpNext", "append"):
            raise HTTPException(400, "action is playNext, addToUpNext or append")
        if body.get("songs"):
            songs = [(await subsonic("getSong", id=str(i))).get("song") for i in body["songs"]]
        else:
            songs, _ = await resolve(body)
        return await send_command(body.get("device"), {"action": action, "songs": [s for s in songs if s]})

    @router.get("/queue", tags=["playback"], summary="The shared queue (the session)")
    def queue_get(key: Key = read):
        return music.hub.session or {}

    async def resolve(body: dict) -> tuple[list[dict], str]:
        """What a play request means, as songs."""
        kind, item, query = body.get("kind", "search"), body.get("id"), body.get("query")
        if kind == "song":
            song_ = (await subsonic("getSong", id=item)).get("song", {})
            if body.get("withAlbum") and song_.get("albumId"):
                album_ = (await subsonic("getAlbum", id=song_["albumId"])).get("album", {})
                songs = album_.get("song", [])
                body["index"] = next((i for i, s in enumerate(songs) if s.get("id") == item), 0)
                return songs, album_.get("name", "")
            return [song_], song_.get("title", "")
        if kind == "album":
            album_ = (await subsonic("getAlbum", id=item)).get("album", {})
            return album_.get("song", []), album_.get("name", "")
        if kind == "playlist":
            list_ = (await subsonic("getPlaylist", id=item)).get("playlist", {})
            return list_.get("entry", []), list_.get("name", "")
        if kind == "artist":
            artist_ = (await subsonic("getArtist", id=item)).get("artist", {})
            songs = []
            for album_ in artist_.get("album", []):
                songs += (await subsonic("getAlbum", id=album_["id"])).get("album", {}).get("song", [])
            body.setdefault("shuffled", True)
            return songs, artist_.get("name", "")
        if kind == "liked":
            return (await subsonic("getStarred2")).get("starred2", {}).get("song", []), "Liked Songs"
        if kind == "radio":
            if not item:
                # Library radio: anything from the library, as the apps' Library Radio is.
                return (await subsonic("getRandomSongs", size=50)).get("randomSongs", {}).get("song", []), "Library Radio"
            ids = await run_in_threadpool(lambda: [hit.id for hit in (music.service.index.radio([item], [], 50) or [])])
            songs = []
            for song_id in ids[:50]:
                try:
                    songs.append((await subsonic("getSong", id=song_id)).get("song"))
                except HTTPException:
                    continue
            return [s for s in songs if s], "Radio"
        if kind == "search":
            if not query:
                raise HTTPException(400, "query is needed to play by search")
            found = (await subsonic("search3", query=query, artistCount=1, albumCount=1, songCount=1)).get("searchResult3", {})
            # A song named exactly wins, then an album, then an artist, then any song.
            plain = query.strip().lower()
            for song_ in found.get("song", []):
                if song_.get("title", "").lower() == plain:
                    return await resolve({**body, "kind": "song", "id": song_["id"], "withAlbum": True})
            if found.get("album"):
                return await resolve({**body, "kind": "album", "id": found["album"][0]["id"]})
            if found.get("artist"):
                return await resolve({**body, "kind": "artist", "id": found["artist"][0]["id"]})
            if found.get("song"):
                return await resolve({**body, "kind": "song", "id": found["song"][0]["id"], "withAlbum": True})
            return [], query
        raise HTTPException(400, "kind is song, album, artist, playlist, radio, liked or search")

    # The devices' own protocol, relayed: what the apps use to reach a device through here.

    @router.get("/devices/{device_id}/v1/info", tags=["link"], include_in_schema=False)
    def relay_info(device_id: str, key: Key = play):
        device = music.hub.devices.get(device_id)
        if device is None:
            raise HTTPException(404, "no such device")
        return {"id": device.id, "name": device.name, "version": 2, "addresses": device.addresses}

    @router.get("/devices/{device_id}/v1/events", tags=["link"], include_in_schema=False)
    def relay_events(device_id: str, key: Key = play):
        if device_id not in music.hub.devices:
            raise HTTPException(404, "no such device")
        return StreamingResponse(music.hub.follow(device_id, "events"), media_type="text/event-stream",
                                 headers=SSE_HEADERS)

    @router.get("/devices/{device_id}/v1/now/events", tags=["link"], include_in_schema=False)
    def relay_now_events(device_id: str, key: Key = play):
        if device_id not in music.hub.devices:
            raise HTTPException(404, "no such device")
        return StreamingResponse(music.hub.follow(device_id, "now"), media_type="text/event-stream", headers=SSE_HEADERS)

    @router.get("/devices/{device_id}/v1/now", tags=["link"], include_in_schema=False)
    async def relay_now(device_id: str, key: Key = play):
        # Asked of the device itself, so the time into the song is its time now: a handoff
        # starts from it. The last frame, moved on by the time since, only when it can't answer.
        try:
            status_code, answer = await music.hub.ask(device_id, "http", timeout=3, method="GET", path="/v1/now")
            if status_code == 200 and answer is not None:
                return answer
        except Unreachable:
            pass
        answer = music.hub.now(device_id, extrapolated=True)
        if answer is None:
            raise HTTPException(404, "nothing known of it")
        return answer

    @router.api_route("/devices/{device_id}/v1/{op:path}", methods=["GET", "POST"], tags=["link"],
                      include_in_schema=False)
    async def relay_rpc(device_id: str, op: str, request: Request, key: Key = play):
        body = None
        if request.method == "POST" and await request.body():
            body = await request.json()
        try:
            status_code, answer = await music.hub.ask(device_id, "http", method=request.method, path=f"/v1/{op}",
                                                      body=body)
        except Unreachable as error:
            raise HTTPException(504, str(error)) from error
        if answer is None:
            return Response(status_code=status_code)
        return JSONResponse(answer, status_code=status_code)

    @router.get("/link", tags=["link"], summary="A device's link: server-sent events down to it")
    def link(device: str, name: str = "", kind: str = "", version: str = "", addresses: str = "",
             port: int | None = None, key: Key = play):
        if key.kind == "device" and key.device and key.device != device:
            raise HTTPException(403, "this key belongs to another device")
        return StreamingResponse(
            music.hub.link(device, name, kind, version, [a for a in addresses.split(",") if a], port),
            media_type="text/event-stream", headers=SSE_HEADERS)

    # On the event loop, never a worker thread: these wake the relays' queues and the rpc
    # futures, which belong to the loop.
    @router.post("/link/frames", tags=["link"], summary="What a device tells its followers, posted up")
    async def link_frames(device: str, frames: list[dict] = Body(...), key: Key = play):
        try:
            music.hub.frames(device, frames)
        except KeyError as error:
            raise HTTPException(409, "link first: GET /v2/link") from error
        return Response(status_code=204)

    @router.post("/link/reply", tags=["link"], summary="A device's answer to an rpc")
    async def link_reply(body: dict = Body(...), key: Key = play):
        if not music.hub.reply(str(body.get("rid")), int(body.get("status") or 200), body.get("body")):
            raise HTTPException(410, "nobody is waiting for that answer any more")
        return Response(status_code=204)

    @router.get("/session/events", tags=["playback"], summary="The shared queue, as it changes (server-sent events)")
    def session_events(key: Key = read):
        return StreamingResponse(music.hub.follow("*", "session"), media_type="text/event-stream", headers=SSE_HEADERS)

    # MARK: - History and stats

    @router.get("/history", tags=["history"], summary="Plays, newest first, from every device and import")
    async def plays(since: float = 0, until: float | None = None, limit: int = 100, artist: str | None = None,
                    key: Key = read):
        everything = await run_in_threadpool(music.history.plays)
        chosen = [p for p in everything if p.at > since and (until is None or p.at < until)
                  and (not artist or hist._plain(p.artist) == hist._plain(artist))]
        return {"items": [p.json() for p in reversed(chosen[-min(limit, 5000):])], "total": len(chosen)}

    @router.get("/stats", tags=["history"],
                summary="Totals and top artists, albums and songs: period=today|yesterday|week|month|year|last-year|all, or start/end")
    async def stats(period: str = "week", start: str | None = None, end: str | None = None, top: int = 10,
                    key: Key = read):
        try:
            begin, finish, label = hist.period(period, start, end)
        except ValueError as error:
            raise HTTPException(400, str(error)) from error
        everything = await run_in_threadpool(music.history.plays)
        return {"period": label, **hist.stats(everything, begin, finish, min(top, 100))}

    @router.get("/stats/about", tags=["history"], summary="One artist, album or song across the whole history")
    async def stats_about(artist: str | None = None, album: str | None = None, song: str | None = None,
                          key: Key = read):
        everything = await run_in_threadpool(music.history.plays)
        try:
            return hist.about(everything, artist, song, album)
        except ValueError as error:
            raise HTTPException(400, str(error)) from error

    # MARK: - Getting music (Soulseek)

    @router.get("/catalog/search", tags=["requests"], summary="Albums and songs to get, marked when the library has them")
    async def catalog_search(q: str, limit: int = 12, key: Key = read):
        return await run_in_threadpool(music.service.catalog.search, q, min(limit, 30))

    @router.get("/requests", tags=["requests"], summary="Soulseek requests, newest first")
    async def requests_list(key: Key = read):
        status_code, answer = await run_in_threadpool(music.service.grab.forward, "GET", "requests")
        return JSONResponse(answer, status_code=status_code)

    @router.post("/requests", tags=["requests"],
                 summary="Get an album or song: {kind: album|song, artist, title, albumId?, album_too?}")
    async def requests_make(body: dict = Body(...), key: Key = get):
        body.setdefault("library", "my_music")
        if body.get("albumId") and not body.get("tracks"):
            found = await run_in_threadpool(lambda: _quiet(music.service.catalog.album, str(body["albumId"])))
            if found:
                body["tracks"] = found["tracks"]
                body.setdefault("year", found.get("year"))
        status_code, answer = await run_in_threadpool(music.service.grab.forward, "POST", "requests", body)
        return JSONResponse(answer, status_code=status_code)

    @router.post("/requests/{request_id}/{action}", tags=["requests"], summary="choose, retry or cancel a request")
    async def requests_act(request_id: str, action: str, body: dict | None = Body(None), key: Key = get):
        if action not in ("choose", "retry", "cancel"):
            raise HTTPException(404, "the actions are choose, retry and cancel")
        status_code, answer = await run_in_threadpool(music.service.grab.forward, "POST",
                                                      f"requests/{request_id}/{action}", body or {})
        return JSONResponse(answer, status_code=status_code)

    async def refuse_if_rated(item_id: str) -> None:
        """A score given in the apps is its owner's: the stars follow it, and only the apps change
        it. 409 for a thing that has one."""
        opinions = getattr(music.service, "opinions", None)
        if opinions is not None and await run_in_threadpool(opinions.scored, item_id):
            raise HTTPException(409, "rated in the app: its score and stars change only there")

    # MARK: - Everything sonic already did (/v1), under a key

    @router.api_route("/sonic/{path:path}", methods=["GET", "POST", "PUT", "DELETE"], tags=["passthrough"],
                      summary="Any of sonic's own endpoints (see the README): similar, radio, about, lyrics, videos…")
    async def sonic_any(path: str, request: Request, key: Key = Depends(authenticate)):
        scope = "read" if request.method == "GET" else ("get" if path.startswith(("lyrics/find", "grab/")) else "admin")
        if path in ("taste", "logs", "about/flag", "smooth", "standing", "twin",
                    "tracks/analysis", "lyrics/readings", "lyrics/translate"):
            scope = "read" if path not in ("taste", "logs") else "library"
        if not key.allows(scope):
            raise HTTPException(403, f"that needs the '{scope}' scope")
        # Scores, picks and notes are written by the apps only, through /v1 as each device
        # syncs: nothing reached with a key adds to them or takes from them.
        if path.startswith("opinions") and request.method != "GET":
            raise HTTPException(403, "ratings and notes change only in the apps")
        return await music.legacy.forward(request, f"/v1/{path}")

    # MARK: - Events

    @router.get("/events", tags=["events"], summary="Recent events after an id (types: prefixes, comma-separated)")
    def events(since: int = 0, types: str = "", limit: int = 100, key: Key = read):
        return {"items": music.bus.since(since, [t for t in types.split(",") if t], min(limit, 1000))}

    @router.get("/events/types", tags=["events"], summary="Every event type")
    def event_types(key: Key = read):
        return {"types": TYPES}

    @router.get("/events/stream", tags=["events"], summary="Events as they happen (server-sent events; Last-Event-ID resumes)")
    async def event_stream(request: Request, types: str = "", since: int | None = None, key: Key = read):
        wanted = [t for t in types.split(",") if t]
        after = since if since is not None else int(request.headers.get("last-event-id") or 0)

        async def frames():
            inbox = music.bus.subscribe()
            try:
                if after:
                    for event in music.bus.since(after, wanted, 1000):
                        yield _sse(event)
                while True:
                    try:
                        event = await asyncio.wait_for(inbox.get(), timeout=15)
                    except asyncio.TimeoutError:
                        yield ": ping\n\n"
                        continue
                    if not wanted or matches(event["type"], wanted):
                        yield _sse(event)
            finally:
                music.bus.unsubscribe(inbox)
        return StreamingResponse(frames(), media_type="text/event-stream", headers=SSE_HEADERS)

    @router.websocket("/events/ws")
    async def event_socket(socket: WebSocket, types: str = ""):
        try:
            key = music.keys.check(token_of(socket))
        except KeyError_:
            await socket.close(code=4401)
            return
        if not key.allows("read"):
            await socket.close(code=4403)
            return
        await socket.accept()
        wanted = [t for t in types.split(",") if t]
        inbox = music.bus.subscribe()
        try:
            while True:
                event = await inbox.get()
                if not wanted or matches(event["type"], wanted):
                    await socket.send_json(event)
        except WebSocketDisconnect:
            pass
        finally:
            music.bus.unsubscribe(inbox)

    @router.get("/webhooks", tags=["events"], summary="Every webhook (without secrets)")
    def hooks(key: Key = admin):
        return {"items": music.bus.hooks.public()}

    @router.post("/webhooks", tags=["events"], summary="Add a webhook: {url, types: [..], name?, secret?, style: plain|hermes}; its secret is shown once")
    def hook_add(body: dict = Body(...), key: Key = admin):
        try:
            return music.bus.hooks.add(body.get("url"), body.get("types") or ["*"], str(body.get("name") or ""),
                                       body.get("secret"), str(body.get("style") or "plain"))
        except ValueError as error:
            raise HTTPException(400, str(error)) from error

    @router.patch("/webhooks/{hook_id}", tags=["events"], summary="Change a webhook, or switch it on/off")
    def hook_update(hook_id: str, body: dict = Body(...), key: Key = admin):
        changed = music.bus.hooks.update(hook_id, **{k: body.get(k) for k in ("url", "types", "name", "enabled", "style")})
        if changed is None:
            raise HTTPException(404, "no such webhook")
        return changed

    @router.delete("/webhooks/{hook_id}", tags=["events"], summary="Remove a webhook")
    def hook_remove(hook_id: str, key: Key = admin):
        if not music.bus.hooks.remove(hook_id):
            raise HTTPException(404, "no such webhook")
        return {"removed": hook_id}

    @router.post("/webhooks/{hook_id}/test", tags=["events"], summary="Send a test event to one webhook")
    def hook_test(hook_id: str, key: Key = admin):
        hook = next((h for h in music.bus.hooks.all() if h["id"] == hook_id), None)
        if hook is None:
            raise HTTPException(404, "no such webhook")
        music.bus.hooks.deliver(hook, {"id": 0, "type": "test", "at": time.time(), "data": {"hello": "from music"}})
        return next(h for h in music.bus.hooks.public() if h["id"] == hook_id)

    return router


def _annotate(body: dict) -> dict:
    kind, item = body.get("kind", "song"), str(body.get("id") or "")
    if not item:
        raise HTTPException(400, "id is needed")
    return {{"song": "id", "album": "albumId", "artist": "artistId"}.get(kind, "id"): item}


def _sse(event: dict) -> str:
    return f"id: {event['id']}\nevent: {event['type']}\ndata: {json.dumps(event, separators=(',', ':'), ensure_ascii=False)}\n\n"


def _quiet(function, *args):
    try:
        return function(*args)
    except Exception:  # noqa: BLE001
        return None
