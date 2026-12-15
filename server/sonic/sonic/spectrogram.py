"""The spectrogram in detail (`music-analyse detail`): made when a player asks for a track's
analysis with `detail=1`, and kept, compressed, under `spectrograms/` until the space set
aside for them is full, the one read longest ago going first."""

from __future__ import annotations

import hashlib
import json
import logging
import os
import subprocess
import threading
import zlib
from pathlib import Path

log = logging.getLogger(__name__)

# Bumped when the worker's picture changes, so the kept ones are made again.
DETAIL_VERSION = 2
KEEP_BYTES = 3 << 30
MAKING_AT_ONCE = 2
SUFFIX = ".json.z"


class Spectrograms:
    def __init__(self, folder: Path, analyser: Path, keep_bytes: int = KEEP_BYTES):
        self.folder = folder
        self.analyser = analyser
        self.keep_bytes = keep_bytes
        self._making = threading.Semaphore(MAKING_AT_ONCE)
        self._trimming = threading.Lock()

    def _file(self, track_id: str) -> Path:
        name = hashlib.sha256(track_id.encode()).hexdigest()[:32]
        return self.folder / f"{name}-v{DETAIL_VERSION}{SUFFIX}"

    def detail(self, track_id: str, path: str) -> dict | None:
        """The track's picture, kept or made now; None, with the reason logged, when the
        worker cannot make one."""
        file = self._file(track_id)
        try:
            picture = json.loads(zlib.decompress(file.read_bytes()))
            os.utime(file)
            return picture
        except FileNotFoundError:
            pass
        except (OSError, zlib.error, ValueError) as error:
            log.warning("the kept spectrogram of %s would not read (%s): making it again", track_id, error)
        with self._making:
            try:
                done = subprocess.run([str(self.analyser), "detail", path], capture_output=True, text=True,
                                      timeout=600)
            except (OSError, subprocess.SubprocessError) as error:
                log.warning("no detailed spectrogram for %s: %s", track_id, error)
                return None
        if done.returncode != 0:
            log.warning("no detailed spectrogram for %s: %s", track_id, done.stderr.strip())
            return None
        try:
            picture = json.loads(done.stdout)
        except ValueError as error:
            log.warning("the worker's spectrogram of %s would not read: %s", track_id, error)
            return None
        self.folder.mkdir(parents=True, exist_ok=True)
        partial = file.with_name(file.name + ".part")
        partial.write_bytes(zlib.compress(done.stdout.encode(), 6))
        os.replace(partial, file)
        self._trim()
        return picture

    def _trim(self) -> None:
        """The pictures read longest ago, gone until the rest fit in the space set aside."""
        with self._trimming:
            kept = []
            for file in self.folder.glob(f"*{SUFFIX}"):
                try:
                    status = file.stat()
                except FileNotFoundError:
                    continue
                kept.append((status.st_mtime, status.st_size, file))
            total = sum(size for _, size, _ in kept)
            for _, size, file in sorted(kept, key=lambda entry: entry[0]):
                if total <= self.keep_bytes:
                    break
                file.unlink(missing_ok=True)
                total -= size
