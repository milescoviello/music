"""The music API end to end: a real server on a loopback port, a stand-in sonic service and
a stand-in Navidrome (its database as a file, its Subsonic API as a function)."""

import hashlib
import hmac
import json
import socket
import sqlite3
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from types import SimpleNamespace

try:
    import httpx
    import uvicorn
    from sonic.app import Music, build
    from sonic import history as hist
except ImportError:  # the API's packages are only in the image and the dev venv
    httpx = None


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def navidrome_db(path: Path) -> None:
    c = sqlite3.connect(path)
    c.executescript("""
        create table annotation (user_id text, item_id text, item_type text, play_count int default 0, play_date text,
            rating int default 0, starred bool default 0, starred_at text, rated_at text);
        create table playlist (id text primary key, name text, song_count int, updated_at text);
        create table scrobbles (id integer primary key, media_file_id text, user_id text, submission_time int);
        create table media_file (id text primary key, title text, artist text, album text, album_id text,
            artist_id text, duration real);
        create table album (id text primary key, name text, album_artist text, max_year int, song_count int, created_at text);
        create table artist (id text primary key, name text);
        create table library (id integer primary key, last_scan_at text);
        insert into media_file values ('s1', 'Song One', 'Band', 'Record', 'a1', 'r1', 200);
        insert into media_file values ('s2', 'Song Two', 'Band', 'Record', 'a1', 'r1', 100);
        insert into album values ('a1', 'Record', 'Band', 2020, 2, '2026-01-01');
        insert into library values (1, '2026-01-01');
    """)
    c.commit()
    c.close()


class FakeSubsonic:
    """Navidrome's Subsonic API, as much as the tests ask of it."""

    def __init__(self):
        self.calls = []
        self.song = {"id": "s1", "title": "Song One", "artist": "Band", "album": "Record", "albumId": "a1", "duration": 200}

    def __call__(self, method, params, auth):
        self.calls.append((method, params))
        if method == "getUser":
            return {"user": {"username": "test-user", "adminRole": True}}
        if method == "search3":
            return {"searchResult3": {"song": [self.song], "album": [{"id": "a1", "name": "Record"}]}}
        if method == "getAlbum":
            return {"album": {"id": "a1", "name": "Record", "song": [self.song, {**self.song, "id": "s2", "title": "Song Two"}]}}
        if method == "getSong":
            return {"song": self.song}
        if method in ("star", "unstar", "setRating", "deletePlaylist"):
            return {}
        return {"echo": method}


class Api(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if httpx is None:
            raise unittest.SkipTest("fastapi/uvicorn/mcp not installed")
        cls.folder = tempfile.TemporaryDirectory()
        data = Path(cls.folder.name)
        navidrome_db(data / "navidrome.db")
        config = SimpleNamespace(data_dir=data, navidrome_db=data / "navidrome.db", navidrome_url="http://127.0.0.1:9",
                                 token="", host="127.0.0.1", port=free_port())
        service = SimpleNamespace(
            config=config, status=lambda: {"tracks": 2},
            levels=lambda track_id, points: {"id": track_id, "hop": 0.1, "levels": [-10.0]},
            index=SimpleNamespace(radio=lambda seeds, exclude, limit: [SimpleNamespace(id="s1")]),
            grab=SimpleNamespace(forward=lambda method, rest, body=None: (200, {"items": []})),
            catalog=SimpleNamespace(search=lambda q, limit: {"songs": [], "albums": []}),
            opinions=SimpleNamespace(scored=lambda item_id: item_id == "rated"),
        )
        cls.music = Music(service, config, legacy_port=free_port(), watch=False)
        cls.subsonic = FakeSubsonic()
        cls.music.navidrome._call = cls.subsonic
        cls.app = build(cls.music)
        server = uvicorn.Server(uvicorn.Config(cls.app, host="127.0.0.1", port=config.port, log_level="error"))
        cls.thread = threading.Thread(target=server.run, daemon=True)
        cls.thread.start()
        cls.base = f"http://127.0.0.1:{config.port}"
        for _ in range(100):
            try:
                httpx.get(cls.base + "/healthz", timeout=1)
                break
            except httpx.HTTPError:
                time.sleep(0.05)
        cls.server = server
        _, cls.admin = cls.music.keys.create("test admin", ["admin"])
        _, cls.reader = cls.music.keys.create("test reader", ["read"])

    @classmethod
    def tearDownClass(cls):
        cls.server.should_exit = True
        cls.thread.join(timeout=5)
        cls.folder.cleanup()

    def get(self, path, key=None, **kw):
        return httpx.get(self.base + path, headers={"Authorization": f"Bearer {key}"} if key else {}, timeout=10, **kw)

    def post(self, path, body=None, key=None, **kw):
        return httpx.post(self.base + path, json=body, headers={"Authorization": f"Bearer {key}"} if key else {},
                          timeout=10, **kw)

    # Keys

    def test_no_key_is_401_and_the_wrong_scope_403(self):
        self.assertEqual(self.get("/v2/status").status_code, 401)
        self.assertEqual(self.get("/v2/status", "smk_nonsense").status_code, 401)
        self.assertEqual(self.get("/v2/status", self.reader).status_code, 200)
        answer = self.post("/v2/likes", {"id": "s1"}, self.reader)
        self.assertEqual(answer.status_code, 403)
        self.assertIn("library", answer.json()["error"])
        self.assertEqual(self.post("/v2/likes", {"id": "s1"}, self.admin).status_code, 200)

    def test_a_revoked_key_stops_working(self):
        made = self.post("/v2/keys", {"name": "throwaway", "scopes": ["read"]}, self.admin).json()
        self.assertEqual(self.get("/v2/me", made["key"]).status_code, 200)
        self.assertEqual(httpx.delete(self.base + f"/v2/keys/{made['id']}",
                                      headers={"Authorization": f"Bearer {self.admin}"}).status_code, 200)
        self.assertEqual(self.get("/v2/me", made["key"]).status_code, 401)

    def test_an_app_links_with_its_sign_in(self):
        answer = self.post("/v2/auth/app", {"device": "dev-a", "name": "Phone", "u": "test-user", "p": "pw"}).json()
        self.assertTrue(answer["key"].startswith("smk_"))
        self.assertIn("admin", answer["scopes"])
        again = self.post("/v2/auth/app", {"device": "dev-a", "name": "Phone", "u": "test-user", "p": "pw"}).json()
        self.assertEqual(self.get("/v2/me", answer["key"]).status_code, 401, "the old key is retired")
        self.assertEqual(self.get("/v2/me", again["key"]).status_code, 200)

    # /v1 untouched

    def test_v1_is_passed_through_without_a_key(self):
        answer = self.get("/v1/tracks/x/levels")
        self.assertEqual(answer.status_code, 200)
        self.assertEqual(answer.json(), {"id": "x", "hop": 0.1, "levels": [-10.0]})
        self.assertEqual(self.get("/v1/nowhere").status_code, 404)

    # Library

    def test_subsonic_pass_through_follows_scopes(self):
        self.assertEqual(self.get("/v2/subsonic/getArtists", self.reader).json(), {"echo": "getArtists"})
        self.assertEqual(self.get("/v2/subsonic/deletePlaylist?id=p", self.reader).status_code, 403)
        self.assertEqual(self.get("/v2/subsonic/deletePlaylist?id=p", self.admin).status_code, 200)

    def test_a_score_given_in_the_app_is_never_changed_through_the_api(self):
        # Signed in to the music server, as an app linking does, so a call reaches it.
        self.post("/v2/auth/app", {"device": "dev-ratings", "name": "Phone", "u": "test-user", "p": "pw"})
        put = lambda body: httpx.put(self.base + "/v2/ratings", json=body,
                                     headers={"Authorization": f"Bearer {self.admin}"}, timeout=10)
        self.assertEqual(put({"id": "rated", "rating": 1}).status_code, 409)
        self.assertEqual(self.get("/v2/subsonic/setRating?id=rated&rating=1", self.admin).status_code, 409)
        self.assertNotIn(("setRating", {"id": ["rated"], "rating": ["1"]}), self.subsonic.calls)
        self.assertEqual(put({"id": "s1", "rating": 4}).status_code, 200)
        answer = self.post("/v2/sonic/opinions", {"device": "x", "events": []}, self.admin)
        self.assertEqual(answer.status_code, 403)
        self.assertIn("only in the apps", answer.json()["error"])

    # Devices

    def test_a_linked_device_is_relayed_and_takes_commands(self):
        _, device_key = self.music.keys.create("dev", ["read", "play"], kind="device", device="dev-b")
        headers = {"Authorization": f"Bearer {device_key}"}
        got = []

        def device():
            with httpx.stream("GET", self.base + "/v2/link?device=dev-b&name=Desk&kind=linux", headers=headers,
                              timeout=20) as link:
                for line in link.iter_lines():
                    if line.startswith("data:") and '"rid"' in line:
                        rpc = json.loads(line[5:])
                        got.append(rpc)
                        httpx.post(self.base + "/v2/link/reply", json={"rid": rpc["rid"], "status": 204}, headers=headers)
                        return
        thread = threading.Thread(target=device, daemon=True)
        thread.start()
        for _ in range(100):
            if self.music.hub.devices.get("dev-b") and self.music.hub.devices["dev-b"].linked:
                break
            time.sleep(0.05)
        state = {"song": {"id": "s1", "title": "Song One", "artist": "Band"}, "isPlaying": True, "elapsed": 3,
                 "duration": 200, "speed": 1, "volume": 1, "position": 0}
        frames = [{"name": "hello", "data": json.dumps({"id": "dev-b", "name": "Desk"})},
                  {"name": "state", "data": json.dumps(state)}]
        self.assertEqual(httpx.post(self.base + "/v2/link/frames?device=dev-b", json=frames, headers=headers).status_code, 204)
        now = self.get("/v2/now", self.reader).json()
        self.assertTrue(now["playing"])
        self.assertEqual(now["device"]["song"]["title"], "Song One")
        types = [e["type"] for e in self.music.bus.since(0)]
        self.assertIn("playback.started", types)

        # The relayed event stream replays what the device said.
        with httpx.stream("GET", self.base + "/v2/devices/dev-b/v1/events", headers={"Authorization": f"Bearer {self.admin}"},
                          timeout=5) as relayed:
            lines = []
            for line in relayed.iter_lines():
                lines.append(line)
                if line.startswith("data:") and "isPlaying" in line:
                    break
        self.assertIn("event: hello", lines)

        # A frame posted now is relayed at once, not at the next ping.
        heard = []
        def follow():
            with httpx.stream("GET", self.base + "/v2/devices/dev-b/v1/events",
                              headers={"Authorization": f"Bearer {self.admin}"}, timeout=10) as relayed:
                for line in relayed.iter_lines():
                    if '"elapsed": 77' in line or '"elapsed":77' in line:
                        heard.append(time.monotonic())
                        return
        follower = threading.Thread(target=follow, daemon=True)
        follower.start()
        time.sleep(0.5)
        sent = time.monotonic()
        httpx.post(self.base + "/v2/link/frames?device=dev-b", headers=headers,
                   json=[{"name": "state", "data": json.dumps({**state, "elapsed": 77})}])
        follower.join(timeout=5)
        self.assertTrue(heard, "the new frame never came through")
        self.assertLess(heard[0] - sent, 1.0)

        answer = self.post("/v2/control", {"action": "pause"}, self.admin)
        self.assertEqual(answer.status_code, 200, answer.text)
        self.assertEqual(answer.json()["deviceName"], "Desk")
        thread.join(timeout=5)
        self.assertEqual(got[0]["op"], "command")
        self.assertEqual(got[0]["command"], {"action": "pause"})

    # Events and webhooks

    def test_a_webhook_gets_a_signed_event(self):
        received = []

        class Hook(BaseHTTPRequestHandler):
            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"]))
                received.append((dict(self.headers), body))
                self.send_response(204)
                self.end_headers()

            def log_message(self, *a):
                pass
        receiver = ThreadingHTTPServer(("127.0.0.1", 0), Hook)
        threading.Thread(target=receiver.serve_forever, daemon=True).start()
        self.addCleanup(receiver.shutdown)
        hook = self.post("/v2/webhooks", {"url": f"http://127.0.0.1:{receiver.server_address[1]}/x",
                                          "types": ["milestone"], "style": "hermes"}, self.admin).json()
        self.music.bus.emit("playback.paused", {"n": 1})
        self.music.bus.emit("milestone.reached", {"kind": "hours", "hours": 1000})
        for _ in range(100):
            if received:
                break
            time.sleep(0.05)
        self.assertEqual(len(received), 1, "only the types asked for")
        headers, body = received[0]
        signature = hmac.new(hook["secret"].encode(), body, hashlib.sha256).hexdigest()
        self.assertEqual(headers["X-Music-Signature"], f"sha256={signature}")
        self.assertEqual(headers["X-Hub-Signature-256"], f"sha256={signature}")
        self.assertEqual(json.loads(body)["event_type"], "milestone.reached")

    def test_the_event_stream_resumes_from_an_id(self):
        first = self.music.bus.emit("library.starred", {"id": "s1"})
        self.music.bus.emit("library.unstarred", {"id": "s1"})
        with httpx.stream("GET", self.base + f"/v2/events/stream?since={first['id']}&types=library",
                          headers={"Authorization": f"Bearer {self.reader}"}, timeout=5) as stream:
            for line in stream.iter_lines():
                if line.startswith("event:"):
                    self.assertEqual(line, "event: library.unstarred")
                    break

    # MCP

    def mcp(self, method, params=None, key=None):
        answer = httpx.post(self.base + "/mcp", json={"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}},
                            headers={"Authorization": f"Bearer {key or self.admin}", "Accept": "application/json, text/event-stream",
                                     "MCP-Protocol-Version": "2025-06-18"}, timeout=10)
        return answer

    def test_mcp_needs_a_key_and_lists_its_tools(self):
        self.assertEqual(httpx.post(self.base + "/mcp", json={}).status_code, 401)
        init = self.mcp("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                       "clientInfo": {"name": "test", "version": "1"}})
        self.assertEqual(init.status_code, 200, init.text)
        tools = self.mcp("tools/list").json()["result"]["tools"]
        names = {tool["name"] for tool in tools}
        self.assertTrue({"play", "now_playing", "stats", "delete_playlist", "api", "subsonic"} <= names)

    def test_mcp_asks_before_deleting(self):
        self.mcp("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})
        refused = self.mcp("tools/call", {"name": "delete_playlist", "arguments": {"id": "p1"}}).json()
        self.assertIn("Ask the user", json.dumps(refused))
        self.assertNotIn(("deletePlaylist", {"id": "p1"}), self.subsonic.calls)
        done = self.mcp("tools/call", {"name": "delete_playlist", "arguments": {"id": "p1", "confirm": True}}).json()
        self.assertNotIn("isError\": true", json.dumps(done))
        self.assertIn(("deletePlaylist", {"id": "p1"}), self.subsonic.calls)

    def test_a_reader_key_cannot_play_through_mcp(self):
        self.mcp("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}},
                 key=self.reader)
        answer = self.mcp("tools/call", {"name": "control", "arguments": {"action": "pause"}}, key=self.reader).json()
        self.assertIn("403", json.dumps(answer))


class Moves(unittest.TestCase):
    """Playback events read from the devices' state frames."""

    def setUp(self):
        if httpx is None:
            raise unittest.SkipTest("fastapi/uvicorn/mcp not installed")
        from sonic.devices import Device, Hub
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.events = []
        self.hub = Hub(Path(self.folder.name), lambda kind, data: self.events.append((kind, data)))
        for name in ("phone", "desk"):
            self.hub.devices[name] = Device(id=name, name=name, linked=True)

    def state(self, device, playing, elapsed=10.0, song="s1"):
        self.hub.frames(device, [{"name": "state", "data": json.dumps(
            {"song": {"id": song, "title": "T"}, "isPlaying": playing, "elapsed": elapsed, "speed": 1, "duration": 300})}])

    def test_a_move_is_told_once_the_old_device_pauses(self):
        self.state("desk", True, 180)
        self.state("phone", True, 181)          # the phone starts while the desk still plays
        self.state("desk", False, 182)          # then the desk is told to pause
        moved = [data for kind, data in self.events if kind == "playback.moved"]
        self.assertEqual(len(moved), 1)
        self.assertEqual((moved[0]["fromName"], moved[0]["deviceName"]), ("desk", "phone"))

    def test_buffering_is_not_a_seek(self):
        self.state("desk", True, 0)
        self.hub.devices["desk"].played_since -= 60
        self.hub.frames("desk", [{"name": "state", "data": json.dumps(
            {"song": {"id": "s1"}, "isPlaying": True, "isBuffering": True, "elapsed": 0, "speed": 1})}])
        self.hub.devices["desk"].state_at -= 20
        self.state("desk", True, 0.5)
        self.assertNotIn("playback.seeked", [kind for kind, _ in self.events])
        self.hub.devices["desk"].state_at -= 1
        self.state("desk", True, 120)            # a real jump
        self.assertIn("playback.seeked", [kind for kind, _ in self.events])

    def test_the_last_now_moves_on_with_the_clock(self):
        frame = {"id": "desk", "state": {"isPlaying": True, "elapsed": 100.0, "speed": 1}}
        self.hub.frames("desk", [{"name": "now", "data": json.dumps(frame)}])
        self.hub.devices["desk"].frame_at["now"] -= 30
        self.assertAlmostEqual(self.hub.now("desk", extrapolated=True)["state"]["elapsed"], 130, delta=1)
        self.assertEqual(self.hub.now("desk")["state"]["elapsed"], 100.0)


class Merge(unittest.TestCase):
    def setUp(self):
        if httpx is None:
            raise unittest.SkipTest("fastapi/uvicorn/mcp not installed")

    def play(self, at, song="s1", source="dev"):
        return hist.Play(at, song, "T", "A", "Al", "a", "r", 200, source)

    def test_the_same_start_twice_is_one_play(self):
        merged = hist.merge([self.play(1000), self.play(1050), self.play(2000)], [self.play(1010, source="server")])
        self.assertEqual([p.at for p in merged], [1010, 2000])
        self.assertEqual(merged[0].source, "server", "Navidrome's copy first")

    def test_a_replayed_burst_is_dropped(self):
        burst = [self.play(60_000 + i, song=f"x{i}") for i in range(25)]
        self.assertEqual(hist.merge(burst + [self.play(10)], []), [self.play(10)])

    def test_milestones(self):
        before = [self.play(i * 300) for i in range(99)]
        after = before + [self.play(99 * 300)]
        found = hist.milestones(before, after)
        self.assertIn({"kind": "artist", "name": "A", "plays": 100}, found)
        self.assertIn({"kind": "song", "title": "T", "artist": "A", "plays": 100}, found)


if __name__ == "__main__":
    unittest.main()
