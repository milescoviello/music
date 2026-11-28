import sqlite3
import tempfile
import unittest
from pathlib import Path

from sonic import standing

STATS = {"total_user_count": 1000, "total_listen_count": 100_000,
         "listeners": [{"listen_count": 5000}, {"listen_count": 3000}, {"listen_count": 2000}]}


class Place(unittest.TestCase):
    def test_ahead_of_a_listed_listener_is_an_exact_rank(self):
        got = standing.place(2500, STATS)
        self.assertEqual((got["rank"], got["exact"], got["times"], got["averagePlays"]), (3, True, 25.0, 100.0))
        self.assertAlmostEqual(got["topPercent"], 0.3)

    def test_behind_them_is_an_estimate_that_falls_with_fewer_plays(self):
        many, few = standing.place(800, STATS), standing.place(60, STATS)
        self.assertFalse(many["exact"])
        self.assertLess(many["topPercent"], few["topPercent"])
        self.assertGreaterEqual(many["topPercent"], 0.4)          # never ahead of the listed three
        self.assertLess(few["topPercent"], 100)

    def test_nothing_to_go_on(self):
        self.assertEqual(standing.place(10, {"total_user_count": 0}), {})
        self.assertEqual(standing.place(0, STATS), {})


class Lookup(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        db = Path(self.dir.name) / "navidrome.db"
        connection = sqlite3.connect(db)
        connection.executescript("""
            create table artist (name text, mbz_artist_id text);
            create table media_file (artist text, mbz_recording_id text);
            insert into artist values ('The Lanterns', 'aaaa-1'), ('Juniper Vale', '');
            insert into media_file values ('Juniper Vale', 'rec-9');
        """)
        connection.commit()
        connection.close()
        self.asked = []

        def fetch(url):
            self.asked.append(url)
            if "/metadata/recording/" in url:
                return {"rec-9": {"artist": {"artists": [{"name": "Juniper Vale", "artist_mbid": "bbbb-2"}]}}}
            return {"payload": dict(STATS)}
        self.make = lambda: standing.Standing(Path(self.dir.name), str(db), fetch=fetch)

    def tearDown(self):
        self.dir.cleanup()

    def test_ids_from_navidrome_or_a_recording_and_kept(self):
        rows = self.make().answer([{"name": "The Lanterns", "plays": 2500}, {"name": "Juniper Vale", "plays": 60},
                                   {"name": "Nobody Here", "plays": 5}])
        self.assertEqual([r.get("mbid") for r in rows], ["aaaa-1", "bbbb-2", None])
        self.assertEqual(rows[0]["rank"], 3)
        self.assertNotIn("topPercent", rows[2])
        asked = len(self.asked)
        self.make().answer([{"name": "The Lanterns", "plays": 2500}, {"name": "Juniper Vale", "plays": 60}])
        self.assertEqual(len(self.asked), asked)                     # all from standing.json


if __name__ == "__main__":
    unittest.main()
