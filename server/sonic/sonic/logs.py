"""Logs the app sends for fixing a bug: each report kept as a text file in `data/logs`,
where they can be read on this host without going through the phone.

The one thing the service accepts a write for. It stays bounded whoever sends it: a report
is at most `LIMIT` bytes and only the newest `KEEP` are kept, so the folder can never grow
past about `LIMIT * KEEP`.

Beside them, what every app sends by itself every 15 minutes (`AutoLogs`): whatever it logged
since the last time, appended to one file a day for each device, in `data/logs/auto/<device>/`.
Those are kept `AUTO_DAYS` days and `AUTO_BYTES` in all, oldest days first."""

from __future__ import annotations

import os
import re
import secrets
from datetime import datetime, timezone
from pathlib import Path

LIMIT = 1_000_000
KEEP = 100
AUTO_DAYS = 30
AUTO_BYTES = 1_000_000_000


def source_name(raw: str | None) -> str:
    """What the app says it is ("ios", "linux-desktop"), reduced to something that is safe
    in a file name."""
    cleaned = re.sub(r"[^a-z0-9-]+", "-", (raw or "").lower()).strip("-")
    return cleaned[:32] or "app"


class LogBox:
    def __init__(self, directory: Path, keep: int = KEEP):
        self.directory = directory
        self.keep = keep

    def save(self, text: str, source: str | None = None, now: datetime | None = None) -> str:
        """Writes one report and returns its file name. Written beside, then moved into
        place, so a reader never sees half of one."""
        self.directory.mkdir(parents=True, exist_ok=True)
        stamp = (now or datetime.now(timezone.utc)).strftime("%Y%m%d-%H%M%SZ")
        name = f"{stamp}-{source_name(source)}-{secrets.token_hex(3)}.txt"
        partial = self.directory / f".{name}.part"
        partial.write_text(text, encoding="utf-8")
        os.replace(partial, self.directory / name)
        self.prune()
        return name

    def prune(self) -> None:
        # Names start with the time, so sorting them is sorting by when they came in.
        reports = sorted(path for path in self.directory.glob("*.txt"))
        for old in reports[:-self.keep] if len(reports) > self.keep else []:
            old.unlink(missing_ok=True)


class AutoLogs:
    """The logs the apps send by themselves, one file a day for each device, appended to."""

    def __init__(self, directory: Path, days: int = AUTO_DAYS, most: int = AUTO_BYTES):
        self.directory = directory
        self.days = days
        self.most = most

    def append(self, text: str, source: str | None = None, now: datetime | None = None) -> str:
        """Adds a piece to today's file for `source` and returns that file's path under the
        folder, as `<device>/<date>.log`."""
        folder = self.directory / source_name(source)
        folder.mkdir(parents=True, exist_ok=True)
        day = (now or datetime.now().astimezone()).strftime("%Y-%m-%d")
        path = folder / f"{day}.log"
        with open(path, "a", encoding="utf-8") as file:
            file.write(text if text.endswith("\n") else text + "\n")
        self.prune()
        return f"{folder.name}/{path.name}"

    def prune(self) -> None:
        # Day files named by their date: sorting the names sorts each device's days.
        files = sorted(self.directory.glob("*/*.log"), key=lambda path: path.name)
        days = sorted({path.name for path in files})
        stale = set(days[:-self.days]) if len(days) > self.days else set()
        kept = []
        for path in files:
            if path.name in stale:
                path.unlink(missing_ok=True)
            else:
                kept.append(path)
        total = sum(path.stat().st_size for path in kept)
        for path in kept:
            if total <= self.most:
                break
            total -= path.stat().st_size
            path.unlink(missing_ok=True)
