"""The music server itself, Navidrome, from sonic's side: its Subsonic API, signed in as
its user, and a watch on its database for what changes there whoever changes it.

**Signing in.** sonic has no account of its own on Navidrome: it acts as the user, with the
sign-in an app hands it when it links (`POST /v2/auth/app`), kept in `navidrome-auth.json`
(readable by the service only). A password lets it sign each call afresh (Subsonic's salted
token); an app that sends only a token and salt is used as it came. Nothing is asked of
Navidrome until a sign-in is there; `/v2/subsonic/*` answers 503 meanwhile.

**The watch.** Navidrome's database is read every few seconds, read-only: plays counted
(`scrobbles`), likes and ratings (`annotation`), playlists, albums added, and library
scans. Each change is an event (`events.TYPES`), wherever it was made: the apps, Feishin,
Navidrome's web page, or this API."""

from __future__ import annotations

import hashlib
import json
import logging
import secrets
import sqlite3
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

from .keys import Secrets

log = logging.getLogger("sonic.navidrome")

CLIENT = "sonic"
API_VERSION = "1.16.1"

#: Subsonic methods by what they need. Anything not named is `admin`, so a method
#: added later is safe until it is sorted.
READ_METHODS = {
    "ping", "getLicense", "getOpenSubsonicExtensions", "getMusicFolders", "getIndexes", "getMusicDirectory",
    "getGenres", "getArtists", "getArtist", "getAlbum", "getSong", "getVideos", "getVideoInfo",
    "getArtistInfo", "getArtistInfo2", "getAlbumInfo", "getAlbumInfo2", "getSimilarSongs",
    "getSimilarSongs2", "getTopSongs", "getAlbumList", "getAlbumList2", "getRandomSongs",
    "getSongsByGenre", "getNowPlaying", "getStarred", "getStarred2", "search", "search2", "search3",
    "getPlaylists", "getPlaylist", "stream", "download", "hls", "getCaptions", "getCoverArt", "getLyrics",
    "getLyricsBySongId", "getAvatar", "getPlayQueue", "getPlayQueueByIndex", "getShares",
    "getPodcasts", "getNewestPodcasts", "getInternetRadioStations", "getUser", "getScanStatus",
    "getBookmarks", "tokenInfo",
}
PLAY_METHODS = {"jukeboxControl"}
LIBRARY_METHODS = {
    "star", "unstar", "setRating", "scrobble", "createPlaylist", "updatePlaylist", "savePlayQueue",
    "savePlayQueueByIndex", "createBookmark", "createShare", "updateShare",
}
#: Admin, and the MCP server asks before it does them: they lose something.
DELETING_METHODS = {"deletePlaylist", "deleteShare", "deleteBookmark", "deleteInternetRadioStation",
                    "deletePodcastChannel", "deletePodcastEpisode", "deleteUser"}
#: Answers that are bytes, not JSON.
BINARY_METHODS = {"stream", "download", "hls", "getCoverArt", "getAvatar", "getCaptions"}


def scope_for(method: str) -> str:
    if method in READ_METHODS:
        return "read"
    if method in PLAY_METHODS:
        return "play"
    if method in LIBRARY_METHODS:
        return "library"
    return "admin"


def deletes(method: str, params: dict | None = None) -> bool:
    """Whether a call loses something: a deleting method, or a playlist update that takes
    songs off it."""
    if method in DELETING_METHODS:
        return True
    return method == "updatePlaylist" and bool((params or {}).get("songIndexToRemove"))


class SubsonicError(Exception):
    def __init__(self, status: int, message: str, code: int | None = None):
        super().__init__(message)
        self.status, self.message, self.code = status, message, code


class Navidrome:
    def __init__(self, base_url: str, data_dir: Path):
        self.base_url = base_url.rstrip("/")
        self._secrets = Secrets(data_dir / "navidrome-auth.json")

    # MARK: - Signing in

    @property
    def signed_in(self) -> bool:
        auth = self._secrets.load()
        return bool(auth.get("u") and (auth.get("p") or (auth.get("t") and auth.get("s"))))

    @property
    def user(self) -> str | None:
        return self._secrets.load().get("u")

    def _auth(self) -> dict:
        auth = self._secrets.load()
        if not auth.get("u"):
            raise SubsonicError(503, "sonic has no sign-in for the music server yet: open the Music app "
                                     "once so it links, or POST /v2/auth/app")
        if auth.get("p"):
            salt = secrets.token_hex(6)
            return {"u": auth["u"], "t": hashlib.md5((auth["p"] + salt).encode()).hexdigest(), "s": salt}
        return {"u": auth["u"], "t": auth["t"], "s": auth["s"]}

    def adopt(self, user: str, password: str | None = None, token: str | None = None, salt: str | None = None) -> dict:
        """A sign-in from an app, checked with the server first. Returns `getUser`'s answer."""
        if password:
            salt_ = secrets.token_hex(6)
            trial = {"u": user, "t": hashlib.md5((password + salt_).encode()).hexdigest(), "s": salt_}
        elif token and salt:
            trial = {"u": user, "t": token, "s": salt}
        else:
            raise SubsonicError(400, "a sign-in needs the user and its password, or a token and salt")
        answer = self._call("getUser", {"username": user}, trial)
        details = answer.get("user", {})
        stored = {"u": user, **({"p": password} if password else {"t": token, "s": salt})}
        current = self._secrets.load()
        # A password beats a token; an admin's beats anyone else's.
        if not current.get("u") or password or not current.get("p"):
            if details.get("adminRole") or not current.get("u"):
                self._secrets.save(stored)
        return details

    def check(self, user: str, token: str, salt: str) -> dict:
        """Whether a Subsonic sign-in is good, and whose it is: `getUser`'s answer."""
        return self._call("getUser", {"username": user}, {"u": user, "t": token, "s": salt}).get("user", {})

    @property
    def password(self) -> str | None:
        return self._secrets.load().get("p")

    # MARK: - Calls

    def _url(self, method: str, params: dict, auth: dict) -> str:
        query = [("c", CLIENT), ("v", API_VERSION), ("f", "json"), *auth.items()]
        for name, value in params.items():
            if value is None:
                continue
            for item in (value if isinstance(value, (list, tuple)) else [value]):
                query.append((name, str(item).lower() if isinstance(item, bool) else str(item)))
        return f"{self.base_url}/rest/{method}?{urllib.parse.urlencode(query)}"

    def _call(self, method: str, params: dict, auth: dict) -> dict:
        try:
            with urllib.request.urlopen(self._url(method, params, auth), timeout=30) as response:
                body = json.load(response)
        except urllib.error.HTTPError as error:
            raise SubsonicError(502, f"the music server answered {error.code}") from error
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            raise SubsonicError(503, f"the music server is not answering: {error}") from error
        answer = body.get("subsonic-response", {})
        if answer.get("status") != "ok":
            failure = answer.get("error", {})
            code = failure.get("code")
            status = {40: 401, 41: 401, 50: 403, 70: 404, 10: 400}.get(code, 400)
            raise SubsonicError(status, failure.get("message") or "the music server refused", code)
        return answer

    def call(self, method: str, **params) -> dict:
        """One Subsonic call as the user; the answer without its envelope's status."""
        return self._call(method, params, self._auth())

    def call_params(self, method: str, params: dict) -> dict:
        return self._call(method, params, self._auth())

    def open_binary(self, method: str, params: dict, range_header: str | None = None):
        """A stream, download or cover, opened: the caller reads it and closes it."""
        request = urllib.request.Request(self._url(method, params, self._auth()))
        if range_header:
            request.add_header("Range", range_header)
        try:
            return urllib.request.urlopen(request, timeout=60)
        except urllib.error.HTTPError as error:
            raise SubsonicError(error.code if error.code in (404, 416) else 502,
                                f"the music server answered {error.code}") from error
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            raise SubsonicError(503, f"the music server is not answering: {error}") from error

    def media_url(self, method: str, params: dict) -> str:
        """An address a player can fetch directly (streams carry their own sign-in)."""
        return self._url(method, params, self._auth())

    # MARK: - Navidrome's own API (its web page's), for what Subsonic lacks

    def native(self, method: str, path: str, body: dict | None = None, query: str = "") -> tuple[int, object]:
        """`/api/<path>` with a session made from the stored password. 503 without one."""
        password = self.password
        if not password:
            raise SubsonicError(503, "Navidrome's own API needs the password: link an app that sends it")
        token = self._native_token(password)
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(f"{self.base_url}/api/{path.lstrip('/')}{'?' + query if query else ''}",
                                         data=data, method=method,
                                         headers={"X-ND-Authorization": f"Bearer {token}",
                                                  **({"Content-Type": "application/json"} if data else {})})
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                raw = response.read()
                return response.status, (json.loads(raw) if raw else None)
        except urllib.error.HTTPError as error:
            raw = error.read()
            try:
                return error.code, json.loads(raw)
            except ValueError:
                return error.code, {"error": raw.decode(errors="replace")[:500]}

    _native: tuple[str, float] | None = None

    def _native_token(self, password: str) -> str:
        if self._native and time.time() - self._native[1] < 3600:
            return self._native[0]
        request = urllib.request.Request(f"{self.base_url}/auth/login", method="POST",
                                         data=json.dumps({"username": self.user, "password": password}).encode(),
                                         headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=15) as response:
            token = json.load(response)["token"]
        self._native = (token, time.time())
        return token


class Watch:
    """Navidrome's database, read every few seconds for changes; each one an event."""

    def __init__(self, db_path: Path, emit, every: float = 8.0):
        self.db_path = db_path
        self.emit = emit
        self.every = every
        self._state: dict | None = None

    def start(self) -> None:
        threading.Thread(target=self._forever, name="navidrome-watch", daemon=True).start()

    def _forever(self) -> None:
        while True:
            try:
                self.look()
            except sqlite3.Error as error:
                log.warning("could not read Navidrome's database: %s", error)
            except Exception:  # noqa: BLE001 — never stop watching
                log.exception("watch failed")
            time.sleep(self.every)

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(f"file:{self.db_path}?mode=ro", uri=True, timeout=5)
        connection.row_factory = sqlite3.Row
        return connection

    def look(self) -> None:
        connection = self._connect()
        try:
            state = self._read(connection)
            if self._state is not None:
                self._compare(connection, self._state, state)
            self._state = state
        finally:
            connection.close()

    @staticmethod
    def _read(connection: sqlite3.Connection) -> dict:
        marks = {(r["item_type"], r["item_id"]): (bool(r["starred"]), int(r["rating"] or 0))
                 for r in connection.execute(
                     "select item_type, item_id, starred, rating from annotation where starred or rating > 0")}
        playlists = {r["id"]: (r["name"], r["song_count"], r["updated_at"])
                     for r in connection.execute("select id, name, song_count, updated_at from playlist")}
        scrobble = connection.execute("select coalesce(max(id), 0) from scrobbles").fetchone()[0]
        album = connection.execute("select coalesce(max(created_at), '') from album").fetchone()[0]
        scans = tuple(r[0] for r in connection.execute("select last_scan_at from library order by id"))
        return {"marks": marks, "playlists": playlists, "scrobble": scrobble, "album": album, "scans": scans}

    def _compare(self, connection: sqlite3.Connection, old: dict, new: dict) -> None:
        for key in new["marks"].keys() | old["marks"].keys():
            before, after = old["marks"].get(key, (False, 0)), new["marks"].get(key, (False, 0))
            if before == after:
                continue
            item = describe(connection, *key)
            if before[0] != after[0]:
                self.emit("library.starred" if after[0] else "library.unstarred", item)
            if before[1] != after[1]:
                self.emit("library.rated", {**item, "rating": after[1], "was": before[1]})
        for playlist_id in new["playlists"].keys() | old["playlists"].keys():
            before, after = old["playlists"].get(playlist_id), new["playlists"].get(playlist_id)
            if before == after:
                continue
            if before is None:
                self.emit("playlist.created", {"id": playlist_id, "name": after[0], "songs": after[1]})
            elif after is None:
                self.emit("playlist.deleted", {"id": playlist_id, "name": before[0]})
            else:
                self.emit("playlist.changed", {"id": playlist_id, "name": after[0], "songs": after[1],
                                               "was": {"name": before[0], "songs": before[1]}})
        if new["scrobble"] > old["scrobble"]:
            for row in connection.execute(
                    "select s.id, s.submission_time, m.id as song, m.title, m.artist, m.album, m.duration "
                    "from scrobbles s join media_file m on m.id = s.media_file_id where s.id > ? order by s.id limit 50",
                    (old["scrobble"],)):
                self.emit("listen.recorded", {"song": {"id": row["song"], "title": row["title"], "artist": row["artist"],
                                                       "album": row["album"], "duration": row["duration"]},
                                              "at": row["submission_time"]})
        if new["album"] > old["album"]:
            for row in connection.execute(
                    "select id, name, album_artist, max_year, song_count, created_at from album "
                    "where created_at > ? order by created_at limit 50", (old["album"],)):
                self.emit("library.album_added", {"id": row["id"], "name": row["name"], "artist": row["album_artist"],
                                                  "year": row["max_year"], "songs": row["song_count"]})
        if new["scans"] != old["scans"]:
            self.emit("library.scan_finished", {"at": max(new["scans"]) if new["scans"] else None})


def describe(connection: sqlite3.Connection, item_type: str, item_id: str) -> dict:
    """What a liked or rated thing is, by its kind."""
    item = {"kind": {"media_file": "song"}.get(item_type, item_type), "id": item_id}
    try:
        if item_type == "media_file":
            row = connection.execute("select title, artist, album from media_file where id = ?", (item_id,)).fetchone()
            if row:
                item.update(title=row["title"], artist=row["artist"], album=row["album"])
        elif item_type == "album":
            row = connection.execute("select name, album_artist from album where id = ?", (item_id,)).fetchone()
            if row:
                item.update(name=row["name"], artist=row["album_artist"])
        elif item_type == "artist":
            row = connection.execute("select name from artist where id = ?", (item_id,)).fetchone()
            if row:
                item.update(name=row["name"])
    except sqlite3.Error:
        pass
    return item


class GrabWatch:
    """The Soulseek requests (`music-grab serve`), read every so often; a move is an event."""

    def __init__(self, grab, emit, every: float = 20.0):
        self.grab = grab
        self.emit = emit
        self.every = every
        self._states: dict[str, str] | None = None

    def start(self) -> None:
        threading.Thread(target=self._forever, name="grab-watch", daemon=True).start()

    def _forever(self) -> None:
        while True:
            try:
                self.look()
            except Exception:  # noqa: BLE001
                log.exception("request watch failed")
            time.sleep(self.every)

    def look(self) -> None:
        status, answer = self.grab.forward("GET", "requests")
        if status != 200 or not isinstance(answer, dict):
            return
        states = {}
        for item in answer.get("items", []):
            states[item["id"]] = item.get("state") or ""
            if self._states is None:
                continue
            before = self._states.get(item["id"])
            if before == states[item["id"]]:
                continue
            data = {"id": item["id"], "kind": item.get("kind"), "artist": item.get("artist"),
                    "title": item.get("title"), "state": states[item["id"]], "was": before}
            kind = {"done": "request.done", "failed": "request.failed"}.get(states[item["id"]], "request.changed")
            self.emit(kind, data)
        self._states = states
