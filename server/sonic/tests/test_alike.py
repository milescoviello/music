"""More like this: tempo and key on top of the sound, and the words for why."""

import unittest

from sonic.alike import camelot, keys_mix, ordered, tempo_match


class AlikeTests(unittest.TestCase):
    def test_keys_mix_as_the_camelot_wheel_says(self):
        c_major, a_minor, g_major, f_sharp_minor = (camelot("C", "major"), camelot("A", "minor"),
                                                    camelot("G", "major"), camelot("F#", "minor"))
        self.assertEqual(c_major, (8, "B"))
        self.assertEqual(keys_mix(c_major, c_major), "the same key")
        self.assertEqual(keys_mix(c_major, g_major), "a neighbouring key")
        self.assertEqual(keys_mix(c_major, a_minor), "the relative key")
        self.assertIsNone(keys_mix(c_major, f_sharp_minor))
        self.assertIsNone(keys_mix(c_major, camelot("H", "major")))

    def test_tempos_match_the_same_or_at_double_or_half(self):
        self.assertEqual(tempo_match(120, 122), "the same tempo")
        self.assertEqual(tempo_match(120, 60.5), "half the tempo")
        self.assertEqual(tempo_match(120, 241), "double the tempo")
        self.assertIsNone(tempo_match(120, 135))
        self.assertIsNone(tempo_match(None, 120))

    def test_a_matching_tempo_and_key_move_a_track_up(self):
        mine = (120.0, "C", "major")
        near = [("far-off", 0.10), ("in-step", 0.12)]
        features = {"far-off": (97.0, "F#", "minor"), "in-step": (121.0, "G", "major")}
        items = ordered(mine, near, features, 5)
        self.assertEqual([i["id"] for i in items], ["in-step", "far-off"])
        self.assertEqual(items[0]["why"], ["a similar sound", "the same tempo", "a neighbouring key"])
        self.assertEqual(items[1]["why"], ["a similar sound"])


if __name__ == "__main__":
    unittest.main()
