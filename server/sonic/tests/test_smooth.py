import random
import unittest

import numpy as np

from sonic import smooth
from sonic.smooth import Song


def unit(*values):
    vector = np.array(values, dtype=np.float32)
    return vector / np.linalg.norm(vector)


class CamelotTests(unittest.TestCase):
    def test_the_wheel(self):
        self.assertEqual(smooth.camelot("C", "major"), (8, "B"))
        self.assertEqual(smooth.camelot("A", "minor"), (8, "A"))
        self.assertEqual(smooth.camelot("G", "major"), (9, "B"))
        self.assertEqual(smooth.camelot("E", "minor"), (9, "A"))
        self.assertEqual(smooth.camelot("F", "major"), (7, "B"))
        self.assertEqual(smooth.camelot("Ab", "major"), smooth.camelot("G#", "major"))
        self.assertIsNone(smooth.camelot(None, None))

    def test_steps(self):
        c = Song("c", key="C", scale="major")
        self.assertEqual(smooth.key_steps(c, Song("a", key="A", scale="minor")), 1)
        self.assertEqual(smooth.key_steps(c, Song("g", key="G", scale="major")), 1)
        self.assertEqual(smooth.key_steps(c, Song("c2", key="C", scale="major")), 0)
        self.assertEqual(smooth.key_steps(c, Song("fs", key="F#", scale="major")), 6)


class TempoTests(unittest.TestCase):
    def test_half_and_double_are_the_same(self):
        self.assertAlmostEqual(smooth.tempo_gap(Song("a", bpm=120), Song("b", bpm=60)), 0)
        self.assertAlmostEqual(smooth.tempo_gap(Song("a", bpm=120), Song("b", bpm=240)), 0)
        self.assertLess(smooth.tempo_gap(Song("a", bpm=120), Song("b", bpm=126)), smooth.SAME_TEMPO)
        self.assertGreater(smooth.tempo_gap(Song("a", bpm=120), Song("b", bpm=90)), 0.3)


class OrderTests(unittest.TestCase):
    def songs(self, count=120, seed=1):
        rng = random.Random(seed)
        keys = list(smooth._PITCH)[:12]
        return [
            Song(
                f"s{index}",
                bpm=rng.choice([70, 90, 100, 120, 128, 140, 174]),
                key=rng.choice(keys),
                scale=rng.choice(["major", "minor"]),
                loudness=rng.uniform(-16, -6),
                artist=f"artist{index % 15}",
                vector=unit(*[rng.uniform(-1, 1) for _ in range(8)]),
            )
            for index in range(count)
        ]

    def test_every_song_once(self):
        songs = self.songs()
        result = smooth.order(songs, ["x1", "x2", "x3"], seed=4)
        self.assertEqual(sorted(result), sorted([song.id for song in songs] + ["x1", "x2", "x3"]))

    def test_smoother_than_a_plain_shuffle(self):
        songs = self.songs()
        by_id = {song.id: song for song in songs}
        smooth_order = [by_id[i] for i in smooth.order(songs, [], seed=7)]
        plain = songs[:]
        random.Random(7).shuffle(plain)
        self.assertLess(smooth.roughness(smooth_order), smooth.roughness(plain) * 0.7)

    def test_never_the_same_artist_twice_running_when_there_is_a_choice(self):
        songs = self.songs()
        by_id = {song.id: song for song in songs}
        result = [by_id[i] for i in smooth.order(songs, [], seed=2)]
        repeats = sum(a.artist == b.artist for a, b in zip(result, result[1:]))
        self.assertLessEqual(repeats, 1)

    def test_still_a_shuffle(self):
        songs = self.songs()
        self.assertNotEqual(smooth.order(songs, [], seed=1), smooth.order(songs, [], seed=2))

    def test_starts_where_asked(self):
        songs = self.songs()
        self.assertEqual(smooth.order(songs, ["x"], start="s42", seed=3)[0], "s42")
        self.assertEqual(smooth.order(songs, ["x"], start="x", seed=3)[0], "x")

    def test_a_pair_beat_matched_fades_can_match_is_preferred(self):
        here = Song("a", bpm=120, key="C", scale="major", loudness=-9, confidence=3.0)
        sure = Song("b", bpm=122, key="C", scale="major", loudness=-9, confidence=3.0)
        unsure = Song("c", bpm=122, key="C", scale="major", loudness=-9, confidence=0.8)
        self.assertLess(smooth.cost(here, sure, []), smooth.cost(here, unsure, []))

    def test_nothing_known(self):
        self.assertEqual(sorted(smooth.order([], ["a", "b"], seed=1)), ["a", "b"])
        self.assertEqual(smooth.order([], []), [])


if __name__ == "__main__":
    unittest.main()
