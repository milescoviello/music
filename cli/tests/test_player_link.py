"""The device link against a fake server of our own: the read-only test key cannot link,
so this is where the protocol gets tested. SSE down (rpc commands), frames and replies up."""

from __future__ import annotations

import json
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

from music_cli.models import Song
from music_cli.player.control import Playback
from music_cli.player.link import DeviceLink
from test_player_control import FakeMpv


class FakeClient:
    """Stands in for SonicClient: only stream_url and auth_headers, the contract the link uses."""

    def __init__(self, base: str):
        self.base = base

    def stream_url(self, song_id: str) -> str:
        return f"{self.base}/v2/songs/{song_id}/stream"

    def auth_headers(self) -> dict[str, str]:
        return {"Authorization": "Bearer fake"}


class FakeServer:
    """GET /v2/link (SSE down), POST /v2/link/frames and /v2/link/reply (up). Records everything."""

    def __init__(self):
        self.frames: list[dict] = []
        self.replies: list[dict] = []
        self.rpc_to_send: list[dict] = []
        self.linked = threading.Event()
        self.connected = threading.Event()
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_GET(self):
                url = urlparse(self.path)
                if url.path != "/v2/link":
                    self.send_error(404)
                    return
                qs = parse_qs(url.query)
                assert qs.get("device") == ["d-test"], qs
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.end_headers()
                outer.connected.set()
                self.wfile.write(b"event: linked\ndata: {\"devices\":[]}\n\n")
                for rpc in outer.rpc_to_send:
                    self.wfile.write(f"event: rpc\ndata: {json.dumps(rpc)}\n\n".encode())
                    self.wfile.flush()
                while True:                       # stay open; the test ends via daemon threads
                    time.sleep(0.1)

            def do_POST(self):
                url = urlparse(self.path)
                length = int(self.headers.get("Content-Length") or 0)
                body = json.loads(self.rfile.read(length) or b"{}")
                if url.path == "/v2/link/frames":
                    outer.frames.extend(body.get("frames", []))
                elif url.path == "/v2/link/reply":
                    outer.replies.append(body)
                self.send_response(204)
                self.end_headers()

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def base(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def wait_frames(self, name: str, timeout=5.0) -> dict | None:
        end = time.time() + timeout
        while time.time() < end:
            for frame in self.frames:
                if frame["name"] == name:
                    return json.loads(frame["data"])
            time.sleep(0.05)
        return None

    def wait_reply(self, timeout=5.0) -> dict | None:
        end = time.time() + timeout
        while time.time() < end:
            if self.replies:
                return self.replies.pop(0)
            time.sleep(0.05)
        return None

    def close(self):
        self.server.shutdown()


def start_link(server: FakeServer, playback: Playback | None = None, rpcs=()) -> tuple[DeviceLink, threading.Thread]:
    client = FakeClient(server.base())
    link = DeviceLink(client, "d-test", "test terminal", playback=playback)
    link.rpc_queue = list(rpcs)
    server.rpc_to_send.extend(rpcs)
    thread = threading.Thread(target=link.run, daemon=True)
    thread.start()
    return link, thread


def test_hello_goes_up_when_the_link_opens():
    server = FakeServer()
    link, thread = start_link(server)
    hello = server.wait_frames("hello")
    assert hello == {"id": "d-test", "name": "test terminal", "server": server.base()}
    link.stop()
    server.close()


def test_rpc_command_is_answered_and_published():
    server = FakeServer()
    playback = Playback(FakeMpv())
    playback.play([Song(id="s1", title="One", duration=10)])
    rpcs = [{"rid": "r1", "op": "command", "command": {"action": "toggle"}}]
    link, thread = start_link(server, playback=playback, rpcs=rpcs)
    reply = server.wait_reply()
    assert reply == {"rid": "r1", "status": 200, "body": {"ok": True}}
    state = server.wait_frames("state")
    assert state and state["song"]["id"] == "s1" and not state["isPlaying"]
    link.stop()
    server.close()


def test_rpc_http_now_and_queue():
    server = FakeServer()
    playback = Playback()
    playback.play([Song(id="s1", title="One", duration=10)])
    rpcs = [
        {"rid": "r1", "op": "http", "method": "GET", "path": "/v1/now"},
        {"rid": "r2", "op": "http", "method": "GET", "path": "/v1/queue"},
        {"rid": "r3", "op": "http", "method": "GET", "path": "/v1/nothing"},
    ]
    link, thread = start_link(server, playback=playback, rpcs=rpcs)
    now = server.wait_reply()
    queue = server.wait_reply()
    missing = server.wait_reply()
    assert now["status"] == 200 and now["body"]["id"] == "d-test"
    assert now["body"]["state"]["song"]["id"] == "s1"
    assert queue["status"] == 200
    songs = queue["body"]["songs"]
    assert songs[0]["id"] == "s1"
    assert missing["status"] == 404
    link.stop()
    server.close()


def test_unknown_action_is_a_400():
    server = FakeServer()
    rpcs = [{"rid": "r1", "op": "command", "command": {"action": "levitate"}}]
    link, thread = start_link(server, rpcs=rpcs)
    reply = server.wait_reply()
    assert reply["status"] == 400
    link.stop()
    server.close()