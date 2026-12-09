import json
import sqlite3
import tempfile
import threading
import unittest
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path
from types import SimpleNamespace

from sonic import opinions
from sonic.http import make_handler
from sonic.taste import TasteStore


def song(ident, title="Low Tide", artist="Glass Harbor"):
    return {"about": "song", "id": ident, "title": title, "artist": artist}


class Opinions(unittest.TestCase):
    """Scores, picks and notes go through a log of their own, shared like the plays."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = TasteStore(Path(folder.name) / "opinions.db", opinions.KINDS, opinions.EVENT_BYTES)

    def test_scored_follows_the_latest_score_and_a_take_back(self):
        self.assertFalse(self.store.scored("s1"))
        self.store.add("phone", [{"id": "e1", "kind": "score", "at": 1.0, "item": song("s1"), "score": 8.0}])
        self.assertTrue(self.store.scored("s1"))
        self.assertFalse(self.store.scored("s2"))
        self.store.add("phone", [{"id": "e2", "kind": "score", "at": 2.0, "item": song("s1"), "score": None}])
        self.assertFalse(self.store.scored("s1"), "taken back")

    def test_each_kind_is_kept_and_the_plays_kinds_are_not(self):
        events = [
            {"id": "e1", "kind": "score", "at": 1.0, "item": song("s1"), "score": 8.7},
            {"id": "e2", "kind": "pick", "at": 2.0, "a": song("s1"), "b": song("s2", "Paper Moons"), "result": "a"},
            {"id": "e3", "kind": "unpick", "at": 3.0, "pick": "e2"},
            {"id": "e4", "kind": "note", "at": 4.0, "item": song("s1"), "text": "The bridge."},
        ]
        self.assertEqual(self.store.add("phone", events)["added"], 4)
        self.assertEqual([e["kind"] for e in self.store.since(0, "desktop")["events"]],
                         ["score", "pick", "unpick", "note"])
        with self.assertRaises(ValueError):
            self.store.add("phone", [{"id": "p1", "kind": "play", "at": 1.0}])

    def test_a_long_note_fits_and_a_huge_one_does_not(self):
        note = {"id": "n1", "kind": "note", "at": 1.0, "item": song("s1"), "text": "x" * 20_000}
        self.assertEqual(self.store.add("phone", [note])["added"], 1)
        with self.assertRaises(ValueError):
            self.store.add("phone", [{**note, "id": "n2", "text": "x" * 40_000}])

    def test_over_http(self):
        service = SimpleNamespace(config=SimpleNamespace(token="", data_dir=Path(tempfile.mkdtemp())),
                                  opinions=self.store, taste=None)
        server = ThreadingHTTPServer(("127.0.0.1", 0), make_handler(service))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_address[1]}"
        body = json.dumps({"device": "phone", "events": [
            {"id": "e1", "kind": "score", "at": 1.0, "item": song("s1"), "score": 9.1}]}).encode()
        request = urllib.request.Request(base + "/v1/opinions", data=body, method="POST",
                                         headers={"Content-Type": "application/json"})
        with urllib.request.urlopen(request, timeout=5) as response:
            self.assertEqual(json.loads(response.read())["added"], 1)
        with urllib.request.urlopen(base + "/v1/opinions?since=0&device=desktop", timeout=5) as response:
            self.assertEqual([e["score"] for e in json.loads(response.read())["events"]], [9.1])


class Rated(unittest.TestCase):
    """What already has stars, for the app to start from."""

    def test_songs_albums_and_artists_with_stars_for_that_user(self):
        db = sqlite3.connect(":memory:")
        db.executescript("""
            create table user (id text, user_name text);
            create table annotation (user_id text, item_id text, item_type text, rating int);
            create table media_file (id text, title text, artist text, album text, album_id text,
                artist_id text, duration real);
            create table album (id text, name text, album_artist text, album_artist_id text);
            create table artist (id text, name text);
            insert into user values ('u1', 'me'), ('u2', 'someone');
            insert into media_file values ('s1', 'Low Tide', 'Glass Harbor', 'Salt Year', 'al1', 'ar1', 241.6);
            insert into album values ('al1', 'Salt Year', 'Glass Harbor', 'ar1');
            insert into artist values ('ar1', 'Glass Harbor');
            insert into annotation values ('u1', 's1', 'media_file', 4), ('u1', 'al1', 'album', 5),
                ('u1', 'ar1', 'artist', 3), ('u2', 's1', 'media_file', 1), ('u1', 'gone', 'media_file', 2),
                ('u1', 'unrated', 'media_file', 0);
        """)
        items = {(i["about"], i["id"]): i for i in opinions.rated(db, "me")}
        self.assertEqual(set(items), {("song", "s1"), ("album", "al1"), ("artist", "ar1")})
        self.assertEqual(items[("song", "s1")]["stars"], 4)
        self.assertEqual(items[("song", "s1")]["duration"], 241)
        self.assertEqual(items[("song", "s1")]["coverArt"], "al-al1")
        self.assertEqual(items[("album", "al1")]["artist"], "Glass Harbor")
