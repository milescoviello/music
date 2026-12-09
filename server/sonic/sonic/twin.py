"""Your Audio Twin and your Wrapped Party, from ListenBrainz: the listeners whose year sounds most
like yours (asked for 12-02: as much of Spotify's 2026 Wrapped as can be had).

Spotify matches everyone against everyone; ListenBrainz publishes less, so the pool is the top
listeners of your top artists for the year (`/1/stats/artist/<mbid>/listeners`, nine an artist,
by way of `standing`). Each of them is compared with you by their own top artists for the same
year (`/1/stats/user/<name>/artists`): the cosine of the two sets of shares, so a listener who
plays what you play, in about the same proportions, comes closest. Listeners who loop one artist
all day, or log more than anyone could hear, are left out.

The closest is the twin, and with it a song from their year's top songs (`/recordings`) you have
never played: one in the library first, so it can be played there and then; else one by an
artist you know. The next closest make up the party. Names are never handed on: the apps show
each listener by the artist they play most.

A year is ListenBrainz's `this_year` or `year` (the last one), as far back as it keeps; an older
Wrapped has no twin. Each listener's numbers are kept a week, in `twins.json`, and the last answer
for each year with them: it is handed back at once, and worked out again behind it when it is a
day old or your top artists have moved, for next time. Keyed by the artists themselves, every
shift in them meant half a minute of waiting on the pages.
"""
from __future__ import annotations

import json
import math
import sqlite3
import threading
import time
import urllib.error
import urllib.parse
from pathlib import Path

from .imports import key
from .standing import API, Standing, fetch_json

#: Your top artists whose top listeners make up the pool, and how many of the pool are compared.
POOL_ARTISTS = 25
CANDIDATES = 24
#: You and the party: Spotify's is up to ten; five guests keep it readable.
PARTY = 5
#: A year past these is not one person listening: about seven hours a day, every day, or one
#: artist for over half of it.
MOST_LISTENS = 60_000
MOST_ONE_ARTIST = 0.5
FEWEST_ARTISTS = 20
ANSWER_AGE = 86400
USER_AGE = 7 * 86400
WEEKDAYS = ("Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday")


def span_for(year: int, now: float | None = None) -> str | None:
    """ListenBrainz's name for `year`, or None when it keeps no numbers for it."""
    this_year = time.localtime(now if now is not None else time.time()).tm_year
    return "this_year" if year == this_year else "year" if year == this_year - 1 else None


def shares(artists: list[tuple[str, int]]) -> dict[str, float]:
    """Each artist's share of the plays, by `key`; spellings of one artist add up."""
    total = sum(max(plays, 0) for _, plays in artists) or 1
    out: dict[str, float] = {}
    for name, plays in artists:
        if plays > 0 and key(name):
            out[key(name)] = out.get(key(name), 0) + plays / total
    return out


def cosine(mine: dict[str, float], theirs: dict[str, float]) -> float:
    dot = sum(value * theirs[name] for name, value in mine.items() if name in theirs)
    size = math.sqrt(sum(v * v for v in mine.values())) * math.sqrt(sum(v * v for v in theirs.values()))
    return dot / size if size else 0.0


def merged(artists: list[tuple[str, int]]) -> list[tuple[str, int]]:
    """One row an artist, most played first: ListenBrainz can list one name twice (two
    MusicBrainz artists, or two spellings)."""
    totals: dict[str, list] = {}
    for name, plays in artists:
        row = totals.setdefault(key(name) or name, [name, 0])
        row[1] += plays
    return sorted(((name, plays) for name, plays in totals.values()), key=lambda row: -row[1])


def plausible(artists: list[tuple[str, int]], artist_count: int) -> bool:
    """One person's year, not a looping player or a scrobbling script."""
    total = sum(plays for _, plays in artists)
    top = max((plays for _, plays in artists), default=0)
    return 0 < total <= MOST_LISTENS and top <= total * MOST_ONE_ARTIST and artist_count >= FEWEST_ARTISTS


def aliases(tops: list[str]) -> list[str]:
    """"The <artist> fan", for each listener by their top artist; a second fan of the same one is
    told apart by a number."""
    seen: dict[str, int] = {}
    out = []
    for top in tops:
        seen[top] = seen.get(top, 0) + 1
        out.append(f"The {top} fan" if seen[top] == 1 else f"The other {top} fan" if seen[top] == 2 else f"{top} fan {seen[top]}")
    return out


def favourite_weekday(activity: dict) -> str | None:
    """The day with the most listens, from `/daily-activity` (ListenBrainz's own day, in UTC)."""
    totals = {day: sum(int(hour.get("listen_count") or 0) for hour in hours or [] if isinstance(hour, dict))
              for day, hours in (activity or {}).items() if day in WEEKDAYS}
    best = max(totals.items(), key=lambda item: (item[1], -WEEKDAYS.index(item[0])), default=None)
    return best[0] if best and best[1] > 0 else None


class Twins:
    def __init__(self, data_dir: Path, navidrome_db: str, standing: Standing, fetch=fetch_json, pause: float = 0.4,
                 later=None):
        self.path = Path(data_dir) / "twins.json"
        self.navidrome_db = navidrome_db
        self.standing = standing
        self.fetch = fetch
        self.pause = pause
        #: Runs an answer's refresh away from the request: on a thread of its own, or as told.
        self.later = later or (lambda work: threading.Thread(target=work, daemon=True).start())
        self.refreshing: set[str] = set()
        self.lock = threading.Lock()
        #: Held while an answer is worked out, which writes the cache; a read never waits on it.
        self.working = threading.Lock()
        try:
            self.cache = json.loads(self.path.read_text())
        except (OSError, ValueError):
            self.cache = {}
        # Answers kept under their artists before: the newest of each year's is the one kept now,
        # to be handed back and redone.
        this_year = time.localtime().tm_year
        for slot, kept in sorted(((slot, kept) for slot, kept in self.cache.items() if slot.startswith("answer:")),
                                 key=lambda item: item[1].get("at", 0)):
            span = slot.split(":")[1]
            self.cache[f"latest:{this_year if span == 'this_year' else this_year - 1}:{span}"] = dict(kept, names=None)
            del self.cache[slot]

    def answer(self, year: int, artists, now: float | None = None) -> dict:
        """`artists`: the year's top artists, `[{"name", "plays"}]`, most played first."""
        span = span_for(year, now)
        mine = [(str(a.get("name") or ""), int(a.get("plays") or 0)) for a in (artists or [])[:100]
                if isinstance(a, dict) and a.get("name")]
        if span is None or not mine:
            return {"range": span, "twin": None, "party": []}
        slot = f"latest:{year}:{span}"
        names = [name for name, _ in mine[:30]]
        cached = self.cache.get(slot)
        if cached is None:
            return self._refresh(slot, span, mine, names)
        if not self._current(cached, names):
            self._refresh_later(slot, span, mine, names)
        return cached["answer"]

    @staticmethod
    def _current(kept: dict, names: list[str]) -> bool:
        return time.time() - kept["at"] < ANSWER_AGE and kept.get("names") == names

    def _refresh(self, slot: str, span: str, mine: list[tuple[str, int]], names: list[str]) -> dict:
        with self.working:
            # Worked out while this one waited its turn.
            kept = self.cache.get(slot)
            if kept and self._current(kept, names):
                return kept["answer"]
            answer = self._work(span, mine)
            self.cache[slot] = {"at": time.time(), "names": names, "answer": answer}
            self._save()
            return answer

    def _refresh_later(self, slot: str, span: str, mine: list[tuple[str, int]], names: list[str]):
        """The answer worked out again for next time, once at a time; the kept one stays if it fails."""
        with self.lock:
            if slot in self.refreshing:
                return
            self.refreshing.add(slot)

        def work():
            try:
                self._refresh(slot, span, mine, names)
            except Exception:                               # noqa: BLE001 - the kept answer stands
                pass
            finally:
                with self.lock:
                    self.refreshing.discard(slot)

        self.later(work)

    def _work(self, span: str, mine: list[tuple[str, int]]) -> dict:
        pool: dict[str, int] = {}
        for name, _ in mine[:POOL_ARTISTS]:
            mbid = self.standing.mbid(name)
            stats = self.standing.stats(mbid, span) if mbid else None
            for row in (stats or {}).get("listeners") or []:
                user = row.get("user_name") if isinstance(row, dict) else None
                if user:
                    pool[user] = pool.get(user, 0) + 1
        self.standing.save()
        me = shares(mine)
        scored = []
        for user in sorted(pool, key=lambda u: (-pool[u], u))[:CANDIDATES]:
            theirs = self._user(user, "artists", span, "&count=100")
            rows = merged([(str(a.get("artist_name") or ""), int(a.get("listen_count") or 0))
                           for a in (theirs or {}).get("artists") or [] if isinstance(a, dict)])
            if not plausible(rows, int((theirs or {}).get("total_artist_count") or 0)):
                continue
            scored.append((cosine(me, shares(rows)), user, rows, int(theirs.get("total_artist_count") or 0)))
        scored.sort(key=lambda item: (-item[0], item[1]))
        if not scored:
            return {"range": span, "twin": None, "party": []}

        names = aliases([rows[0][0] if rows else "music" for _, _, rows, _ in scored[:PARTY]])
        mine_by_key = {key(name): name for name, _ in mine}
        party = []
        for (similarity, _, rows, artist_count), alias in zip(scored[:PARTY], names):
            total = sum(plays for _, plays in rows)
            shared = sorted(((name, plays) for name, plays in rows if key(name) in me),
                            key=lambda item: -min(me[key(item[0])], item[1] / total))
            party.append({
                "alias": alias, "similarity": round(similarity, 3), "listens": total, "artists": artist_count,
                "topArtist": rows[0][0], "topShare": round(rows[0][1] / total, 3),
                # Under your own spelling of each, for setting beside your plays.
                "shared": [{"name": mine_by_key[key(name)], "listens": plays} for name, plays in shared[:12]],
            })

        _, user, rows, _ = scored[0]
        twin = dict(party[0])
        twin["gift"] = self._gift(user, span, {key(name) for name, _ in mine})
        twin["weekday"] = favourite_weekday((self._user(user, "daily-activity", span) or {}).get("daily_activity"))
        try:
            counted = self.fetch(f"{API}/user/{urllib.parse.quote(user)}/listen-count")
            twin["allTime"] = int(((counted or {}).get("payload") or {}).get("count") or 0) or None
        except Exception:                                   # noqa: BLE001 - only a figure on the page
            twin["allTime"] = None
        return {"range": span, "twin": twin, "party": party}

    def _gift(self, user: str, span: str, known_artists: set[str]) -> dict | None:
        """A song from the twin's top songs you have never played: in the library first, then by
        an artist you know, then any."""
        payload = self._user(user, "recordings", span, "&count=100") or {}
        songs = [(str(r.get("artist_name") or ""), str(r.get("track_name") or ""))
                 for r in payload.get("recordings") or [] if isinstance(r, dict) and r.get("track_name")]
        if not songs:
            return None
        library = self._library(songs)
        unplayed = [(artist, title, found) for artist, title in songs
                    for found in [library.get((key(artist), key(title)))] if not (found and found["plays"] > 0)]
        for artist, title, found in unplayed:
            if found:
                return {"title": found["title"], "artist": found["artist"], "songID": found["id"],
                        "coverArt": found["coverArt"], "inLibrary": True}
        for artist, title, _ in unplayed:
            if key(artist) in known_artists:
                return {"title": title, "artist": artist, "inLibrary": False}
        if not unplayed:
            return None
        return {"title": unplayed[0][1], "artist": unplayed[0][0], "inLibrary": False}

    def _library(self, songs: list[tuple[str, str]]) -> dict[tuple[str, str], dict]:
        """The library's copies of `songs`, by (artist, title) key, with your play count."""
        wanted = {(key(artist), key(title)) for artist, title in songs}
        titles = {title.lower() for _, title in songs}
        found: dict[tuple[str, str], dict] = {}
        try:
            connection = sqlite3.connect(f"file:{self.navidrome_db}?mode=ro", uri=True)
        except sqlite3.Error:
            return found
        try:
            marks = ",".join("?" * len(titles))
            rows = connection.execute(
                f"""select m.id, m.title, m.artist, m.album_id, coalesce(sum(a.play_count), 0)
                    from media_file m left join annotation a on a.item_id = m.id and a.item_type = 'media_file'
                    where lower(m.title) in ({marks}) and coalesce(m.missing, 0) = 0
                    group by m.id""", sorted(titles)).fetchall()
        except sqlite3.Error:
            rows = []
        finally:
            connection.close()
        for song_id, title, artist, album_id, plays in rows:
            slot = (key(artist or ""), key(title or ""))
            if slot not in wanted:
                continue
            known = found.get(slot)
            # Copies in the two libraries are one song: played if either was.
            if known:
                known["plays"] += int(plays or 0)
                continue
            found[slot] = {"id": song_id, "title": title, "artist": artist, "plays": int(plays or 0),
                           "coverArt": f"al-{album_id}" if album_id else None}
        return found

    def _user(self, user: str, what: str, span: str, extra: str = "", retried: bool = False) -> dict | None:
        """One of a listener's year's statistics, kept a week."""
        slot = f"user:{what}:{span}:{user}"
        cached = self.cache.get(slot)
        if cached and time.time() - cached["at"] < USER_AGE:
            return cached["payload"]
        time.sleep(self.pause)                              # ListenBrainz allows about 30 calls in 10 s
        try:
            payload = (self.fetch(f"{API}/stats/user/{urllib.parse.quote(user)}/{what}?range={span}{extra}") or {}).get("payload")
        except urllib.error.HTTPError as error:
            # 204: no statistics yet for this listener; 429: too fast, so wait it out once.
            if error.code == 429 and not retried:
                time.sleep(10 if self.pause else 0)
                return self._user(user, what, span, extra, retried=True)
            payload = None
        except Exception:                                   # noqa: BLE001 - a listener left out, not an error
            return cached["payload"] if cached else None
        self.cache[slot] = {"at": time.time(), "payload": payload}
        return payload

    def _save(self):
        try:
            temporary = self.path.with_suffix(".tmp")
            temporary.write_text(json.dumps(self.cache))
            temporary.replace(self.path)
        except OSError:
            pass
