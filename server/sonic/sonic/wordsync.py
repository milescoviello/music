"""When each word of a song's lyrics is sung, for lyrics that light up word by word.

LRCLIB has it for many songs (`hasWordSync`): a YAML "lyrics file" with each line's words
and when each starts. Asked once per song, taken only for a recording within a few seconds
of the file's length, as `lrclib` takes lyrics, and kept in `data/word-timings.db` -- a song
it has none for is asked about again after a month. Nothing is written into the music:
the apps line these words up against the lyrics they show, which stay the files' own, so a
timing fixed by hand is kept (`WordTiming.align`, in the apps).

Words timed by hand in the apps are kept apart (`manual`), each line marked `"source":
"manual"`, and answered before LRCLIB's: what someone timed by ear wins over what was found.
"""

from __future__ import annotations

import json
import sqlite3
import threading
import time
from pathlib import Path

from . import lrclib

RETRY_AFTER = 30 * 86_400


def parse(lyricsfile: str) -> list[dict] | None:
    """LRCLIB's YAML as `[{start, end, text, words: [{start, text}]}]`, or None."""
    import yaml

    try:
        document = yaml.safe_load(lyricsfile)
    except yaml.YAMLError:
        return None
    lines = []
    for line in (document or {}).get("lines") or []:
        words = [
            {"start": int(word["start_ms"]), "text": str(word.get("text", ""))}
            for word in line.get("words") or [] if isinstance(word, dict) and "start_ms" in word
        ]
        if not words or "start_ms" not in line:
            continue
        lines.append({
            "start": int(line["start_ms"]),
            "end": int(line.get("end_ms") or words[-1]["start"]),
            "text": str(line.get("text", "")),
            "words": words,
        })
    return lines or None


class WordTimings:
    def __init__(self, path: Path, ask=None, clock=time.time):
        self.path = path
        self._ask = ask or (lambda query: lrclib._ask("search", query, lrclib.urllib.request.urlopen))
        self._clock = clock
        self._lock = threading.Lock()
        with self._db() as db:
            db.execute("create table if not exists words (id text primary key, at real not null, lines text)")
            db.execute("create table if not exists manual (id text primary key, at real not null, lines text not null)")

    def _db(self) -> sqlite3.Connection:
        return sqlite3.connect(self.path, timeout=10)

    def save_manual(self, track_id: str, lines: list[dict]) -> None:
        """Words timed by hand, each line marked so, in place of any timed by hand before."""
        marked = [{**line, "source": "manual"} for line in lines]
        with self._lock, self._db() as db:
            db.execute("insert or replace into manual (id, at, lines) values (?, ?, ?)",
                       (track_id, self._clock(), json.dumps(marked, ensure_ascii=False)))

    def answer(self, track_id: str, title: str, artist: str, duration: float) -> list[dict] | None:
        with self._db() as db:
            manual = db.execute("select lines from manual where id = ?", (track_id,)).fetchone()
            row = db.execute("select at, lines from words where id = ?", (track_id,)).fetchone()
        if manual:
            return json.loads(manual[0])
        if row and (row[1] is not None or self._clock() - row[0] < RETRY_AFTER):
            return json.loads(row[1]) if row[1] else None
        lines = self._find(title, artist, duration)
        with self._lock, self._db() as db:
            db.execute("insert or replace into words (id, at, lines) values (?, ?, ?)",
                       (track_id, self._clock(), json.dumps(lines, ensure_ascii=False) if lines else None))
        return lines

    def _find(self, title: str, artist: str, duration: float) -> list[dict] | None:
        for name in dict.fromkeys([title, lrclib.clean(title)]):
            found = self._ask({"track_name": name, "artist_name": artist})
            near = [item for item in (found if isinstance(found, list) else [])
                    if isinstance(item, dict) and item.get("hasWordSync") and item.get("lyricsfile")
                    and (not duration or abs((item.get("duration") or 0) - duration) <= lrclib.TOLERANCE)]
            near.sort(key=lambda item: abs((item.get("duration") or duration) - duration))
            for item in near:
                lines = parse(item["lyricsfile"])
                if lines:
                    return lines
        return None


def checked(lines) -> list[dict]:
    """Lines of words timed by hand as the apps send them, each time a whole number of
    milliseconds and every word within its song; raises `lyricsfile.Refused` otherwise."""
    from .lyricsfile import Refused

    def time(value) -> int:
        if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value <= 24 * 3_600_000:
            raise Refused(400, "times must be whole milliseconds")
        return value

    if not isinstance(lines, list) or not 0 < len(lines) <= 2000:
        raise Refused(400, "lines must be a list of up to 2000 lines")
    kept = []
    for line in lines:
        if not isinstance(line, dict) or not isinstance(line.get("text"), str) or not isinstance(line.get("words"), list):
            raise Refused(400, "each line needs text and words")
        words = []
        for word in line["words"]:
            if not isinstance(word, dict) or not isinstance(word.get("text"), str):
                raise Refused(400, "each word needs text and a start")
            entry = {"start": time(word.get("start")), "text": word["text"]}
            if word.get("end") is not None:
                entry["end"] = time(word["end"])
            words.append(entry)
        if not words:
            continue
        kept.append({"start": time(line.get("start")), "end": time(line.get("end")), "text": line["text"],
                     "words": words})
    if not kept:
        raise Refused(400, "no timed words")
    return kept

