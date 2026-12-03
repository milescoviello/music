import json
import sqlite3
import tempfile
import time
import unittest
import urllib.error
from pathlib import Path

from sonic import twin
from sonic.standing import Standing


def listeners(*names):
    return {"payload": {"total_user_count": 100, "total_listen_count": 10_000,
                        "listeners": [{"user_name": name, "listen_count": 500} for name in names]}}


def artists(*pairs, count=None):
    return {"payload": {"artists": [{"artist_name": name, "listen_count": plays} for name, plays in pairs],
                        "total_artist_count": count if count is not None else 40}}


class Pieces(unittest.TestCase):
    def test_the_year_listenbrainz_keeps(self):
        now = time.mktime((2026, 12, 2, 12, 0, 0, 0, 0, -1))
        self.assertEqual(twin.span_for(2026, now), "this_year")
        self.assertEqual(twin.span_for(2025, now), "year")
        self.assertIsNone(twin.span_for(2023, now))

    def test_the_closest_taste_is_the_one_in_the_same_proportions(self):
        me = twin.shares([("Northwind Choir", 50), ("Mira Vale", 30), ("Volt Hour", 20)])
        close = twin.shares([("Northwind Choir", 500), ("Mira Vale", 280), ("Volt Hour", 220)])
        far = twin.shares([("Northwind Choir", 10), ("Somebody Else", 990)])
        self.assertGreater(twin.cosine(me, close), 0.95)
        self.assertLess(twin.cosine(me, far), 0.2)

    def test_a_looping_player_or_a_script_is_not_a_listener(self):
        many = [(f"Artist {n}", 100) for n in range(30)]
        self.assertTrue(twin.plausible(many, 30))
        self.assertFalse(twin.plausible([("One", 9000)] + many, 31))            # one artist over half
        self.assertFalse(twin.plausible([(f"Artist {n}", 3000) for n in range(30)], 30))  # 90,000 a year
        self.assertFalse(twin.plausible(many[:5], 5))

    def test_one_artist_listed_twice_is_one_row(self):
        self.assertEqual(twin.merged([("Mira Vale", 5), ("Volt Hour", 7), ("mira vale", 4)]), [("Mira Vale", 9), ("Volt Hour", 7)])

    def test_aliases_tell_two_fans_of_one_artist_apart(self):
        self.assertEqual(twin.aliases(["Mira Vale", "Volt Hour", "Mira Vale"]),
                         ["The Mira Vale fan", "The Volt Hour fan", "The other Mira Vale fan"])

    def test_the_busiest_day(self):
        activity = {"Monday": [{"hour": 1, "listen_count": 5}], "Friday": [{"hour": 2, "listen_count": 9}, {"hour": 3, "listen_count": 1}]}
        self.assertEqual(twin.favourite_weekday(activity), "Friday")
        self.assertIsNone(twin.favourite_weekday({}))


class Matching(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        db = self.folder / "navidrome.db"
        connection = sqlite3.connect(db)
        connection.executescript("""
            create table artist (name text, mbz_artist_id text);
            create table media_file (id text, title text, artist text, album_id text, mbz_recording_id text, missing int);
            create table annotation (user_id text, item_id text, item_type text, play_count int);
            insert into artist values ('Northwind Choir', 'mb-north'), ('Mira Vale', 'mb-mira'), ('Volt Hour', 'mb-volt');
            insert into media_file values ('song-played', 'Driftwood', 'Northwind Choir', 'al-1', '', 0);
            insert into media_file values ('song-new', 'Low Tide', 'Volt Hour', 'al-2', '', 0);
            insert into annotation values ('u', 'song-played', 'media_file', 4);
        """)
        connection.commit()
        connection.close()
        self.calls = []
        many = [(f"Filler {n}", 10) for n in range(25)]
        responses = {
            "/stats/artist/mb-north/listeners": listeners("twin_listener", "loop_player"),
            "/stats/artist/mb-mira/listeners": listeners("twin_listener", "other_listener"),
            "/stats/artist/mb-volt/listeners": listeners("other_listener"),
            "/stats/user/twin_listener/artists": artists(("Northwind Choir", 520), ("Mira Vale", 300), ("Volt Hour", 180), *many),
            "/stats/user/other_listener/artists": artists(("Somebody Else", 300), ("Mira Vale", 100), *many),
            "/stats/user/loop_player/artists": artists(("Northwind Choir", 90_000), *many),
            "/stats/user/twin_listener/recordings": {"payload": {"recordings": [
                {"artist_name": "Northwind Choir", "track_name": "Driftwood"},
                {"artist_name": "Volt Hour", "track_name": "Low Tide"},
                {"artist_name": "Mira Vale", "track_name": "Paper Lanterns"}]}},
            "/stats/user/twin_listener/daily-activity": {"payload": {"daily_activity": {"Sunday": [{"hour": 0, "listen_count": 3}]}}},
            "/user/twin_listener/listen-count": {"payload": {"count": 12345}},
        }

        def fetch(url):
            self.calls.append(url)
            path = url.split("/1", 1)[1].split("?")[0]
            if path in responses:
                return responses[path]
            raise urllib.error.HTTPError(url, 404, "no", None, None)

        self.standing = Standing(self.folder, str(db), fetch=fetch)
        self.pending = []
        self.twins = twin.Twins(self.folder, str(db), self.standing, fetch=fetch, pause=0, later=self.pending.append)
        self.mine = [{"name": "Northwind Choir", "plays": 50}, {"name": "Mira Vale", "plays": 30}, {"name": "Volt Hour", "plays": 20}]

    def test_the_twin_the_party_and_a_song_never_played(self):
        year = time.localtime().tm_year
        answer = self.twins.answer(year, self.mine)
        self.assertEqual(answer["range"], "this_year")
        found = answer["twin"]
        self.assertEqual(found["alias"], "The Northwind Choir fan")
        self.assertGreater(found["similarity"], 0.9)
        self.assertNotIn("twin_listener", str(answer))                  # names are never handed on
        # Driftwood is played, so the gift is the next, from the library.
        self.assertEqual(found["gift"], {"title": "Low Tide", "artist": "Volt Hour", "songID": "song-new",
                                         "coverArt": "al-al-2", "inLibrary": True})
        self.assertEqual((found["weekday"], found["allTime"]), ("Sunday", 12345))
        self.assertEqual([member["alias"] for member in answer["party"]], ["The Northwind Choir fan", "The Somebody Else fan"])
        self.assertEqual(found["shared"][0]["name"], "Northwind Choir")
        self.assertTrue(all("range=this_year" in call for call in self.calls if "/stats/" in call))

    def test_kept_a_day(self):
        year = time.localtime().tm_year
        self.twins.answer(year, self.mine)
        before = len(self.calls)
        self.twins.answer(year, self.mine)
        self.assertEqual(len(self.calls), before)

    def test_a_kept_answer_comes_at_once_and_is_redone_behind_it(self):
        year = time.localtime().tm_year
        first = self.twins.answer(year, self.mine)
        # Your top artists moved: the last answer, straight away, and one refresh waiting.
        moved = [self.mine[1], self.mine[0], self.mine[2]]
        before = len(self.calls)
        self.assertEqual(self.twins.answer(year, moved), first)
        self.assertEqual(self.twins.answer(year, moved), first)
        self.assertEqual((len(self.calls), len(self.pending)), (before, 1))
        self.pending.pop()()
        self.assertEqual(self.twins.cache[f"latest:{year}:this_year"]["names"], ["Mira Vale", "Northwind Choir", "Volt Hour"])
        # Done: the same artists ask for nothing more.
        self.twins.answer(year, moved)
        self.assertEqual(self.pending, [])

    def test_a_day_old_answer_is_redone_too(self):
        year = time.localtime().tm_year
        self.twins.answer(year, self.mine)
        self.twins.cache[f"latest:{year}:this_year"]["at"] -= twin.ANSWER_AGE
        self.twins.answer(year, self.mine)
        self.assertEqual(len(self.pending), 1)

    def test_answers_kept_under_their_artists_carry_over(self):
        old = {"answer:this_year:abc": {"at": 1.0, "answer": {"range": "this_year", "twin": None, "party": []}},
               "answer:this_year:def": {"at": 2.0, "answer": {"range": "this_year", "twin": {"alias": "newer"}, "party": []}}}
        (self.folder / "twins.json").write_text(json.dumps(old))
        twins = twin.Twins(self.folder, "", self.standing, fetch=lambda url: None, pause=0, later=self.pending.append)
        year = time.localtime().tm_year
        self.assertEqual(twins.answer(year, self.mine)["twin"], {"alias": "newer"})
        self.assertFalse(any(slot.startswith("answer:") for slot in twins.cache))
        self.assertEqual(len(self.pending), 1)

    def test_no_twin_for_a_year_listenbrainz_has_dropped(self):
        self.assertEqual(self.twins.answer(2019, self.mine), {"range": None, "twin": None, "party": []})


if __name__ == "__main__":
    unittest.main()
