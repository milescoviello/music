import base64
import io
import json
import tempfile
import unittest
import zlib
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock

from sonic.http import make_handler
from sonic.service import Service, stored_result
from sonic.store import Store
from tests.test_store import result, track


def fingerprint(data, rate=43):
    return {"rate": rate, "data": base64.b64encode(data).decode()}


class Batch(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        path = Path(folder.name)
        self.store = Store(path / "sonic.db")
        self.store.sync([track(i) for i in "abcdefghi"])
        self.service = SimpleNamespace(store=self.store, config=SimpleNamespace(data_dir=path, token=""))
        self.service.analysis = Mock(side_effect=lambda i: Service.analysis(self.service, i))
        self.handler = make_handler(self.service)

    def save(self, i, doc):
        blob = stored_result({"id": i, "analysis": doc})["analysis"]
        self.store.save(dict(result(i, [-10]), analysis=blob))

    def post(self, body):
        data = json.dumps(body).encode()
        handler = self.handler.__new__(self.handler)
        handler.path = "/v1/tracks/analysis"
        handler.headers = {"Content-Length": str(len(data))}
        handler.rfile = io.BytesIO(data)
        handler.wfile = io.BytesIO()
        handler.requestline = "POST /v1/tracks/analysis HTTP/1.1"
        handler.request_version = "HTTP/1.1"
        handler.command = "POST"
        handler.do_POST()
        headers, content = handler.wfile.getvalue().split(b"\r\n\r\n")
        return int(headers.split()[1]), json.loads(content)

    def test_beats_come_with_where_sections_start(self):
        rhythm = lambda i: Service.rhythm(self.service, i)
        self.save("a", {"sections": [{"start": 0.0, "end": 8.12345}, {"start": 8.12345, "end": 30.0}]})
        self.assertEqual(rhythm("a")["sectionStarts"], [8.123])
        self.save("b", {})
        self.assertEqual(rhythm("b")["sectionStarts"], [])
        self.assertIsNone(rhythm("missing"))

    def test_beats_at_the_ends_come_once_found_and_an_error_is_none(self):
        rhythm = lambda i: Service.rhythm(self.service, i)
        for i in "abc":
            self.save(i, {})
        self.store.set_end_beats([
            ('{"start":{"beats":[0.5,1.0],"downbeats":[0.5]},"end":{"beats":[],"downbeats":[]}}', "a"),
            ('{"error":"could not read it"}', "b"),
        ])
        self.assertEqual((rhythm("a")["startBeats"], rhythm("a")["endBeats"]), ([0.5, 1.0], []))
        self.assertEqual((rhythm("a")["startDownbeats"], rhythm("a")["endDownbeats"]), ([0.5], []))
        self.assertEqual((rhythm("b")["startBeats"], rhythm("b")["endBeats"]), (None, None))
        self.assertEqual((rhythm("b")["startDownbeats"], rhythm("b")["endDownbeats"]), ([], []))
        self.assertEqual((rhythm("c")["startBeats"], rhythm("c")["endBeats"]), (None, None))

    def test_projection_preserves_false_zero_and_unknown(self):
        self.save("a", {"vocals": {"instrumental": False}, "summary": {"energy": 0},
                        "loudness": {"integrated": -23}, "tempo": {"bpm": 120.5},
                        "key": {"tonic": "A", "scale": "minor", "strength": 0.7}})
        self.save("b", {"vocals": {"instrumental": True}})
        self.save("c", {"vocals": None})
        self.save("d", {"vocals": {"instrumental": 1}})
        self.store._db.execute("pragma query_only=on")
        status, body = self.post({"ids": ["b", "a", "a", "c", "d", "e", "missing"]})
        self.assertEqual(status, 200)
        self.assertEqual(self.service.analysis.call_count, 6)
        self.assertEqual(body["items"][1], {"id": "a", "instrumental": False, "energy": 0, "loudnessLufs": -23,
                                            "bpm": 120.5, "key": {"tonic": "A", "scale": "minor"}})
        self.assertIsNone(body["items"][0]["key"])
        self.assertEqual([i["id"] for i in body["items"]], ["b", "a", "c", "d", "e", "missing"])
        self.assertEqual([i["instrumental"] for i in body["items"]], [True, False, None, None, None, None])
        self.assertEqual(body["duplicates"], [])

    def test_exact_groups_only(self):
        raw = bytes(range(256)) * 4
        near = raw[:-1] + b"\xfe"
        for i, fp in zip("abcdefghi", [fingerprint(raw), fingerprint(near), fingerprint(raw),
                                       fingerprint(near), fingerprint(raw, 42), fingerprint(raw[:4]),
                                       fingerprint(raw[:4]), {"rate": 43, "data": "!"}, fingerprint(raw)]):
            self.save(i, {"fingerprint": fp})
        for ids in ("abcdefgha", "hgfedcba"):
            self.assertEqual(self.post({"ids": list(ids)})[1]["duplicates"], [
                {"comparison": "exactFingerprint", "ids": ["a", "c"]},
                {"comparison": "exactFingerprint", "ids": ["b", "d"]},
            ])

    def test_limits_before_lookup_and_token_before_body(self):
        for ids in ([], ["a"] * 101, "abc", [1], [" "], ["a" * 65536]):
            self.assertEqual(self.post({"ids": ids})[0], 400)
        self.service.config.token = "synthetic"
        self.assertEqual(self.post({})[0], 401)
        self.service.analysis.assert_not_called()

    def test_corrupt_document_is_an_error(self):
        self.service.analysis.side_effect = zlib.error()
        with self.assertLogs("sonic", level="ERROR"):
            self.assertEqual(self.post({"ids": ["a"]})[0], 500)
