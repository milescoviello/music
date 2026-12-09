"""Listening history from elsewhere, read into the shared play log.

Two exports are understood, as the zip they arrive in or as the file inside it:

- Google Takeout, YouTube and YouTube Music: `watch-history.json`, or `watch-history.html`, which
  is what Takeout gives unless JSON is asked for. Only what is music is kept: what YouTube Music
  played, on YouTube the auto-made "<artist> - Topic" tracks, and a music video when it is a song
  in the library ("Artist - Title (Official Video)", or the title on the artist's channel).
  Any other video never counts.
- Spotify's data export (Account > Privacy): the extended streaming history
  (`Streaming_History_Audio_*.json`) or the basic one (`StreamingHistory_music_*.json`).
- Apple's data export (privacy.apple.com, Apple Media Services): Apple Music's
  `Apple Music Play Activity.csv`, or failing that `Apple Music - Play History Daily Tracks.csv`.
  The one with a row per listen is preferred; both together would count every play twice.
  The play activity names a song and its album but no longer its artist: that comes from the
  rest of the export (`AppleNames`). Only its PLAY_END rows are listens (a PLAY_START has run
  no time yet, a LYRIC_DISPLAY is the words shown during a play that has its own row). A song
  paused and taken up again where it stopped, or dragged along, is two rows but one listen,
  joined here; and a listen runs at most the song's length (a phone left paused overnight is
  sometimes counted as playing all of it).

Each play is matched to the library by artist and title where it can be, which gives it the
song's id, album, artwork, genre and length. One that is not in the library is kept too,
under its own name: it was still listening. A YouTube play has no length of its own: it ran
until the next thing in the history began, so one followed within 30 s was skipped and is
passed over, and the rest take the library song's length (or a typical song's), cut short
where the next began sooner. Apple's and Spotify's say how long they ran.

The plays go into the taste log under a device of their own ("import-youtube",
"import-apple"), so every app takes them in as it takes the other devices' plays. Each play's
id comes from its source, time and name, so importing the same file twice adds nothing.
"""
from __future__ import annotations

import csv
import html
import io
import json
import os
import re
import sqlite3
import unicodedata
import uuid
import zipfile
from datetime import datetime, timedelta, timezone
from pathlib import Path

NAMESPACE = uuid.UUID("2b1f5d3c-8a47-4e2e-b6a1-5c0d9e7f3a21")
#: A song's length when nothing says it: about the middle of a library's.
TYPICAL_SECONDS = 215
#: Apple counts a listen of any length; a play is one that ran this long, or half the song.
MIN_LISTEN_SECONDS = 30

YOUTUBE_NAME = re.compile(r"watch-history\.(json|html?)$", re.I)
APPLE_ACTIVITY = re.compile(r"Apple Music Play Activity\.csv$", re.I)
APPLE_DAILY = re.compile(r"Play History Daily Tracks\.csv$", re.I)
#: The rest of Apple's export that names artists: the library's songs, and two lists of "Artist - Title".
APPLE_LIBRARY = re.compile(r"Apple Music Library Tracks\.json$", re.I)
APPLE_NAMED = re.compile(r"(Track Play History|Recently Played Tracks)\.csv$", re.I)
SPOTIFY_NAME = re.compile(r"Streaming_?History_?(Audio|music)[^/]*\.json$", re.I)


class Unreadable(ValueError):
    """Nothing in the upload was a history this understands."""


# ── finding the history inside an upload ────────────────────────────────────────────────

def files_in(blob: bytes, name: str = "", depth: int = 0):
    """(name, bytes) for every file in the upload, opening zips inside zips (Apple's export
    nests one), at most three deep."""
    if blob[:4] == b"PK\x03\x04" and depth < 3:
        with zipfile.ZipFile(io.BytesIO(blob)) as archive:
            for info in archive.infolist():
                if info.is_dir() or info.file_size > 1 << 30:
                    continue
                inner = info.filename
                if inner.lower().endswith(".zip") or YOUTUBE_NAME.search(inner) or APPLE_ACTIVITY.search(inner) \
                        or APPLE_DAILY.search(inner) or APPLE_LIBRARY.search(inner) or APPLE_NAMED.search(inner) \
                        or SPOTIFY_NAME.search(inner):
                    yield from files_in(archive.read(info), inner, depth + 1)
        return
    yield name, blob


def read(blob: bytes, name: str = "") -> tuple[str, list[dict], dict]:
    """The plays in an upload: its source ("youtube" or "apple"), the plays, and counts of
    what was read and passed over."""
    youtube, activity, daily, spotify, library, named = [], [], [], [], [], []
    for inner, data in files_in(blob, name):
        if APPLE_LIBRARY.search(inner):
            library.append(data)                            # a list, like YouTube's: tell it apart first
        elif APPLE_NAMED.search(inner):
            named.append(data)
        elif SPOTIFY_NAME.search(inner) or (inner.lower().endswith(".json") and b'"ms_played"' in data[:4096]) \
                or (inner.lower().endswith(".json") and b'"msPlayed"' in data[:4096]):
            spotify.append(data)
        elif YOUTUBE_NAME.search(inner) or (inner.lower().endswith(".json") and data.lstrip()[:1] == b"["):
            youtube.append(data)
        elif inner.lower().endswith((".html", ".htm")) and b"outer-cell" in data[:200000]:
            youtube.append(data)
        elif APPLE_ACTIVITY.search(inner):
            activity.append(data)
        elif APPLE_DAILY.search(inner):
            daily.append(data)
        elif inner.lower().endswith(".csv"):
            head = data[:4096].decode("utf-8-sig", errors="replace")
            if "Play Duration Milliseconds" in head and "Event Start Timestamp" in head:
                activity.append(data)
            elif "Track Description" in head and "Play Count" in head:
                daily.append(data)
    if spotify:
        plays, counts = [], {"read": 0, "tooShort": 0}
        for data in spotify:
            got, seen = spotify_plays(json.loads(data.decode("utf-8-sig")))
            plays += got
            for key in counts:
                counts[key] += seen[key]
        return "spotify", plays, counts
    if youtube:
        plays, counts = [], {"read": 0, "notMusic": 0, "tooShort": 0}
        for data in youtube:
            text = data.decode("utf-8-sig", errors="replace")
            got, seen = youtube_plays(youtube_html(text) if text.lstrip()[:1] == "<" else json.loads(text))
            plays += got
            for key in counts:
                counts[key] += seen[key]
        return "youtube", plays, counts
    if activity:
        names = AppleNames(daily, library, named)
        plays, counts = [], {"read": 0, "notPlays": 0, "joined": 0, "tooShort": 0, "noArtist": 0}
        for data in activity:
            got, seen = apple_activity(data, names)
            plays += got
            for key in counts:
                counts[key] += seen[key]
        return "apple", plays, counts
    if daily:
        plays, counts = [], {"read": 0}
        for data in daily:
            got, seen = apple_daily(data.decode("utf-8-sig", errors="replace"))
            plays += got
            counts["read"] += seen["read"]
        return "apple", plays, counts
    raise Unreadable("no YouTube watch history and no Apple Music play activity in the upload")


# ── YouTube ─────────────────────────────────────────────────────────────────────────────

def youtube_plays(entries) -> tuple[list[dict], dict]:
    plays, seen = [], {"read": 0, "notMusic": 0, "tooShort": 0}
    if not isinstance(entries, list):
        raise Unreadable("watch-history.json is not a list")
    lengths = listen_lengths(entries)
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict):
            continue
        seen["read"] += 1
        title = str(entry.get("title") or "")
        url = str(entry.get("titleUrl") or "")
        channel = ""
        subtitles = entry.get("subtitles") or []
        if subtitles and isinstance(subtitles[0], dict):
            channel = str(subtitles[0].get("name") or "")
        details = " ".join(str(d.get("name", "")) for d in entry.get("details") or [] if isinstance(d, dict))
        is_music = entry.get("header") == "YouTube Music" or "music.youtube.com" in url or channel.endswith(" - Topic")
        if "Google Ads" in details or not (is_music or channel):
            seen["notMusic"] += 1
            continue
        for prefix in ("Watched ", "Listened to "):
            if title.startswith(prefix):
                title = title[len(prefix):]
        at = when(entry.get("time"))
        if not title or title.startswith("http") or at is None:
            seen["notMusic"] += 1
            continue
        ran = lengths.get(index)
        if ran is not None and ran < MIN_LISTEN_SECONDS:
            seen["tooShort"] += 1       # the next began within seconds: skipped
            continue
        artist = re.sub(r"\s*-\s*Topic$", "", channel)
        artist = re.sub(r"VEVO$", "", artist).strip()
        play = {"title": title.strip(), "artist": artist or "Unknown Artist", "album": None, "at": at, "seconds": None,
                "upTo": ran}
        if not is_music:
            play["video"] = True        # kept only if it is a song the library has (`events`)
        elif not channel.endswith(" - Topic"):
            play["musicVideo"] = True   # a video played in YouTube Music: its title may be "Artist - Title (...)"
        plays.append(play)
    return plays, seen


def listen_lengths(entries: list) -> dict[int, float]:
    """How long each entry (by its place in the list) can have played: until the next one began.
    Takeout lists the newest first, so of two in the same second the one further down began
    first. The last has no next and is not in the answer."""
    started = sorted((at, -index) for index, entry in enumerate(entries)
                     if isinstance(entry, dict) and (at := when(entry.get("time"))) is not None)
    return {-index: following[0] - at for (at, index), following in zip(started, started[1:])}


#: What a music video's title carries besides the song: "(Official Video)", "[Lyrics]", "【MV】".
VIDEO_NOISE = re.compile(r"\s*[(\[【][^)\]】]*\b(official|lyrics?|audio|video|visuali[sz]er|mv|m/v|hd|4k|hq|"
                         r"live|performance|remaster(ed)?)\b[^)\]】]*[)\]】]", re.I)


def video_readings(artist: str, title: str) -> list[tuple[str, str]]:
    """The (artist, title) a music video could be: the channel and its title, or the title's own
    "Artist - Title" or "Title / Artist"."""
    clean = VIDEO_NOISE.sub("", title).strip()
    channel = re.sub(r"\s*(official|music|ch\.|channel)\s*$", "", artist, flags=re.I).strip()
    out = [(channel, clean)]
    for dash in (" - ", " – ", " — "):
        if dash in clean:
            left, _, right = clean.partition(dash)
            out += [(left.strip(), right.strip()), (channel, right.strip())]
    if " / " in clean:                                       # "Title / Singer", the other common way round
        left, _, right = clean.partition(" / ")
        out += [(right.strip(), left.strip()), (channel, left.strip())]
    return out


# Takeout's HTML: one "outer-cell" per entry; the first body cell is
#   Watched <a href=VIDEO>TITLE</a><br><a href=CHANNEL>CHANNEL NAME</a><br>Aug 1, 2026, 8:23:17 PM EST<br>
# and the caption cell carries "Details: From Google Ads" for an advert.
TITLE_HEAD = re.compile(r'mdl-typography--title">(.*?)<br', re.S)
BODY = re.compile(r'mdl-typography--body-1">(.*?)</div>', re.S)
LINK = re.compile(r'<a href="([^"]*)">(.*?)</a>', re.S)
DETAILS = re.compile(r"Details:</b>(.*?)(?:<b>|</div>)", re.S)
TAG = re.compile(r"<[^>]+>")


def youtube_html(text: str) -> list[dict]:
    """watch-history.html as the entries watch-history.json would have held."""
    entries = []
    for cell in text.split('<div class="outer-cell')[1:]:
        body = BODY.search(cell)
        if not body:
            continue
        head = TITLE_HEAD.search(cell)
        entry: dict = {"header": html.unescape(TAG.sub("", head.group(1))).strip() if head else ""}
        # the HTML writes "Watched&nbsp;<a ...>": a plain space, so the verb comes off as in the JSON
        parts = re.split(r"<br\s*/?>", body.group(1))
        first = LINK.search(parts[0])
        if first:
            entry["title"] = html.unescape(TAG.sub("", parts[0][:first.start()]) + TAG.sub("", first.group(2)))
            entry["title"] = entry["title"].replace("\xa0", " ").strip()
            entry["titleUrl"] = html.unescape(first.group(1))
        else:
            entry["title"] = html.unescape(TAG.sub("", parts[0])).replace("\xa0", " ").strip()
        for part in parts[1:]:
            channel = LINK.match(part.strip())
            if channel:
                entry["subtitles"] = [{"name": html.unescape(TAG.sub("", channel.group(2))).strip()}]
                break
        for part in reversed(parts[1:]):
            at = takeout_time(TAG.sub("", part))
            if at is not None:
                entry["time"] = at
                break
        details = DETAILS.search(cell)
        if details:
            entry["details"] = [{"name": html.unescape(TAG.sub(" ", details.group(1))).strip()}]
        entries.append(entry)
    return entries


#: The zone names Takeout writes after a time, as hours from UTC.
ZONES = {"UTC": 0, "GMT": 0, "Z": 0, "EST": -5, "EDT": -4, "CST": -6, "CDT": -5, "MST": -7, "MDT": -6, "PST": -8,
         "PDT": -7, "AKST": -9, "AKDT": -8, "HST": -10, "AST": -4, "ADT": -3, "NST": -3.5, "NDT": -2.5, "BST": 1,
         "WET": 0, "WEST": 1, "CET": 1, "CEST": 2, "EET": 2, "EEST": 3, "MSK": 3, "IST": 5.5, "JST": 9, "KST": 9,
         "AWST": 8, "ACST": 9.5, "ACDT": 10.5, "AEST": 10, "AEDT": 11, "NZST": 12, "NZDT": 13}
STAMP_FORMATS = ("%b %d, %Y, %I:%M:%S %p", "%d %b %Y, %H:%M:%S", "%b %d, %Y, %H:%M:%S", "%Y-%m-%d, %H:%M:%S")


def takeout_time(text: str) -> float | None:
    """'Aug 1, 2026, 8:23:17 PM EST' (or the day-first, 24-hour spelling), as a timestamp."""
    text = html.unescape(text).replace("\u202f", " ").replace("\xa0", " ").strip()
    found = re.match(r"(.*\d)\s*(?:(AM|PM)\s+)?([A-Z]{1,5}|(?:GMT|UTC)[+-]\d{1,2}(?::?\d\d)?)$", text)
    if not found:
        return None
    stamp, half, zone = found.groups()
    if half:
        stamp += " " + half
    hours = ZONES.get(zone)
    if hours is None:
        offset = re.match(r"(?:GMT|UTC)([+-])(\d{1,2}):?(\d\d)?$", zone)
        if not offset:
            return None
        hours = (int(offset.group(2)) + int(offset.group(3) or 0) / 60) * (1 if offset.group(1) == "+" else -1)
    for spelling in STAMP_FORMATS:
        try:
            moment = datetime.strptime(stamp, spelling)
        except ValueError:
            continue
        return moment.replace(tzinfo=timezone(timedelta(hours=hours))).timestamp()
    return None


# ── Spotify ─────────────────────────────────────────────────────────────────────────────

def spotify_plays(entries) -> tuple[list[dict], dict]:
    """Extended history: `ts` (when the stream ENDED), `ms_played`, `master_metadata_*`; podcasts
    and audiobooks have no track name and are passed over. Basic history: `endTime` in UTC,
    `artistName`, `trackName`, `msPlayed`."""
    plays, seen = [], {"read": 0, "tooShort": 0}
    if not isinstance(entries, list):
        raise Unreadable("the Spotify history is not a list")
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        seen["read"] += 1
        title = entry.get("master_metadata_track_name") or entry.get("trackName")
        artist = entry.get("master_metadata_album_artist_name") or entry.get("artistName")
        played = entry.get("ms_played", entry.get("msPlayed")) or 0
        if not title or not artist:
            continue
        listened = float(played) / 1000
        if listened < MIN_LISTEN_SECONDS:
            seen["tooShort"] += 1
            continue
        ended = when(entry.get("ts")) if entry.get("ts") else when(str(entry.get("endTime", "")).replace(" ", "T"))
        if ended is None:
            continue
        plays.append({"title": str(title), "artist": str(artist), "album": entry.get("master_metadata_album_album_name"),
                      "at": ended - listened, "seconds": int(listened)})
    return plays, seen


# ── Apple ───────────────────────────────────────────────────────────────────────────────

def column(row: dict, *names: str) -> str:
    for name in names:
        value = row.get(name)
        if value not in (None, ""):
            return str(value)
    return ""


#: A row taking a song up within this many seconds of where its last row stopped continues it...
RESUMED_AT_SECONDS = 5
#: ...if it began within this long of that row's end.
#: A row ended by dragging along the song (SCRUB_BEGIN) is continued by the next within a minute.
RESUMED_WITHIN_SECONDS = 6 * 3600


def readings(described: str):
    """(title, artist) for every way "Artist - Title" divides: either name can hold a " - "."""
    parts = described.split(" - ")
    for cut in range(1, len(parts)):
        artist, title = " - ".join(parts[:cut]).strip(), " - ".join(parts[cut:]).strip()
        if artist and title and artist != "N/A":
            yield fold(title), artist


class AppleNames:
    """Who sang a song in Apple's play activity, which names only the song and its album, read
    from the rest of the export. Most certain first: the daily tracks' "Artist - Title" for the
    hour (UTC) the song played, the library's song of that title on that album, the daily tracks
    of that day, the title anywhere in the export, and last the album's artist."""

    def __init__(self, daily=(), library=(), named=()):
        self.hour: dict[tuple, dict[str, set]] = {}
        self.day: dict[str, dict[str, set]] = {}
        self.anywhere: dict[str, set] = {}
        self.on_album: dict[tuple, set] = {}
        self.album: dict[str, set] = {}
        for data in daily:
            for row in csv.DictReader(stream(data)):
                described, day = column(row, "Track Description"), column(row, "Date Played")
                for title, artist in readings(described):
                    self.anywhere.setdefault(title, set()).add(artist)
                    self.day.setdefault(day, {}).setdefault(title, set()).add(artist)
                    for hour in re.findall(r"\d+", column(row, "Hours")):
                        self.hour.setdefault((day, int(hour)), {}).setdefault(title, set()).add(artist)
        for data in named:
            for row in csv.DictReader(stream(data)):
                for title, artist in readings(column(row, "Track Description", "Track Name")):
                    self.anywhere.setdefault(title, set()).add(artist)
        for data in library:
            try:
                songs = json.loads(data.decode("utf-8-sig", errors="replace"))
            except ValueError:
                continue
            for song in songs if isinstance(songs, list) else []:
                if not isinstance(song, dict):
                    continue
                title, album = fold(str(song.get("Title") or "")).strip(), fold(str(song.get("Album") or "")).strip()
                artist = str(song.get("Artist") or "").strip()
                if title and artist:
                    self.on_album.setdefault((title, album), set()).add(artist)
                album_artist = str(song.get("Album Artist") or "").strip() or artist
                if album and album_artist:
                    self.album.setdefault(album, set()).add(album_artist)

    def artist(self, title: str, album: str | None, at: float, end: float | None) -> str | None:
        title, album = fold(title).strip(), fold(album or "").strip()
        that_hour, that_day = set(), set()
        for moment in {at, end if end is not None else at}:
            stamp = datetime.fromtimestamp(moment, timezone.utc)
            day = stamp.strftime("%Y%m%d")
            that_hour |= self.hour.get((day, stamp.hour), {}).get(title, set())
            that_day |= self.day.get(day, {}).get(title, set())
        album_artists = self.album.get(album, set())
        for found in (that_hour, self.on_album.get((title, album), set()), that_day, self.anywhere.get(title, set()),
                      album_artists):
            names = {fold(n): n for n in found}
            if len(names) == 1:
                return next(iter(names.values()))
            if len(names) > 1:                              # two songs of that name: the album's artist decides
                on_album = {fold(n) for n in album_artists}
                narrowed = [n for f, n in names.items() if f in on_album]
                if len(narrowed) == 1:
                    return narrowed[0]
        return None


def stream(data: bytes | str):
    """A CSV's text without holding it decoded whole: Apple's play activity runs to hundreds of MB."""
    if isinstance(data, str):
        return io.StringIO(data, newline="")
    return io.TextIOWrapper(io.BytesIO(data), encoding="utf-8-sig", errors="replace", newline="")


def apple_activity(data: bytes | str, names: AppleNames | None = None) -> tuple[list[dict], dict]:
    seen = {"read": 0, "notPlays": 0, "joined": 0, "tooShort": 0, "noArtist": 0}
    rows = []
    for row in csv.DictReader(stream(data)):
        seen["read"] += 1
        kind = column(row, "Event Type")
        if kind and kind != "PLAY_END":
            seen["notPlays"] += 1
            continue
        title = column(row, "Song Name", "Content Name", "Track Name")
        if not title:
            continue
        try:
            listened = int(float(column(row, "Play Duration Milliseconds") or 0)) / 1000
            length = int(float(column(row, "Media Duration In Milliseconds") or 0)) / 1000
            began_at = float(column(row, "Start Position In Milliseconds") or 0) / 1000
            stopped_at = float(column(row, "End Position In Milliseconds") or 0) / 1000
        except ValueError:
            continue
        end = when(column(row, "Event End Timestamp"))
        at = when(column(row, "Event Start Timestamp", "Event Received Timestamp"))
        if at is None:
            at = end - listened if end is not None else None
        if at is None:
            continue
        rows.append({"title": title, "album": column(row, "Album Name", "Container Album Name") or None,
                     "artist": column(row, "Artist Name"), "fallback": column(row, "Container Artist Name"),
                     "at": at, "end": end if end is not None else at + listened, "listened": listened,
                     "length": length, "from": began_at, "to": stopped_at, "why": column(row, "End Reason Type")})
    rows.sort(key=lambda r: r["at"])
    listens, last = [], {}
    for row in rows:
        song = (row["title"], row["album"])
        before = last.get(song)
        gap = row["at"] - before["end"] if before else None
        resumed = before and row["from"] > RESUMED_AT_SECONDS and abs(row["from"] - before["to"]) <= RESUMED_AT_SECONDS \
            and -60 <= gap <= RESUMED_WITHIN_SECONDS        # paused, then taken up where it stopped
        dragged = before and before["why"] == "SCRUB_BEGIN" and -60 <= gap <= 60   # moved along the song
        if resumed or dragged:
            before["listened"] += row["listened"]
            before["end"], before["to"], before["why"] = row["end"], row["to"], row["why"]
            seen["joined"] += 1
            continue
        listens.append(row)
        last[song] = row
    plays = []
    for row in listens:
        # never longer than the song: a phone left paused is sometimes counted as playing for hours
        length = row["length"]
        listened = min(row["listened"], length) if length else row["listened"]
        if listened < MIN_LISTEN_SECONDS and not (length and listened >= length / 2):
            seen["tooShort"] += 1
            continue
        artist = row["artist"] or (names.artist(row["title"], row["album"], row["at"], row["end"]) if names else None) \
            or row["fallback"]
        if not artist:
            seen["noArtist"] += 1
        plays.append({"title": row["title"], "artist": artist or "Unknown Artist", "album": row["album"],
                      "at": row["at"], "seconds": int(listened)})
    return plays, seen


def apple_daily(text: str) -> tuple[list[dict], dict]:
    """A row per track per day: how many plays, and how long they ran together."""
    plays, seen = [], {"read": 0}
    for row in csv.DictReader(stream(text)):
        seen["read"] += 1
        described = column(row, "Track Description")
        artist, _, title = described.partition(" - ")
        if not title:
            artist, title = "", described
        day = column(row, "Date Played")
        try:
            count = max(1, int(float(column(row, "Play Count") or 1)))
            total = int(float(column(row, "Play Duration Milliseconds") or 0)) / 1000
            base = datetime.strptime(day, "%Y%m%d").replace(tzinfo=timezone.utc).timestamp()
        except ValueError:
            continue
        hours = [int(h) for h in re.findall(r"\d+", column(row, "Hours"))] or [12]
        for k in range(count):
            plays.append({"title": title.strip(), "artist": artist.strip() or "Unknown Artist", "album": None,
                          "at": base + hours[k % len(hours)] * 3600 + k * 240,
                          "seconds": int(total / count) if total else None})
    return plays, seen


def when(value) -> float | None:
    if not value:
        return None
    if isinstance(value, (int, float)):
        return float(value)
    text = str(value).strip().replace("Z", "+00:00")
    try:
        stamp = datetime.fromisoformat(text)
    except ValueError:
        return None
    if stamp.tzinfo is None:
        stamp = stamp.replace(tzinfo=timezone.utc)
    return stamp.timestamp()


# ── the library ─────────────────────────────────────────────────────────────────────────

def fold(text: str) -> str:
    """Case and accents off a Latin letter ("Beyoncé" is "beyonce"); every other script's letters
    stay as they are (full-width forms made plain)."""
    out: list[str] = []
    for ch in unicodedata.normalize("NFKD", text or ""):
        if unicodedata.combining(ch) and out and out[-1].isascii():
            continue
        out.append(ch)
    return unicodedata.normalize("NFKC", "".join(out)).casefold()


def key(text: str) -> str:
    """A name reduced to what two spellings of it share. Letters of any script count: a name
    with no Latin letters must not come out empty, or every such name would be the same one."""
    text = fold(text)
    text = re.sub(r"\((feat|ft|with)\.?[^)]*\)|\[[^\]]*\]", "", text)
    text = re.sub(r"\([^)]*(remaster|version|edit|mix|mono|stereo|deluxe|live)[^)]*\)", "", text)
    # only then a " - 2012 Remaster" tail: first, it would take "(2012 - Remaster)" apart
    text = re.sub(r"\s-\s.*(remaster|version|edit|mix).*$", "", text)
    text = re.sub(r"\b(feat|ft)\.?\s.*$", "", text)
    return re.sub(r"[\W_]+", "", text)


#: What in a title's brackets or " - " tail makes it another recording of the song. `key` sets
#: every version aside so "Low Tide (2021 remaster)" is "Low Tide"; a remaster, a mono single or an
#: edit is the same performance, but a remix or a live take is not the song that was played, and
#: matching one to the other filed plays of an album's song as a remix of it.
RECORDING = [
    ("mix", re.compile(r"\bre-?mix|\brework|(?<!mono )(?<!stereo )(?<!single )(?<!album )(?<!original )\bmix(ed)?\b")),
    ("live", re.compile(r"\blive\b|\bunplugged\b")),
    ("demo", re.compile(r"\bdemo\b")),
    ("acoustic", re.compile(r"\bacoustic\b")),
    ("instrumental", re.compile(r"\binstrumental\b|\boff vocal\b")),
    ("karaoke", re.compile(r"\bkaraoke\b")),
    ("snippet", re.compile(r"\bsnippet\b")),
    ("a cappella", re.compile(r"\ba ?cappella\b")),
    ("sped up", re.compile(r"\bsped up\b|\bnightcore\b")),
    ("slowed", re.compile(r"\bslowed\b")),
]


def recording(title: str) -> frozenset[str]:
    """Which other recording of a song a title names, from its brackets and tail only: "Live
    Wires" is a song, "Wires (Live)" a live take. Empty for the song as released."""
    text = fold(title)
    parts = [a or b for a, b in re.findall(r"\(([^)]*)\)|\[([^\]]*)\]", text)]
    tail = re.search(r"\s-\s(.*)$", text)
    if tail:
        parts.append(tail.group(1))
    return frozenset(kind for kind, pattern in RECORDING if any(pattern.search(part) for part in parts))


def aliases(path: Path) -> dict[str, str]:
    """Artists a library files under two names, each to the one every service uses: a JSON object
    of name to name (`{"Other Name": "Test Artist"}`), keyed as `key` keys them. None without the
    file; a file that does not parse is an error, not an empty list."""
    if not path.exists():
        return {}
    return {key(name): key(other) for name, other in json.loads(path.read_text(encoding="utf-8")).items()}


#: The library's own aliases, from `artist-aliases.json` in the data folder.
ALIASES = aliases(Path(os.environ.get("SONIC_DATA", "data")) / "artist-aliases.json")


def who(artist: str) -> str:
    """An artist's key, the same for every name the library files them under."""
    found = key(artist)
    return ALIASES.get(found, found)


class Library:
    """The library's songs by artist and title, read once from Navidrome's database."""

    def __init__(self, connection: sqlite3.Connection):
        # Every version under a key, not the first: one song can be in both music folders, on its
        # album and a compilation, and as a remix or a live take that `key` reads as the same title.
        self.songs: dict[str, list[dict]] = {}
        self.titles: dict[str, list[dict]] = {}
        for sid, title, artist, album, album_id, album_artist_id, artist_id, duration, tags in connection.execute(
                "select id, title, artist, album, album_id, album_artist_id, artist_id, duration, tags from media_file"):
            try:
                genres = [g["value"] for g in json.loads(tags or "{}").get("genre") or []]
            except (ValueError, TypeError, KeyError):
                genres = []
            song = {"songID": sid, "title": title or "", "artist": artist or "", "album": album or None,
                    "albumID": album_id or None, "artistID": album_artist_id or artist_id or None,
                    "coverArt": f"al-{album_id}" if album_id else None, "duration": int(duration or 0),
                    "genre": genres[0] if genres else None}
            if not key(title):
                continue                                    # nothing to match it by
            self.songs.setdefault(who(artist) + "|" + key(title), []).append(song)
            self.titles.setdefault(key(title), []).append(song)

    def find(self, artist: str, title: str, album: str | None = None) -> dict | None:
        """The library song a play was: the same recording (a remix only for a remix, a live take
        only for one), by that artist, else on that album under another name, else by the one
        artist whose name starts the same (a channel spelled differently). None when the library
        does not have the recording that was played: the play keeps the name it came with."""
        if not key(title):
            return None
        version = recording(title)
        same = [s for s in self.titles.get(key(title)) or [] if recording(s["title"]) == version]
        found = [s for s in self.songs.get(who(artist) + "|" + key(title)) or [] if recording(s["title"]) == version]
        if not found and album and key(album):
            found = [s for s in same if key(s["album"] or "") == key(album)]
        if not found:
            wanted = who(artist)
            near = [s for s in same if wanted and (who(s["artist"]).startswith(wanted[:5]) or wanted.startswith(who(s["artist"])[:5]))]
            if len({who(s["artist"]) for s in near}) == 1:
                found = near
        if not found:
            return None
        # The record named, then the title as written, then the plainest title; else library order.
        exact = fold(title).strip()
        return max(found, key=lambda s: (
            bool(album) and key(s["album"] or "") == key(album or ""),
            fold(s["title"]).strip() == exact,
            not re.search(r"[(\[]|\s-\s", s["title"]),
        ))


def from_video(library: Library | None, play: dict) -> dict | None:
    """The library song a music video is, read every way its title could be."""
    for artist, title in (video_readings(play["artist"], play["title"]) if library else []):
        song = library.find(artist, title)
        if song:
            return song
    return None


def events(source: str, plays: list[dict], library: Library | None) -> tuple[list[dict], int]:
    """The plays as taste events, with how many were found in the library."""
    out, matched = [], 0
    for play in plays:
        if play.get("video"):
            song = from_video(library, play)
            if not song:
                continue                                    # a video, not a song the library has
        else:
            song = library.find(play["artist"], play["title"], play.get("album")) if library else None
            if not song and play.get("musicVideo"):
                song = from_video(library, play)
        if song:
            matched += 1
        seconds = play["seconds"] or (song["duration"] if song and song["duration"] else TYPICAL_SECONDS)
        if play.get("upTo"):
            seconds = min(seconds, play["upTo"])            # the next began before the song's end
        ident = uuid.uuid5(NAMESPACE, f"{source}|{round(play['at'])}|{play['artist']}|{play['title']}")
        out.append({
            "id": str(ident).upper(), "kind": "play", "at": float(play["at"]),
            "songID": song["songID"] if song else "", "title": song["title"] if song else play["title"],
            "artist": song["artist"] if song else play["artist"],
            "album": (song["album"] if song else None) or play["album"] or "Unknown Album",
            "genre": song["genre"] if song else None, "duration": int(seconds),
            "albumID": song["albumID"] if song else None, "artistID": song["artistID"] if song else None,
            "coverArt": song["coverArt"] if song else None, "source": source,
        })
    return out, matched
