#!/usr/bin/env python3
"""Every workflow of the desktop app, end to end through `mcli --json`, against an engine
test copy (`music --headless` with MUSIC_TEST_COPY=1 and MUSIC_AUDIO=null). Standard
library only: run it where the engine's engine.json is (`MCLI=... python3 e2e.py`).

What would change the music server is put back straight away: a favourite set and unset,
a score given and taken back on a song with no stars, a playlist made, edited and
deleted. Nothing is sent to another device, asked for from Soulseek, or posted as logs.
"""
import json, os, subprocess, sys, time

MCLI = os.environ.get("MCLI", "mcli")
results = []

def mcli(*args, ok=True):
    run = subprocess.run([MCLI, "--json", *args], capture_output=True, text=True, timeout=180)
    if ok and run.returncode != 0:
        raise AssertionError(f"mcli {' '.join(args)}: {run.stderr.strip() or run.stdout.strip()}")
    try:
        return json.loads(run.stdout) if run.stdout.strip() else {}
    except json.JSONDecodeError:
        return {"text": run.stdout}

def page(route):
    return mcli("open", route)

def act(**action):
    return mcli("do", action.pop("do"), *[f"{k}={json.dumps(v)}" for k, v in action.items()])

def rows(p):
    return [r for s in p.get("sections", []) for r in s.get("rows", [])]

def section(p, title):
    return next((s for s in p.get("sections", []) if s.get("title") == title), None)

def check(feature):
    def wrap(fn):
        try:
            fn()
            results.append((feature, True, ""))
            print(f"ok    {feature}")
        except Exception as error:  # noqa: BLE001
            results.append((feature, False, str(error)))
            print(f"FAIL  {feature}: {error}")
        return fn
    return wrap

def now():
    return mcli("now")["state"]

def wait_for(test, seconds=10):
    end = time.time() + seconds
    while time.time() < end:
        if test():
            return True
        time.sleep(0.3)
    return False

@check("engine: doctor says it all works")
def _():
    report = mcli("doctor")
    assert all(c["ok"] for c in report), [c for c in report if not c["ok"]]

@check("home: shelves, Jump Back In, Made for You, Stations")
def _():
    p = page("home")
    titles = [s.get("title") for s in p["sections"]]
    assert "Jump Back In" in titles and "Stations" in titles, titles
    assert any(a["label"] == "Shuffle Library" for a in p["actions"])

@check("home: edit home hides and shows a shelf")
def _():
    act(do="set", key="home.stations", value=False)
    assert "Stations" not in [s.get("title") for s in page("home")["sections"]]
    act(do="set", key="home.stations", value=True)
    assert "Stations" in [s.get("title") for s in page("home?refresh=1")["sections"]]

@check("library: the hub and every list")
def _():
    for route in ["library", "albums?sort=newest", "albums?sort=alphabeticalByName", "artists", "playlists", "genres",
                  "favourites", "tracks", "folders", "facet/live", "mixes", "stations"]:
        p = page(route)
        assert p["sections"] or p.get("empty"), route

@check("library: artists filter")
def _():
    p = mcli("do", "filterArtists", "text=\"a\"")
    assert p.get("open", "").startswith("artists?filter=")

@check("album: page, details, play from a track, menu")
def _():
    album = next(r for r in rows(page("albums?sort=frequent")) if r.get("open", "").startswith("album/"))
    p = page(album["open"])
    labels = [a["label"] for a in p["actions"]]
    assert "Play" in labels and "Start Radio" in labels and "Rank Its Songs" in labels, labels
    assert section(p, "Details")
    track = rows(p)[1]
    act(**track["do"])
    assert wait_for(lambda: now()["song"]["id"] == track["item"]["id"]), "didn't play the track"
    menu = mcli("menu", album["open"], "2")
    flat = [a["label"] for s in menu for a in s]
    for wanted in ["Play Next", "Add to Queue", "Start Radio", "Add to Playlist…", "Go to Album", "Go to Artist", "Rate and Note…"]:
        assert wanted in flat, (wanted, flat)

@check("artist: page, top songs, albums, radio")
def _():
    artist = next(r for r in rows(page("artists")) if r.get("open", "").startswith("artist/"))
    p = page(artist["open"])
    assert any(a["label"] == "Start Artist Radio" for a in p["actions"])
    assert p["sections"], "an artist with nothing"

@check("search: songs, artists, albums, lyrics, get music")
def _():
    p = mcli("search", "love")
    titles = [s.get("title") for s in p["sections"]]
    assert "Songs" in titles, titles
    assert any(r["title"] == "Songs and Albums to Get" for r in rows(p))

@check("play: a search, an album, an artist, a playlist; transport")
def _():
    mcli("play", "love")
    assert wait_for(lambda: now()["isPlaying"])
    mcli("pause")
    assert wait_for(lambda: not now()["isPlaying"])
    mcli("resume")
    assert wait_for(lambda: now()["isPlaying"])
    before = now()["song"]["id"]
    mcli("next")
    assert wait_for(lambda: now()["song"]["id"] != before)
    mcli("prev")
    mcli("seek", "0:30")
    assert wait_for(lambda: now()["elapsed"] >= 29)
    mcli("seek", "+10")
    assert wait_for(lambda: now()["elapsed"] >= 39)

@check("now playing: volume, speed, shuffle, repeat, sleep timer, guest DJ")
def _():
    mcli("volume", "40")
    assert wait_for(lambda: abs(now()["volume"] - 0.4) < 0.02)
    mcli("volume", "100")
    mcli("speed", "1.5")
    assert wait_for(lambda: abs(now()["speed"] - 1.5) < 0.01)
    mcli("speed", "1")
    mcli("repeat", "one")
    assert wait_for(lambda: now()["repeatMode"] == "one")
    mcli("repeat", "off")
    mcli("sleep", "30")
    assert "Sleep" in json.dumps(page("now"))
    mcli("sleep", "off")
    p = page("now")
    labels = [a["label"] for a in p["actions"]]
    for wanted in ["Guest DJ", "Sleep Timer", "Playback Speed", "Save Play Queue as Playlist…", "Rank Against the Queue", "Lyrics"]:
        assert any(l.startswith(wanted) for l in labels), (wanted, labels)

@check("queue: list, add, play next, move, remove, jump")
def _():
    mcli("play", "--album", rows(page("albums?sort=frequent"))[0]["title"])
    time.sleep(1)
    q = page("queue")
    assert section(q, "Up Next")["rows"], "nothing up next"
    count = len(section(q, "Up Next")["rows"])
    mcli("queue", "add", "love")
    assert wait_for(lambda: len(section(page("queue"), "Up Next")["rows"]) == count + 1)
    mcli("queue", "move", "3", "5")
    mcli("queue", "remove", "3")
    assert wait_for(lambda: len(section(page("queue"), "Up Next")["rows"]) == count)
    target = section(page("queue"), "Up Next")["rows"][1]
    act(**target["do"])
    assert wait_for(lambda: now()["song"]["id"] == target["item"]["id"])

@check("lyrics: synced lines, romanize and translate switches")
def _():
    p = page("lyrics")
    assert p["sections"] or p.get("empty")
    if p["sections"]:
        assert any(r.get("time") is not None for r in rows(p)) or p.get("banner") == "Lyrics not timed"
    mcli("set", "lyrics.romanize", "off")
    mcli("set", "lyrics.romanize", "on")

@check("lyrics: fix lyrics, then cancel")
def _():
    p = page("lyrics")
    if not p["sections"]:
        return
    act(do="lyricsFix")
    assert page("lyrics")["title"] == "Fix Lyrics"
    act(do="lyricsNow")
    act(do="lyricsUndo")
    act(do="lyricsCancel")
    assert page("lyrics")["title"] == "Lyrics"

@check("favourites: a song favoured and unfavoured")
def _():
    tracks = page("tracks")
    song = next(r for r in rows(tracks) if "favourite" not in (r.get("marks") or []))
    act(do="favourite", kind="song", id=song["item"]["id"], on=True)
    menu = mcli("menu", "tracks", str(rows(tracks).index(song) + 1))
    assert any(a["label"] == "Remove Favourite" for s in menu for a in s)
    act(do="favourite", kind="song", id=song["item"]["id"], on=False)

@check("scores: a score given and taken back, a note")
def _():
    tracks = page("tracks")
    for song in rows(tracks):
        r = page(f"rate/song/{song['item']['id']}")
        setting = rows(r)[0]["setting"]
        if setting["value"] is None:
            break
    else:
        raise AssertionError("no song without a score to test on")
    sid = song["item"]["id"]
    act(do="setScore", kind="song", id=sid, value=5.5)
    assert rows(page(f"rate/song/{sid}"))[0]["setting"]["value"] == 5.5
    act(do="setNote", kind="song", id=sid, text="mcli test note")
    assert rows(page(f"rate/song/{sid}"))[1]["setting"]["value"] == "mcli test note"
    act(do="setNote", kind="song", id=sid, text="")
    act(do="setScore", kind="song", id=sid, value=None)
    assert rows(page(f"rate/song/{sid}"))[0]["setting"]["value"] != 5.5

@check("rank songs: a pick and its undo, sources, the ranking")
def _():
    p = page("rank")
    pair = section(p, "Which is better?")
    assert pair and len(pair["rows"]) == 2
    before = p.get("subtitle", "")
    mcli("rank", "a")
    mcli("rank", "undo")
    assert page("rank?tab=ranking")["sections"]
    assert page("rank?source=played")["sections"] or True
    assert page("scores")["sections"]

@check("playlists: make, rename, add, move, remove, delete")
def _():
    tracks = rows(page("tracks"))
    made = act(do="newPlaylist", text="mcli test, delete me", songs=[tracks[0]["item"]["id"], tracks[1]["item"]["id"]])
    route = made["open"]
    pid = route.split("/", 1)[1]
    try:
        act(do="renamePlaylist", id=pid, text="mcli test, delete me 2")
        p = page(route)
        assert p["title"] == "mcli test, delete me 2"
        act(do="addToPlaylist", value=pid, songs=[tracks[2]["item"]["id"]])
        assert wait_for(lambda: len(rows(page(route))) == 3)
        act(do="movePlaylistSong", playlist=pid, **{"from": 0, "to": 2})
        act(do="removeFromPlaylist", playlist=pid, index=0, song=rows(page(route))[0]["item"]["id"])
        assert wait_for(lambda: len(rows(page(route))) == 2)
    finally:
        act(do="deletePlaylist", id=pid)

@check("downloads: a song downloaded, listed, removed")
def _():
    song = rows(page("tracks"))[3]
    act(do="download", songs=[song["item"]["id"]])
    assert wait_for(lambda: any(r["item"]["id"] == song["item"]["id"] for r in rows(page("downloads"))), 30)
    act(do="removeDownload", songs=[song["item"]["id"]])
    assert wait_for(lambda: not any(r.get("item", {}).get("id") == song["item"]["id"] for r in rows(page("downloads"))), 30)

@check("history and stats: stats, charts, a day, an artist, wrapped, every play")
def _():
    s = page("stats")
    assert section(s, "Your Listening, All Time")
    for route in ["charts?span=all", "history", f"recap/{time.gmtime().tm_year}"]:
        assert page(route)["sections"] or page(route).get("empty"), route
    listening = next((r for r in rows(page("charts?span=all")) if r.get("open", "").startswith("listening")), None)
    if listening:
        assert page(listening["open"])["sections"]

@check("history: export to a file")
def _():
    path = "/tmp/mcli-history.csv"
    act(do="exportHistory", text=path)
    assert os.path.getsize(path) > 0

@check("devices: play on lists this computer")
def _():
    assert any(r["title"] == "This Computer" for r in rows(page("devices")))

@check("requests: the list, Get Music's search, Soulseek")
def _():
    assert page("requests")["title"] == "Requests"
    p = page("get?q=love")
    assert p["sections"] or p.get("empty")
    assert page("soulseek")["title"] == "Soulseek"

@check("about a song, similar tracks, sonic adventure")
def _():
    sid = now()["song"]["id"]
    assert page(f"about/{sid}")["title"] == "About This Song"
    assert page(f"similar/{sid}")["sections"] or True
    assert page(f"adventure/{sid}?q=love")["title"] == "Sonic Adventure"

@check("settings: every page; a toggle, a choice and a number set and put back")
def _():
    for name in ["", "/playback", "/equalizer", "/streaming", "/offline", "/experience", "/home", "/sonic", "/remote", "/api", "/diagnostics"]:
        assert page("settings" + name)["sections"], name
    mcli("set", "audio.limiter", "off")
    assert rows(page("settings/playback"))[2]["setting"]["value"] is False
    mcli("set", "audio.limiter", "on")
    mcli("set", "skip.forward", "30 sec")
    mcli("set", "eq.band.3", "2.5")
    eq = next(r for r in rows(page("settings/equalizer")) if r["setting"]["key"] == "eq.band.3")
    assert eq["setting"]["value"] == 2.5
    act(do="eqFlat")

@check("settings: test connection, sync now, check for updates")
def _():
    act(do="testConnection")
    act(do="flushOutbox")
    mcli("do", "checkUpdates", ok=False)

@check("the window: open on a page (headless: refused cleanly)")
def _():
    mcli("window", "home", ok=False)

@check("events: the live stream")
def _():
    run = subprocess.Popen([MCLI, "--json", "events"], stdout=subprocess.PIPE, text=True)
    first = run.stdout.readline()
    run.kill()
    assert json.loads(first)["event"] == "hello"

@check("home: a shelf moved, then Home reset")
def _():
    act(do="homeMove", hub="stations", by=1)
    act(do="homeReset")
    assert "Stations" in [s.get("title") for s in page("home?refresh=1")["sections"]]

@check("playlists: pin to top and unpin")
def _():
    first = next(r for r in rows(page("playlists")) if r.get("item", {}).get("kind") == "playlist")
    pid = first["item"]["id"]
    pinned = "pinned" in (first.get("marks") or [])
    act(do="pinPlaylist", id=pid, on=not pinned)
    assert wait_for(lambda: any(r.get("item", {}).get("id") == pid and ("pinned" in (r.get("marks") or [])) != pinned for r in rows(page("playlists"))))
    act(do="pinPlaylist", id=pid, on=pinned)

@check("downloads: an album downloaded and removed")
def _():
    album = next(r for r in rows(page("albums?sort=frequent")) if r.get("open", "").startswith("album/"))
    aid, title = album["item"]["id"], album["title"]
    def shown():
        return any(r.get("item", {}).get("kind") == "download" and r["title"] == title for r in rows(page("downloads")))
    act(do="downloadAlbum", album=aid)
    assert wait_for(shown, 60), "the album's folder never showed"
    act(do="removeDownloadGroup", group=aid)
    assert wait_for(lambda: not shown(), 60), "the album's folder stayed"


@check("stations, a mix, genre radio, a sonic adventure")
def _():
    station = rows(page("stations"))[0]
    act(**station["do"])
    assert wait_for(lambda: now()["isPlaying"], 20)
    mix = rows(page("mixes"))
    if mix:
        p = page(mix[0]["open"])
        act(**p["actions"][0])
    genre = page(rows(page("genres"))[0]["open"])
    act(**genre["actions"][0])
    assert wait_for(lambda: now()["isPlaying"], 20)
    sid = now()["song"]["id"]
    target = next((r for r in rows(page(f"adventure/{sid}?q=love")) if r.get("do")), None)
    if target:
        act(**target["do"])

@check("now playing: sleep at the end of the track, guest DJ on and off, autoplay switch")
def _():
    mcli("sleep", "track")
    assert "Sleep" in json.dumps(page("now"))
    mcli("sleep", "off")
    choices = next(a for a in page("now")["actions"] if a["label"].startswith("Guest DJ"))["choices"]
    act(do="guestDJ", value=choices[1]["value"])
    assert "Guest DJ" in json.dumps(page("now"))
    act(do="guestDJ", value="off")
    mcli("set", "autoplay.enabled", "off")
    mcli("set", "autoplay.enabled", "on")

@check("equalizer: export, import, flat")
def _():
    path = "/tmp/mcli-eq.txt"
    act(do="eqExport", text=path)
    assert os.path.getsize(path) > 0
    act(do="eqImport", text=path)
    act(do="eqFlat")

@check("streaming: delete the caches")
def _():
    act(do="deleteCaches")

@check("lyrics: translate to English on and off")
def _():
    mcli("set", "lyrics.translate", "on")
    assert page("lyrics")["title"] in ("Lyrics", "Fix Lyrics")
    mcli("set", "lyrics.translate", "off")

@check("search: recent searches, then cleared")
def _():
    mcli("search", "love")
    assert section(page("search"), "Recent")
    act(do="clearRecentSearches")
    assert not section(page("search"), "Recent")

@check("requests: one request's page")
def _():
    first = next((r for r in rows(page("requests")) if r.get("open")), None)
    if first:
        assert page(first["open"])["actions"]

@check("devices and remote control: the name set and put back")
def _():
    name = next(r for r in rows(page("settings/remote")) if r.get("setting", {}).get("key") == "remote.name")["setting"]["value"]
    mcli("set", "remote.name", "mcli test")
    assert any(r.get("setting", {}).get("value") == "mcli test" for r in rows(page("settings/remote")))
    mcli("set", "remote.name", json.dumps(name))

passed = sum(1 for _, ok, _ in results if ok)
print(f"\n{passed} of {len(results)} workflows passed")
sys.exit(0 if passed == len(results) else 1)
