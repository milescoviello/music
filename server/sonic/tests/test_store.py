import tempfile
import threading
import unittest
from dataclasses import replace
from pathlib import Path

import numpy as np

from sonic.config import ANALYSIS_VERSION
from sonic.library import LibraryTrack
from sonic.store import Store


def track(track_id):
    return LibraryTrack(id=track_id, path=f"/music/{track_id}.flac", album_id="a", artist_id="x",
                        track_artist_id="x", title=track_id, artist="x", album="a", duration=1.0,
                        year=0, plays=0, fingerprint="f")


def result(track_id, levels):
    return {"id": track_id, "vector": np.zeros(50, np.float32).tobytes(),
            "levels": np.array(levels, np.float16).tobytes(), "loudness": None, "lra": None,
            "duration": 1.0, "bpm": 120.0, "beats": np.array([0.5], np.float32).tobytes()}


class RequeueTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Store(Path(folder.name) / "sonic.db")
        self.store.sync([track("clean"), track("broken"), track("waiting")])
        self.store.save(result("clean", [-40, -12, -9]))
        self.store.save(result("broken", [-40, np.inf, np.nan]))

    def test_only_unreadable_levels_are_queued_again(self):
        self.assertEqual([job[0] for job in self.store.pending()], ["waiting"])
        self.assertEqual(self.store.requeue_unreadable_levels(), 1)
        self.assertEqual(sorted(job[0] for job in self.store.pending()), ["broken", "waiting"])

    def test_the_rest_of_the_analysis_is_served_meanwhile(self):
        self.store.requeue_unreadable_levels()
        self.assertEqual(self.store.counts()["analysed"], 2)
        self.assertIsNotNone(self.store.rhythm("broken"))
        self.assertIn("broken", [row[0] for row in self.store.rows()])

    def test_analysed_again_it_is_done(self):
        self.store.requeue_unreadable_levels()
        self.store.save(result("broken", [-40, -11, -8]))
        self.assertEqual([job[0] for job in self.store.pending()], ["waiting"])
        self.assertEqual(self.store.requeue_unreadable_levels(), 0)
        self.assertGreater(ANALYSIS_VERSION, 0)


if __name__ == "__main__":
    unittest.main()


class FingerprintTests(unittest.TestCase):
    """A retag rewrites the file but not the audio: the analysis stays. New audio is analysed."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Store(Path(folder.name) / "sonic.db")

    def synced(self, fingerprint):
        self.store.sync([replace(track("s1"), fingerprint=fingerprint)])

    def test_same_audio_keeps_its_analysis(self):
        from sonic.library import audio_fingerprint
        self.synced(audio_fingerprint("flac", 44100, 16, 2, 201.6))
        self.store.save(result("s1", [-40, -12, -9]))
        self.synced(audio_fingerprint("FLAC", 44100, 16, 2, 201.6004))
        self.assertEqual(self.store.pending(), [])

    def test_new_audio_is_analysed_again(self):
        from sonic.library import audio_fingerprint
        self.synced(audio_fingerprint("flac", 96000, 24, 2, 324.0))
        self.store.save(result("s1", [-40, -12, -9]))
        self.synced(audio_fingerprint("flac", 44100, 16, 2, 325.16))
        self.assertEqual([job[0] for job in self.store.pending()], ["s1"])

    def test_an_old_style_fingerprint_moves_over_without_analysing(self):
        from sonic.library import audio_fingerprint
        self.synced("41923515:2026-11-01T10:00:00Z")
        self.store.save(result("s1", [-40, -12, -9]))
        self.synced(audio_fingerprint("flac", 44100, 16, 2, 325.16))
        self.assertEqual(self.store.pending(), [])
        self.synced(audio_fingerprint("flac", 48000, 24, 2, 325.16))
        self.assertEqual([job[0] for job in self.store.pending()], ["s1"])


class ShortFileTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Store(Path(folder.name) / "sonic.db")
        self.store.sync([replace(track(name), duration=200.0) for name in ("whole", "cut", "near", "waiting")])
        for name, heard in (("whole", 200.0), ("cut", 30.0), ("near", 196.0)):
            self.store.save({**result(name, [-40, -12]), "duration": heard})

    def test_only_audio_ending_well_before_its_length_is_listed(self):
        self.assertEqual([(row[0], row[5], row[6]) for row in self.store.short()], [("cut", 200.0, 30.0)])

    def test_the_library_length_survives_the_analysis_and_beats_use_the_heard_one(self):
        self.store.sync([replace(track(name), duration=200.0) for name in ("whole", "cut", "near", "waiting")])
        self.assertEqual(len(self.store.short()), 1)
        self.assertEqual(self.store.rhythm("cut")[6], 30.0)


class ErrorRetryTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Store(Path(folder.name) / "sonic.db")
        self.store.sync([track("failed")])
        self.store.save({"id": "failed", "error": "crashed the analyser"})

    def test_an_error_is_not_retried_under_the_same_version(self):
        self.assertEqual(self.store.pending(), [])

    def test_an_error_from_an_older_version_is_retried(self):
        self.store._db.execute("update tracks set version = ? where id = 'failed'", (ANALYSIS_VERSION - 1,))
        self.assertEqual([job[0] for job in self.store.pending()], ["failed"])



class BandwidthTests(unittest.TestCase):
    """The spectrum check: kept from a new analysis's document, checked once for the older
    ones, and served only when it said something."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.store = Store(Path(folder.name) / "sonic.db")
        self.store.sync([track("old"), track("new"), track("waiting")])
        self.store.save({**result("old", [-40, -12]), "analysis": b"doc"})
        self.store.save({**result("new", [-40, -12]), "analysis": b"doc", "bandwidth": '{"reach":{"kind":"full"}}'})

    def test_only_analysed_tracks_without_a_check_are_listed(self):
        self.assertEqual(self.store.bandwidth_missing(10), [("old", "/music/old.flac")])
        self.store.set_bandwidth([('{"reach":null}', "old")])
        self.assertEqual(self.store.bandwidth_missing(10), [])
        self.assertEqual(self.store.bandwidth("new"), '{"reach":{"kind":"full"}}')

    def test_the_workers_lines_become_rows(self):
        from sonic.service import bandwidth_rows

        rows = bandwidth_rows('{"id":"a","bandwidth":{"reach":{"kind":"lossySource","cutoff_hz":16000.0}}}\n'
                              '{"id":"b","error":"unreadable"}\nnot json\n{"error":"unreadable job"}\n')
        self.assertEqual(rows, [('{"reach":{"kind":"lossySource","cutoff_hz":16000.0}}', "a"),
                                ('{"error":"unreadable"}', "b")])


WORKER = """#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    job = json.loads(line)
    if job["id"] == "silent":
        continue
    if job["id"] == "broken":
        print(json.dumps({"id": "broken", "error": "could not read it"}))
        continue
    beats = {"beats": [0.5], "downbeats": []}
    print(json.dumps({"id": job["id"], "endBeats": {"start": beats, "end": beats}}))
"""


class EndBeatTests(unittest.TestCase):
    def setUp(self):
        from types import SimpleNamespace

        from sonic.service import Service

        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.store = Store(self.folder / "sonic.db")
        tracks = [replace(track(name), plays=plays, fingerprint="audio:1")
                  for name, plays in (("rare", 1), ("loved", 90), ("broken", 5), ("silent", 4), ("waiting", 99))]
        self.store.sync(tracks)
        for name in ("rare", "loved", "broken", "silent"):
            self.store.save(result(name, [-40, -12]))
        worker = self.folder / "worker"
        worker.write_text(WORKER)
        worker.chmod(0o755)
        self.network = self.folder / "network.onnx"
        self.network.write_bytes(b"")
        self.service = SimpleNamespace(
            store=self.store, _wake=threading.Event(),
            config=SimpleNamespace(analyser=worker, beat_network=self.network, workers=2))
        self.service._ask_worker = lambda rows, *arguments: Service._ask_worker(self.service, rows, *arguments)
        self.find = lambda: Service.find_end_beats(self.service)

    def missing(self):
        return [track_id for track_id, _ in self.store.end_beats_missing(10)]

    def test_the_most_played_analysed_tracks_go_first(self):
        self.assertEqual(self.missing(), ["loved", "broken", "silent", "rare"])

    def test_every_track_is_asked_about_once_whatever_the_worker_says(self):
        self.find()
        self.assertEqual(self.missing(), [])
        stored = {name: self.store.rhythm(name)[8] for name in ("loved", "broken", "silent")}
        self.assertEqual(stored["loved"], '{"start":{"beats":[0.5],"downbeats":[]},"end":{"beats":[0.5],"downbeats":[]}}')
        self.assertEqual(stored["broken"], '{"error":"could not read it"}')
        self.assertIn("no answer", stored["silent"])

    def test_a_changed_file_is_asked_about_again(self):
        self.find()
        self.store.sync([replace(track("loved"), fingerprint="audio:2")])
        self.store.save(result("loved", [-40, -12]))
        self.assertEqual(self.missing(), ["loved"])

    def test_a_nudge_stops_it_for_new_music(self):
        self.service._wake.set()
        self.find()
        self.assertEqual(len(self.missing()), 4)

    def test_without_the_network_or_with_a_worker_that_fails_nothing_is_marked(self):
        with self.assertLogs("sonic", level="WARNING"):
            self.service.config.analyser = self.folder / "missing"
            self.find()
            self.network.unlink()
            self.find()
        self.assertEqual(len(self.missing()), 4)
