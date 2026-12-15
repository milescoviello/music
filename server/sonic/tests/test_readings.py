"""Japanese readings for the desktop's lyrics, through the real tagger and dictionary."""

import unittest

from sonic.words import Readings


class ReadingsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.readings = Readings()

    def test_half_width_katakana_is_read_as_written(self):
        line = "ﾀﾞﾝｽ"
        tokens = self.readings.tokens([line])["lines"][0]
        self.assertEqual("".join(t["text"] for t in tokens), line)
        self.assertEqual([t.get("reading") for t in tokens], ["dansu"])

    def test_full_width_katakana_reads_the_same(self):
        tokens = self.readings.tokens(["ダンス"])["lines"][0]
        self.assertEqual([t.get("reading") for t in tokens], ["dansu"])


if __name__ == "__main__":
    unittest.main()
