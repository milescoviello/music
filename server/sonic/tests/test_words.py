"""Translations for the desktop's lyrics: the queue and the cache, without a model."""

import json
import tempfile
import time
import unittest
from pathlib import Path

from sonic.words import Translations, _write_whole, numbered_lines


class FakeTranslations(Translations):
    """The model upper-cases; the draft, when there is one, adds "~"."""

    def __init__(self, data_dir, fail=False, drafts=False):
        self.fail = fail
        self.drafts = drafts
        self.calls = 0
        super().__init__(data_dir, "http://unused", "unused")

    def draft(self, language, lines):
        return [f"~{line}" for line in lines] if self.drafts else None

    @staticmethod
    def quiet():
        return True

    def _translate(self, language, lines):
        self.calls += 1
        if self.fail:
            raise ValueError("no model")
        return [line.upper() for line in lines]


class TranslationQueue(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def settled(self, translations, language, lines):
        deadline = time.time() + 5
        while time.time() < deadline:
            status, body = translations.answer(language, lines)
            if status != 202:
                return status, body
            time.sleep(0.02)
        self.fail("still translating")

    def test_a_song_is_translated_once_then_kept(self):
        translations = FakeTranslations(self.dir)
        self.assertEqual(translations.answer("ja", ["kimi", "boku"])[0], 202)
        self.assertEqual(self.settled(translations, "ja", ["kimi", "boku"]), (200, {"lines": ["KIMI", "BOKU"]}))
        # Asked again after a restart: from disk, not translated again.
        again = FakeTranslations(self.dir)
        self.assertEqual(again.answer("ja", ["kimi", "boku"]), (200, {"lines": ["KIMI", "BOKU"]}))
        self.assertEqual(translations.calls + again.calls, 1)

    def test_a_failure_is_said_and_not_retried_at_once(self):
        translations = FakeTranslations(self.dir, fail=True)
        translations.answer("ja", ["kimi"])
        status, body = self.settled(translations, "ja", ["kimi"])
        self.assertEqual(status, 503)
        self.assertIn("no model", body["error"])
        self.assertEqual(translations.calls, 1)

    def test_a_draft_answers_at_once_and_the_model_replaces_it(self):
        translations = FakeTranslations(self.dir, drafts=True)
        self.assertEqual(translations.answer("ja", ["kimi"]), (200, {"lines": ["~kimi"], "draft": True}))
        deadline = time.time() + 5
        while time.time() < deadline and translations.answer("ja", ["kimi"])[1].get("draft"):
            time.sleep(0.02)
        self.assertEqual(translations.answer("ja", ["kimi"]), (200, {"lines": ["KIMI"]}))

    def test_the_models_numbered_lines_are_read_in_order(self):
        self.assertEqual(numbered_lines("1. I called\n2) your name\n", 2), ["I called", "your name"])
        self.assertEqual(numbered_lines("Here you go:\n1. one\n2. two\n3. three", 3), ["one", "two", "three"])
        self.assertIsNone(numbered_lines("1. one\n3. three", 3))

    def test_a_whole_song_translation_answers_by_the_lines_words(self):
        translations = FakeTranslations(self.dir)
        (self.dir / "song-translations" / "abc.json").write_text(json.dumps({
            "language": "ru", "source": ["Ветер над рекой", "Не гаси свет"],
            "english": ["Wind over the river", "Don't turn off the light"],
            "notes": [None, "an idiom"], "engine": "flash-next"}, ensure_ascii=False))
        # Only some lines, another order, a chorus twice, punctuation and case changed.
        asked = ["не гаси свет!", "Ветер над рекой", "Ветер над рекой", ""]
        status, body = translations.answer("ru", asked, "abc")
        self.assertEqual(status, 200)
        self.assertEqual(body["lines"], ["Don't turn off the light", "Wind over the river", "Wind over the river", ""])
        self.assertEqual(body["notes"], ["an idiom", None, None, None])
        self.assertEqual(body["engine"], "flash-next")
        self.assertEqual(translations.calls, 0)

    def test_a_line_the_song_translation_lacks_goes_the_usual_way(self):
        translations = FakeTranslations(self.dir)
        (self.dir / "song-translations" / "abc.json").write_text(json.dumps({
            "language": "ja", "source": ["kimi"], "english": ["you"], "engine": "flash-next"}))
        self.assertEqual(translations.answer("ja", ["kimi", "boku"], "abc")[0], 202)
        self.assertEqual(translations.answer("ja", ["kimi"], "abc"), (200, {"lines": ["you"], "engine": "flash-next"}))
        self.assertEqual(translations.answer("ja", ["kimi"], "../abc")[0], 202)
        # Both went to the model: they finish before the folder is removed.
        self.settled(translations, "ja", ["kimi", "boku"])
        self.settled(translations, "ja", ["kimi"])

    def test_made_only_answers_from_what_is_made_and_starts_nothing(self):
        translations = FakeTranslations(self.dir, drafts=True)
        (self.dir / "song-translations" / "abc.json").write_text(json.dumps({
            "language": "xx", "source": ["zorvat mil"], "english": ["the far hill"], "engine": "claude"}))
        self.assertEqual(translations.answer("xx", ["zorvat mil"], "abc", made_only=True),
                         (200, {"lines": ["the far hill"], "engine": "claude"}))
        # Nothing made for these: no draft, nothing queued for the model.
        self.assertEqual(translations.answer("xx", ["kelu tasa"], "abc", made_only=True)[0], 404)
        self.assertEqual(translations.answer("xx", ["kelu tasa"], None, made_only=True)[0], 404)
        self.assertFalse(list((self.dir / "translations").glob("*.draft.json")))
        time.sleep(0.1)
        self.assertEqual(translations.calls, 0)
        # Made the usual way, it is then there for a made-only ask too.
        translations = FakeTranslations(self.dir)
        translations.answer("xx", ["kelu tasa"])
        self.settled(translations, "xx", ["kelu tasa"])
        self.assertEqual(translations.answer("xx", ["kelu tasa"], None, made_only=True), (200, {"lines": ["KELU TASA"]}))

    def test_nonsense_is_refused(self):
        translations = FakeTranslations(self.dir)
        self.assertEqual(translations.answer("ja", [])[0], 400)
        self.assertEqual(translations.answer("ja", ["a"] * 401)[0], 400)



class WholeFileTests(unittest.TestCase):
    def test_a_translation_appears_whole_or_not_at_all(self):
        import os
        from unittest import mock
        with tempfile.TemporaryDirectory() as folder:
            target = Path(folder) / "key.json"
            seen = []
            rename = os.replace

            def watched(source, destination):
                seen.append((Path(destination).exists(), Path(source).read_text()))
                rename(source, destination)

            with mock.patch("sonic.words.os.replace", watched):
                _write_whole(target, '["you"]')
            self.assertEqual(seen, [(False, '["you"]')])
            self.assertEqual(list(Path(folder).iterdir()), [target])
            self.assertEqual(target.read_text(), '["you"]')

if __name__ == "__main__":
    unittest.main()
