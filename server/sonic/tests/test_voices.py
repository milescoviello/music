"""The instrumental filter's data: each track's voice, from its analysis document."""

import json
import tempfile
import unittest
import zlib
from pathlib import Path

from sonic.service import backfill_voices, stored_result, voice_of
from sonic.store import Store
from tests.test_store import result, track


def document(share, instrumental):
    return {"duration": 1.0, "vocals": {"share": share, "spans": [], "instrumental": instrumental}}


class VoiceTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Store(Path(folder.name) / "sonic.db")
        self.store.sync([track("sung"), track("played"), track("waiting")])

    def test_a_document_says_how_much_voice_it_has(self):
        self.assertEqual(voice_of(document(0.8, False)), (0.8, 0))
        self.assertEqual(voice_of(document(0.05, True)), (0.05, 1))
        self.assertEqual(voice_of({"duration": 1.0}), (None, None))

    def test_a_saved_result_keeps_its_voice(self):
        for name, share, instrumental in (("sung", 0.9, False), ("played", 0.02, True)):
            self.store.save(stored_result({**self.raw(name), "analysis": document(share, instrumental)}))
        self.assertEqual(self.store.voices(), (["played"], 2))

    def test_documents_stored_before_the_column_are_read_once(self):
        for name, share, instrumental in (("sung", 0.9, False), ("played", 0.02, True)):
            self.store.save({**result(name, [-40, -12]),
                             "analysis": zlib.compress(json.dumps(document(share, instrumental)).encode())})
        self.assertEqual(self.store.voices(), ([], 0))
        self.assertEqual(backfill_voices(self.store), 2)
        self.assertEqual(self.store.voices(), (["played"], 2))
        self.assertEqual(backfill_voices(self.store), 0)

    @staticmethod
    def raw(name):
        import base64
        saved = result(name, [-40, -12])
        return {**saved, **{k: base64.b64encode(saved[k]).decode() for k in ("vector", "levels", "beats")}}


if __name__ == "__main__":
    unittest.main()
