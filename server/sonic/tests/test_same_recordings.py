"""Copies of one recording: each track's fingerprint kept from its analysis, the analyser's
grouping of them, and the groups served with each copy's title and artist."""

import base64
import json
import stat
import tempfile
import unittest
import zlib
from pathlib import Path
from types import SimpleNamespace

from sonic.service import Service, backfill_prints, print_of, stored_result
from sonic.store import Store
from tests.test_store import result, track

WORDS = (1).to_bytes(4, "little") + (2).to_bytes(4, "little")


def document():
    return {"duration": 1.0, "fingerprint": {"rate": 43.07, "data": base64.b64encode(WORDS).decode()}}


class SameRecordingTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)
        self.store = Store(self.dir / "sonic.db")
        self.store.sync([track("a"), track("b"), track("c")])

    def test_a_document_gives_its_fingerprint_words(self):
        self.assertEqual(print_of(document()), WORDS)
        self.assertEqual(print_of({"duration": 1.0}), b"")

    def test_a_saved_result_keeps_its_fingerprint_and_old_ones_are_read_once(self):
        raw = {**result("a", [-40, -12]), "analysis": document()}
        raw = {**raw, **{k: base64.b64encode(raw[k]).decode() for k in ("vector", "levels", "beats")}}
        self.store.save(stored_result(raw))
        self.store.save({**result("b", [-40, -12]), "analysis": zlib.compress(json.dumps(document()).encode())})
        self.assertEqual([row[0] for row in self.store.prints()], ["a"])
        self.assertEqual(backfill_prints(self.store), 1)
        self.assertEqual([(row[0], row[2]) for row in self.store.prints()], [("a", WORDS), ("b", WORDS)])
        self.assertEqual(backfill_prints(self.store), 0)

    def test_the_analysers_groups_are_kept_and_served_with_names(self):
        for name in ("a", "b", "c"):
            self.store.save({**result(name, [-40, -12]), "analysis": zlib.compress(json.dumps(document()).encode())})
        backfill_prints(self.store)
        heard = self.dir / "heard.txt"
        analyser = self.dir / "analyser"
        analyser.write_text(f"#!/bin/sh\ncat > {heard}\necho '{{\"groups\": [[\"a\", \"c\"]]}}'\n")
        analyser.chmod(analyser.stat().st_mode | stat.S_IEXEC)
        fake = SimpleNamespace(store=self.store, config=SimpleNamespace(analyser=analyser))
        Service.find_same_recordings(fake)
        sent = [json.loads(line)["id"] for line in heard.read_text().splitlines()]
        self.assertEqual(sent, ["a", "b", "c"])
        self.assertEqual(Service.same_recordings(fake), {"groups": [[
            {"id": "a", "title": "a", "artist": "x"}, {"id": "c", "title": "c", "artist": "x"},
        ]]})


    def test_the_served_analysis_carries_the_library_around_it(self):
        for name, loudness in (("a", -10.0), ("b", -14.0), ("c", -9.0)):
            self.store.save({**result(name, [-40, -12]), "loudness": loudness,
                             "analysis": zlib.compress(json.dumps(document()).encode())})
        self.store.set_same_recordings([["a", "c"]])
        self.store.set_bandwidth([('{"reach":{"kind":"lossySource","cutoff_hz":16000.0}}', "a"),
                                  ('{"error":"unreadable"}', "c")])
        fake = SimpleNamespace(store=self.store, _loudness=None)
        fake.analysis = lambda track_id: Service.analysis(fake, track_id)
        fake.bandwidth = lambda track_id: Service.bandwidth(fake, track_id)
        served = Service.served_analysis(fake, "a")
        self.assertEqual(served["library"]["loudnessAverage"], -11.0)
        self.assertEqual(served["library"]["copies"],
                         [{"id": "c", "title": "c", "artist": "x", "album": "a", "format": "FLAC"}])
        self.assertEqual(served["bandwidth"], {"reach": {"kind": "lossySource", "cutoff_hz": 16000.0}})
        self.assertNotIn("bandwidth", Service.served_analysis(fake, "c"))
        self.assertIsNone(Service.bandwidth(fake, "c"))
        self.assertIsNone(Service.served_analysis(fake, "missing"))

if __name__ == "__main__":
    unittest.main()
