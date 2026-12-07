"""The terminal as a device: the link to the music server, both ways.

OWNER: the player agent (qwen/cli-player). See server/sonic/sonic/devices.py's docstring for the
protocol: `GET /v2/link` is a server-sent event stream of rpc commands down to this device
(answered with `POST /v2/link/reply {"rid","status","body"}`), and what the device would tell a
follower goes up with `POST /v2/link/frames`: the `hello`, `queue`, `state` and `now` frames its
own streams carry. Nothing on a timer: a frame is news.

The base URL comes from the client's `stream_url` (the contract), the auth from `auth_headers()`,
so the link needs nothing new from the core agent. The read-only test key cannot link: the tests
here run against a fake server of our own.
"""

from __future__ import annotations

import json
import threading
import uuid
from collections.abc import Callable

import httpx

from ..models import Song
from .control import Playback

PING = 15.0


class DeviceLink:
    def __init__(self, client, device_id: str, name: str, kind: str = "cli", version: str = "0.1.0",
                 playback: Playback | None = None):
        self.client = client
        self.device_id = device_id
        self.name = name
        self.kind = kind
        self.version = version
        self.playback = playback or Playback()
        self.base = _base_url(client)
        self.list_id = str(uuid.uuid4())
        self._stop = threading.Event()

    # MARK: - what goes up

    def frames(self, *names: str) -> list[dict]:
        """The frames for the names asked (`state` also carries `now`, which is state + where)."""
        out: list[dict] = []
        for name in names:
            if name == "hello":
                data = {"id": self.device_id, "name": self.name, "server": self.base}
            elif name == "state":
                data = self.playback.state()
            elif name == "now":
                data = {"id": self.device_id, "name": self.name, "listID": self.list_id,
                        "count": len(self.playback.queue.songs), "state": self.playback.state(),
                        "savedAt": None}
            elif name == "queue":
                data = {"offset": 0, "count": len(self.playback.queue.songs),
                        "songs": [_plain(s) for s in self.playback.queue.songs],
                        "source": "terminal", "isShuffled": self.playback.queue.is_shuffled}
            else:
                continue
            out.append({"name": name, "data": json.dumps(data)})
        return out

    def publish(self, *names: str) -> None:
        """Post frames up; a failed post is the link's news, not a crash."""
        frames = self.frames(*names)
        if not frames:
            return
        try:
            httpx.post(f"{self.base}/v2/link/frames",
                       json={"device": self.device_id, "frames": frames},
                       headers=self.client.auth_headers(), timeout=PING)
        except httpx.HTTPError:
            pass

    # MARK: - what comes down

    def run(self) -> None:
        """Open the link and serve it until it drops or `stop()` is called."""
        params = {"device": self.device_id, "name": self.name, "kind": self.kind, "version": self.version}
        with httpx.Client(timeout=None) as http:
            self.publish("hello")
            with http.stream("GET", f"{self.base}/v2/link", params=params,
                             headers=self.client.auth_headers()) as response:
                event = ""
                for line in response.iter_lines():
                    if self._stop.is_set():
                        return
                    if line.startswith("event:"):
                        event = line.split(":", 1)[1].strip()
                    elif line.startswith("data:") and event:
                        self._down(event, line.split(":", 1)[1].strip())
                        event = ""

    def stop(self) -> None:
        self._stop.set()

    def _down(self, event: str, data: str) -> None:
        if event != "rpc":
            return                                  # linked / devices / session / ping: nothing to do
        try:
            rpc = json.loads(data)
        except ValueError:
            return
        op = rpc.get("op")
        rid = rpc.get("rid", "")
        if op == "command":
            status, body = self._command(rpc.get("command") or {})
        elif op == "http":
            status, body = self._http(rpc.get("method", "GET"), rpc.get("path", ""), rpc.get("body"))
        else:
            status, body = 400, {"error": f"unknown op {op!r}"}
        try:
            httpx.post(f"{self.base}/v2/link/reply",
                       json={"rid": rid, "status": status, "body": body},
                       headers=self.client.auth_headers(), timeout=PING)
        except httpx.HTTPError:
            pass

    # MARK: - the device's own v1 (relayed by the server as op "http")

    def _http(self, method: str, path: str, body) -> tuple[int, object]:
        path = path.split("?", 1)[0]
        if path == "/v1/now" and method == "GET":
            return 200, json.loads(self.frames("now")[0]["data"])
        if path == "/v1/queue" and method == "GET":
            return 200, json.loads(self.frames("queue")[0]["data"])
        if path == "/v1/command" and method == "POST":
            return self._command(body or {})
        if path == "/v1/info" and method == "GET":
            return 200, {"id": self.device_id, "name": self.name, "kind": self.kind, "version": self.version}
        return 404, {"error": f"no {method} {path} here"}

    # MARK: - one press, however it arrived

    def _command(self, command: dict) -> tuple[int, object]:
        action = command.get("action")
        p = self.playback
        if action == "play":
            p.resume()
        elif action == "pause":
            p.pause()
        elif action == "toggle":
            p.toggle()
        elif action == "next":
            p.next()
        elif action == "previous":
            p.previous()
        elif action == "seek":
            p.seek(float(command.get("seconds") or 0), absolute=True)
        elif action == "skip":
            p.seek(float(command.get("seconds") or 0), absolute=False)
        elif action == "volume":
            p.volume(float(command.get("value") or 0) * 100)
        elif action == "jump":
            p.queue.jump(int(command.get("index") or 0))
        elif action == "playSongs":
            songs = [Song.from_json(s) for s in (command.get("songs") or [])]
            p.play(songs, position=int(command.get("index") or 0))
        else:
            return 400, {"error": f"unknown action {action!r}"}
        self.publish("state", "now")       # the press is news
        return 200, {"ok": True}


def _plain(song) -> dict:
    return {"id": song.id, "title": song.title, "artist": song.artist, "album": song.album,
            "duration": song.duration}


def _base_url(client) -> str:
    """The server's base, from the stream URL the contract promises (`.../v2/songs/<id>/stream`)."""
    url = client.stream_url("probe")
    return url.split("/v2/", 1)[0]