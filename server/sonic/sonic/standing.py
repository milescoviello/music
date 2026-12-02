"""Where you stand among an artist's listeners, from ListenBrainz's own numbers.

ListenBrainz publishes, for each artist (by MusicBrainz id), how many of its users have ever
played them, how many plays that comes to, and its top listeners with their counts
(`/1/stats/artist/<mbid>/listeners`). From those:

- `times`: your plays over the average listener's (all their plays over all their listeners).
  Exact, from their numbers.
- `topPercent`: what share of their listeners have played the artist more than you have. When
  you have more plays than one of the listed top listeners, it is exact: your rank among them
  over all the listeners. Otherwise it is an ESTIMATE (`exact` false): plays per listener taken
  as log-normal (a few listeners with very many plays, most with few), fitted through the
  average and the lowest listed top listener.

The artist's id: Navidrome's, when its tags carried one, or else one of the artist's songs'
recording id looked up in ListenBrainz's metadata. Ids are kept a month and the numbers a
week, in `standing.json`.

All time by default, as Stats asks; Wrapped asks for one year (`RANGES`): this one, or the one
before, which is as far back as ListenBrainz keeps a year's numbers. The top listeners' names
are kept with their counts for `twin`, and never handed on.
"""
from __future__ import annotations

import json
import math
import sqlite3
import time
import urllib.parse
import urllib.request
from pathlib import Path
from statistics import NormalDist

from .catalog import USER_AGENT
from .imports import key

API = "https://api.listenbrainz.org/1"
STATS_AGE = 7 * 86400
ID_AGE = 30 * 86400
MOST = 8
#: ListenBrainz's names for the spans it counts: everything, this calendar year, and the last.
RANGES = ("all_time", "this_year", "year")


def fetch_json(url: str):
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "application/json"})
    with urllib.request.urlopen(request, timeout=12) as answer:
        return json.load(answer)


def place(plays: int, stats: dict) -> dict:
    """Your standing from one artist's listener numbers (see the module's note)."""
    users = int(stats.get("total_user_count") or 0)
    total = int(stats.get("total_listen_count") or 0)
    if users <= 0 or total <= 0 or plays <= 0:
        return {}
    mean = total / users
    out = {"listeners": users, "averagePlays": round(mean, 1), "times": round(plays / mean, 1)}
    top = sorted((int(row.get("listen_count") or 0) for row in stats.get("listeners") or []
                  if isinstance(row, dict)), reverse=True)
    top = [count for count in top if count > 0]
    if top and plays >= top[-1]:
        rank = sum(1 for count in top if count > plays) + 1
        out.update(rank=rank, topPercent=rank / users * 100, exact=True)
        return out
    if top and len(top) < users:
        # log-normal through the mean and the k-th listener: P(X >= c_k) = (k - 1/2) / users
        k, lowest = len(top), top[-1]
        z = NormalDist().inv_cdf(1 - (k - 0.5) / users)
        gap = z * z - 2 * (math.log(lowest) - math.log(mean))
        if gap >= 0:
            sigma = z - math.sqrt(gap)                  # the other root puts the median near zero plays
            if sigma > 0.05:
                mu = math.log(mean) - sigma * sigma / 2
                share = 1 - NormalDist(mu, sigma).cdf(math.log(plays))
                # never better than just behind the listed top listeners, whom you are behind
                out.update(topPercent=max(share, (k + 1) / users) * 100, exact=False)
    return out


class Standing:
    def __init__(self, data_dir: Path, navidrome_db: str, fetch=fetch_json):
        self.path = Path(data_dir) / "standing.json"
        self.navidrome_db = navidrome_db
        self.fetch = fetch
        try:
            self.cache = json.loads(self.path.read_text())
        except (OSError, ValueError):
            self.cache = {}

    def answer(self, artists, span: str = "all_time") -> list[dict]:
        """`[{"name", "plays"}]` (your top artists, most played first) -> each one's standing,
        among their listeners over `span` (one of `RANGES`)."""
        if span not in RANGES:
            span = "all_time"
        out = []
        for artist in (artists or [])[:MOST]:
            if not isinstance(artist, dict):
                continue
            name, plays = str(artist.get("name") or ""), int(artist.get("plays") or 0)
            row = {"name": name, "plays": plays}
            mbid = self.mbid(name) if name else None
            stats = self.stats(mbid, span) if mbid else None
            if stats:
                row.update(mbid=mbid, **place(plays, stats))
            out.append(row)
        self.save()
        return out

    def stats(self, mbid: str, span: str = "all_time") -> dict | None:
        slot = "stats:" + mbid if span == "all_time" else f"stats:{span}:{mbid}"
        cached = self.cache.get(slot)
        if cached and time.time() - cached["at"] < STATS_AGE and (span == "all_time" or "names" in cached):
            return cached["stats"]
        query = "" if span == "all_time" else f"?range={span}"
        try:
            payload = self.fetch(f"{API}/stats/artist/{urllib.parse.quote(mbid)}/listeners{query}").get("payload") or {}
        except Exception:                                   # noqa: BLE001 - no answer is no standing, not an error
            return cached["stats"] if cached else None
        stats = {"total_user_count": payload.get("total_user_count"), "total_listen_count": payload.get("total_listen_count"),
                 "listeners": [{"listen_count": row.get("listen_count"), "user_name": row.get("user_name")}
                               for row in payload.get("listeners") or [] if isinstance(row, dict)]}
        self.cache[slot] = {"at": time.time(), "stats": stats, "names": True}
        return stats

    def mbid(self, name: str) -> str | None:
        slot = "id:" + key(name)
        cached = self.cache.get(slot)
        if cached and time.time() - cached["at"] < ID_AGE:
            return cached["mbid"]
        found = None
        connection = sqlite3.connect(f"file:{self.navidrome_db}?mode=ro", uri=True)
        try:
            for (value,) in connection.execute(
                    "select mbz_artist_id from artist where name = ? collate nocase and coalesce(mbz_artist_id, '') != ''",
                    (name,)):
                found = value.split(";")[0].strip() or None
                break
            recordings = [] if found else [value for (value,) in connection.execute(
                "select mbz_recording_id from media_file where artist = ? collate nocase"
                " and coalesce(mbz_recording_id, '') != '' limit 3", (name,))]
        finally:
            connection.close()
        if not found and recordings:
            try:
                meta = self.fetch(f"{API}/metadata/recording/?recording_mbids={','.join(recordings)}&inc=artist")
            except Exception:                               # noqa: BLE001
                return cached["mbid"] if cached else None
            credited = [artist for entry in (meta or {}).values() if isinstance(entry, dict)
                        for artist in ((entry.get("artist") or {}).get("artists") or []) if isinstance(artist, dict)]
            wanted = key(name)
            same = [a for a in credited if key(str(a.get("name") or "")) == wanted]
            pick = (same or credited[:1] or [None])[0]
            found = pick.get("artist_mbid") if pick else None
        self.cache[slot] = {"at": time.time(), "mbid": found}
        return found

    def save(self):
        try:
            temporary = self.path.with_suffix(".tmp")
            temporary.write_text(json.dumps(self.cache))
            temporary.replace(self.path)
        except OSError:
            pass
