import json
import os
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from sonic.service import Service
from sonic.spectrogram import Spectrograms

# A stand-in for `music-analyse detail FILE`: a picture for any file but "unreadable.flac",
# and a line in `calls` each time it runs.
FAKE_WORKER = """#!{python}
import json, sys
with open({calls!r}, "a") as calls:
    calls.write(sys.argv[2] + "\\n")
if sys.argv[1] != "detail" or sys.argv[2].endswith("unreadable.flac"):
    print("could not read it", file=sys.stderr)
    sys.exit(1)
print(json.dumps({{"bands": 192, "rate": 24.0, "lowHz": 30.0, "highHz": 16000.0,
                  "floorDb": -90.0, "ceilingDb": 0.0, "data": "AAAA" * 64}}))
"""


class DetailedSpectrograms(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        root = Path(self.dir.name)
        self.calls = root / "calls"
        worker = root / "music-analyse"
        worker.write_text(FAKE_WORKER.format(python=sys.executable, calls=str(self.calls)))
        worker.chmod(worker.stat().st_mode | stat.S_IEXEC)
        self.folder = root / "spectrograms"
        self.pictures = Spectrograms(self.folder, worker)

    def tearDown(self):
        self.dir.cleanup()

    def runs(self) -> list[str]:
        return self.calls.read_text().split() if self.calls.exists() else []

    def test_a_picture_is_made_once_and_then_kept(self):
        first = self.pictures.detail("song-a", "/music/a.flac")
        self.assertEqual(first["bands"], 192)
        self.assertEqual(self.pictures.detail("song-a", "/music/a.flac"), first)
        self.assertEqual(self.runs(), ["/music/a.flac"])

    def test_a_file_the_worker_cannot_read_has_no_picture(self):
        self.assertIsNone(self.pictures.detail("song-b", "/music/unreadable.flac"))
        self.assertEqual(list(self.folder.glob("*")) if self.folder.exists() else [], [])

    def test_the_pictures_read_longest_ago_go_once_they_pass_the_space_kept(self):
        self.pictures.detail("song-a", "/music/a.flac")
        size = next(self.folder.glob("*.json.z")).stat().st_size
        self.pictures.keep_bytes = size * 2
        self.pictures.detail("song-b", "/music/b.flac")
        for age, track_id in ((600, "song-a"), (300, "song-b")):
            file = self.pictures._file(track_id)
            os.utime(file, (file.stat().st_atime - age, file.stat().st_mtime - age))
        self.pictures.detail("song-c", "/music/c.flac")
        self.assertFalse(self.pictures._file("song-a").exists())
        self.assertTrue(self.pictures._file("song-b").exists())
        self.assertTrue(self.pictures._file("song-c").exists())

    def test_the_served_document_carries_the_detail_only_when_asked(self):
        coarse = {"bands": 48, "rate": 4.0}
        fake = SimpleNamespace(
            analysis=lambda track_id: {"spectrogram": dict(coarse)},
            store=SimpleNamespace(path=lambda track_id: "/music/a.flac", loudness_average=lambda: -10.0,
                                  copies=lambda track_id: []),
            spectrograms=self.pictures, _loudness=None, bandwidth=lambda track_id: None,
        )
        self.assertEqual(Service.served_analysis(fake, "song-a")["spectrogram"], coarse)
        self.assertEqual(Service.served_analysis(fake, "song-a", detail=True)["spectrogram"]["bands"], 192)
        fake.store.path = lambda track_id: "/music/unreadable.flac"
        self.assertEqual(Service.served_analysis(fake, "song-z", detail=True)["spectrogram"], coarse)


if __name__ == "__main__":
    unittest.main()
