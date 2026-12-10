import json
import sqlite3
import tempfile
import unittest
from unittest import mock
from pathlib import Path

from sonic.search_meanings import SearchMeanings, languages_of, pieces
from sonic.transliterate import latin

DICTIONARIES = {
    "ja": [
        {"word": "港", "senses": [{"glosses": ["harbour, port"]}], "forms": [{"form": "minato", "tags": ["romanization"]}]},
        {"word": "そよ風", "senses": [{"glosses": ["breeze"]}],
         "forms": [{"form": "そよかぜ", "tags": ["hiragana"]}, {"form": "soyokaze", "tags": ["romanization"]}]},
        {"word": "愛する", "senses": [{"glosses": ["to love"]}],
         "forms": [{"form": "あいして", "tags": ["te-form"]}, {"form": "aisuru", "tags": ["romanization"]}]},
        {"word": "町", "senses": [{"glosses": ["town"]}], "forms": [{"form": "machi", "tags": ["romanization"]}]},
        {"word": "恋", "senses": [{"glosses": ["love"]}], "forms": [{"form": "koi", "tags": ["romanization"]}]},
        {"word": "鯉", "senses": [{"glosses": ["koi, a carp"]}], "forms": [{"form": "koi", "tags": ["romanization"]}]},
        {"word": "機械", "senses": [{"glosses": ["machine"]}], "forms": [{"form": "kikai", "tags": ["romanization"]}]},
        {"word": "始める", "senses": [{"glosses": ["to begin"]}],
         "forms": [{"form": "始めました", "tags": ["polite", "past"]}, {"form": "hajimeru", "tags": ["romanization"]}]},
    ],
    "ru": [
        {"word": "кровь", "senses": [{"glosses": ["blood"]}], "forms": [{"form": "кро́ви", "tags": ["genitive"]}]},
        {"word": "сад", "senses": [{"glosses": ["garden"]}], "forms": []},
    ],
    "es": [
        {"word": "cantar", "senses": [{"glosses": ["to sing"]}], "forms": [{"form": "cantando", "tags": ["gerund"]}]},
        {"word": "cantando", "senses": [{"glosses": ["gerund of cantar"], "form_of": [{"word": "cantar"}]}]},
        {"word": "Cantando", "pos": "name", "senses": [{"glosses": ["a surname"]}]},
    ],
    "de": [
        {"word": "Liebe", "senses": [{"glosses": ["love"]}], "forms": [{"form": "Liebes", "tags": ["genitive"]}]},
        {"word": "Lied", "senses": [{"glosses": ["song"]}]},
    ],
}


class SearchMeaningsTest(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.root = Path(self.folder.name)
        db = sqlite3.connect(self.root / "navidrome.db")
        db.execute("create table media_file (id text, title text, artist text, album text, album_id text,"
                   " artist_id text, missing integer)")
        db.execute("create table album (id text, name text)")
        db.execute("create table artist (id text, name text)")
        db.executemany("insert into media_file values (?, ?, ?, ?, ?, ?, 0)", [
            ("s1", "Low Tide", "Glass Harbor", "Tidewater", "al1", "ar1"),
            ("s2", "そよかぜの港", "Test Band", "First Album", "al2", "ar2"),
            ("s3", "Soyokaze no Minato", "Test Band", "Second Album", "al3", "ar2"),
            ("s4", "Река крови", "Тестовая группа", "Песни", "al4", "ar3"),
            ("s5", "Cantando", "Banda de Prueba", "Canciones", "al5", "ar4"),
            ("s6", "Aishite", "Test Band", "Second Album", "al3", "ar2"),
            ("s7", "Hajimemashita", "Test Band", "Second Album", "al3", "ar2"),
            ("s8", "Soyokazenominato", "Test Band", "Second Album", "al3", "ar2"),
            ("s9", "Liebeslied", "Testband", "Lieder", "al6", "ar5"),
            ("s10", "Machine Heart", "Test Band", "Second Album", "al3", "ar2"),
            ("s12", "Koi", "Test Band", "Second Album", "al3", "ar2"),
        ])
        db.executemany("insert into album values (?, ?)", [("al1", "Tidewater"), ("al2", "First Album"),
                                                           ("al3", "Second Album"), ("al4", "Песни"),
                                                           ("al5", "Canciones")])
        db.executemany("insert into artist values (?, ?)", [("ar1", "Glass Harbor"), ("ar2", "Test Band"),
                                                            ("ar3", "Тестовая группа"), ("ar4", "Banda de Prueba")])
        db.commit()
        db.close()
        translations = self.root / "song-translations"
        translations.mkdir()
        for song, language in (("s3", "ja"), ("s5", "es"), ("s6", "ja"), ("s7", "ja"), ("s8", "ja"), ("s9", "de"), ("s10", "ja"), ("s12", "ja")):
            (translations / f"{song}.json").write_text(json.dumps({"language": language}))
        self.streamed = []
        self.now = 1_000_000.0

    def tearDown(self):
        self.folder.cleanup()

    def meanings(self):
        def stream(language):
            self.streamed.append(language)
            return [json.dumps(entry, ensure_ascii=False) for entry in DICTIONARIES.get(language, [])]
        return SearchMeanings(self.root, self.root / "navidrome.db", stream=stream, clock=lambda: self.now)

    def test_a_name_means_the_same_in_its_script_and_in_latin_letters(self):
        meanings = self.meanings()
        meanings.look_up()
        found = meanings.answer()
        self.assertIn("breeze", found["s2"][0].split())
        self.assertIn("harbour", found["s2"][0].split())
        self.assertIn("breeze", found["s3"][0].split(), "the romanized title, its song sung in Japanese")
        self.assertIn("harbour", found["s3"][0].split())

    def test_an_inflected_word_means_what_its_dictionary_word_does(self):
        meanings = self.meanings()
        meanings.look_up()
        found = meanings.answer()
        self.assertIn("blood", found["s4"][0].split(), "крови is a form of кровь")
        self.assertIn("sing", found["s5"][0].split(), "cantando is a form of cantar")
        self.assertIn("love", found["s6"][0].split(), "aishite is あいして, a form of 愛する")
        self.assertIn("begin", found["s7"][0].split(), "hajimemashita is 始めました, romanized from hajimeru")

    def test_words_run_together_are_split_into_the_words_known(self):
        meanings = self.meanings()
        meanings.look_up()
        found = meanings.answer()
        self.assertTrue({"breeze", "harbour"} <= set(found["s8"][0].split()), "soyokaze + no + minato")
        self.assertTrue({"love", "song"} <= set(found["s9"][0].split()), "Liebes + Lied")

    @mock.patch("sonic.search_meanings.ENGLISH_AT_LEAST", 1)
    def test_an_english_word_in_a_title_sung_in_another_language_is_not_split(self):
        meanings = self.meanings()
        meanings.look_up()
        meanings.look_up()
        found = meanings.by_id()
        self.assertNotIn("town", found.get("s10", [""])[0].split(), "machine is English, not machi + ne")
        self.assertIn("love", found["s12"][0].split(), "koi is English too, and still looked up whole")

    def test_pointers_and_names_mean_nothing(self):
        meanings = self.meanings()
        meanings.look_up()
        words = meanings.answer()["s5"][0].split()
        self.assertNotIn("gerund", words)
        self.assertNotIn("surname", words)

    def test_english_names_are_left_alone_and_only_the_languages_needed_are_read(self):
        meanings = self.meanings()
        meanings.look_up()
        found = meanings.answer()
        self.assertNotIn("s1", found)
        self.assertNotIn("ar1", found)
        self.assertEqual(sorted(self.streamed), ["de", "es", "ja", "ru", "uk", "zh"], "港 is also Chinese")

    def test_a_dictionary_is_downloaded_once_and_new_words_looked_up_in_the_kept_copy(self):
        meanings = self.meanings()
        self.assertGreater(meanings.look_up(), 0)
        self.streamed.clear()
        db = sqlite3.connect(self.root / "navidrome.db")
        db.execute("insert into media_file values ('s11', 'Сад', 'Тестовая группа', 'Песни', 'al4', 'ar3', 0)")
        db.commit()
        db.close()
        self.now += 3600
        self.assertGreater(meanings.look_up(), 0, "the new title's words")
        self.assertEqual(self.streamed, [], "from the kept copy")
        self.assertIn("garden", meanings.by_id()["s11"][0].split())
        self.now += 31 * 24 * 3600
        meanings.look_up()
        self.assertIn("ru", self.streamed, "a month on, fetched again")

    def test_scripts_and_spellings(self):
        self.assertEqual(languages_of("Река"), {"ru", "uk"})
        self.assertEqual(languages_of("港"), {"zh", "ja"})
        self.assertEqual(latin("しゅっぱつ"), "shuppatsu")
        self.assertEqual(latin("がっこう"), "gakkou")
        self.assertEqual(latin("사랑"), "sarang")
        self.assertEqual(latin("кровь"), "krov")
        self.assertIn("の港", pieces("そよかぜの港"))


if __name__ == "__main__":
    unittest.main()
