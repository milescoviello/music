import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from sonic.service import Service, stored_result

# A stand-in for `music-analyse serve`: a line out per job, and death, the way a decoder
# crash takes a process down, on the track called "bad".
FAKE_WORKER = """#!{python}
import json, os, sys
for line in sys.stdin:
    job = json.loads(line)
    if job["id"] == "bad":
        os._exit(134)
    print(json.dumps({{"id": job["id"], "vector": None, "levels": "AAA=", "loudness": -9.0,
                      "lra": 4.0, "duration": 1.0, "analysis": {{"version": 2}}}}), flush=True)
"""


class FakeStore:
    def __init__(self, ids):
        self.jobs = [(track_id, f"/music/{track_id}.flac", 100.0) for track_id in ids]
        self.saved = {}

    def pending(self):
        return self.jobs

    def save(self, result):
        self.saved[result["id"]] = result.get("error", "ok")


class AnalysisPass(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.worker = Path(self.dir.name) / "music-analyse"
        self.worker.write_text(FAKE_WORKER.format(python=sys.executable))
        self.worker.chmod(self.worker.stat().st_mode | stat.S_IEXEC)

    def tearDown(self):
        self.dir.cleanup()

    def run_pass(self, ids):
        fake = SimpleNamespace(
            config=SimpleNamespace(workers=2, model="model.onnx", analyser=self.worker),
            store=FakeStore(ids), analysing=False, refresh_index=lambda: None,
        )
        fake._run = lambda jobs, total, threads: Service._run(fake, jobs, total, threads)
        Service.analyse_pending(fake)
        return fake.store.saved

    def test_one_track_that_crashes_does_not_stop_the_rest(self):
        ids = [f"t{index}" for index in range(9)]
        ids.insert(3, "bad")
        saved = self.run_pass(ids)
        self.assertEqual(saved.pop("bad"), "crashed the analyser")
        self.assertEqual(saved, {track_id: "ok" for track_id in ids if track_id != "bad"})

    def test_a_pass_with_nothing_wrong(self):
        self.assertEqual(self.run_pass(["a", "b", "c"]), {"a": "ok", "b": "ok", "c": "ok"})

    def test_a_result_is_stored_as_bytes_and_a_compressed_document(self):
        import base64
        import zlib
        line = {"id": "t", "vector": base64.b64encode(b"\x00" * 200).decode(), "levels": "AAA=",
                "beats": None, "analysis": {"version": 2, "tempo": None}}
        stored = stored_result(line)
        self.assertEqual(stored["vector"], b"\x00" * 200)
        self.assertEqual(stored["levels"], b"\x00\x00")
        self.assertIsNone(stored["beats"])
        self.assertEqual(json.loads(zlib.decompress(stored["analysis"])), {"version": 2, "tempo": None})
        self.assertEqual(stored_result({"id": "t", "error": "no"}), {"id": "t", "error": "no"})


if __name__ == "__main__":
    unittest.main()
