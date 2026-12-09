import io
import json
import sqlite3
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

from sonic import imports, taste


def library():
    db = sqlite3.connect(":memory:")
    db.executescript("""
        create table media_file (id text, title text, artist text, album text, album_id text,
            album_artist_id text, artist_id text, duration real, tags text);
    """)
    db.execute("insert into media_file values ('s1', 'Low Tide', 'The Lanterns', 'Glass Harbor', 'a1', 'ar1', 'ar1', 201.6, ?)",
               (json.dumps({"genre": [{"id": "g", "value": "Dream Pop"}]}),))
    db.execute("insert into media_file values ('s2', 'Paper Moons (Remastered)', 'Juniper Vale', 'Night Bus', 'a2', 'ar2', 'ar2', 180, '{}')")
    return imports.Library(db)


YOUTUBE = [
    {"header": "YouTube Music", "title": "Watched Low Tide", "titleUrl": "https://music.youtube.com/watch?v=abc",
     "subtitles": [{"name": "The Lanterns - Topic"}], "time": "2024-03-01T20:15:00.000Z"},
    {"header": "YouTube", "title": "Watched Paper Moons", "titleUrl": "https://www.youtube.com/watch?v=def",
     "subtitles": [{"name": "Juniper Vale - Topic"}], "time": "2024-03-02T08:00:00Z"},
    {"header": "YouTube", "title": "Watched How to fix a bike", "titleUrl": "https://www.youtube.com/watch?v=ghi",
     "subtitles": [{"name": "Bike Channel"}], "time": "2024-03-02T09:00:00Z"},
    {"header": "YouTube Music", "title": "Watched https://www.youtube.com/watch?v=gone", "time": "2024-03-03T09:00:00Z"},
    {"header": "YouTube Music", "title": "Watched Unknown Song", "subtitles": [{"name": "Somebody"}],
     "time": "2024-03-04T09:00:00Z"},
]

APPLE = """Album Name,Song Name,Artist Name,Event Start Timestamp,Event End Timestamp,Play Duration Milliseconds,Media Duration In Milliseconds,Event Type
Glass Harbor,Low Tide,The Lanterns,2023-06-01T10:00:00.000Z,2023-06-01T10:03:21.000Z,201000,201600,PLAY_END
Glass Harbor,Low Tide,The Lanterns,2023-06-01T10:05:00.000Z,2023-06-01T10:05:10.000Z,10000,201600,PLAY_END
"""

def html_cell(header, body, details=""):
    caption = f"<b>Details:</b><br>&emsp;{details}<br>" if details else ""
    return ('<div class="outer-cell mdl-cell mdl-cell--12-col mdl-shadow--2dp"><div class="mdl-grid">'
            f'<div class="header-cell mdl-cell mdl-cell--12-col"><p class="mdl-typography--title">{header}<br></p></div>'
            f'<div class="content-cell mdl-cell mdl-cell--6-col mdl-typography--body-1">{body}</div>'
            '<div class="content-cell mdl-cell mdl-cell--6-col mdl-typography--body-1 mdl-typography--text-right"></div>'
            f'<div class="content-cell mdl-cell mdl-cell--12-col mdl-typography--caption"><b>Products:</b><br>&emsp;YouTube<br>{caption}</div>'
            '</div></div>')


YOUTUBE_HTML = "<html><body>" + "".join([
    html_cell("YouTube Music", 'Watched&nbsp;<a href="https://music.youtube.com/watch?v=a">Low Tide</a><br>'
              '<a href="https://www.youtube.com/channel/x">The Lanterns - Topic</a><br>Mar 1, 2024, 3:15:00 PM EST<br>'),
    html_cell("YouTube", 'Watched&nbsp;<a href="https://www.youtube.com/watch?v=b">Juniper Vale - Paper Moons (Official Video)</a><br>'
              '<a href="https://www.youtube.com/channel/y">Night Bus Records</a><br>Mar 2, 2024, 8:00:00\u202fAM EST<br>'),
    html_cell("YouTube", 'Watched&nbsp;<a href="https://www.youtube.com/watch?v=c">Paper Moons, but every note is a cat</a><br>'
              '<a href="https://www.youtube.com/channel/z">Cat Covers</a><br>Mar 2, 2024, 9:00:00 AM EST<br>'),
    html_cell("YouTube", 'Watched&nbsp;<a href="https://www.youtube.com/watch?v=d">\u03a9\u03bc\u03ad\u03b3\u03b1</a><br>'
              '<a href="https://www.youtube.com/channel/w">\u0394\u03ad\u03bb\u03c4\u03b1</a><br>Mar 3, 2024, 9:00:00 AM EST<br>'),
    html_cell("YouTube", 'Watched&nbsp;<a href="https://www.youtube.com/watch?v=e">Buy a thing</a><br>Watched at 1:23 AM<br>'
              'Mar 4, 2024, 9:00:00 AM EST<br>', details="From Google Ads"),
]) + "</body></html>"

DAILY = """Country,Track Identifier,Date Played,Hours,Play Duration Milliseconds,Play Count,Track Description
US,1,20230702,"21, 22",400000,2,The Lanterns - Low Tide
"""


class Imports(unittest.TestCase):
    def test_youtube_keeps_music_only_and_matches_the_library(self):
        source, plays, counts = imports.read(json.dumps(YOUTUBE).encode(), "watch-history.json")
        self.assertEqual(source, "youtube")
        self.assertEqual(counts, {"read": 5, "notMusic": 1, "tooShort": 0})
        events, matched = imports.events(source, plays, library())
        self.assertEqual(matched, 2)                    # the bike video is not a song: gone
        self.assertEqual([(e["songID"], e["duration"]) for e in events], [("s1", 201), ("s2", 180), ("", imports.TYPICAL_SECONDS)])
        self.assertEqual(events[0]["coverArt"], "al-a1")
        self.assertEqual(events[0]["genre"], "Dream Pop")
        self.assertEqual(events[2]["artist"], "Somebody")

    def test_youtube_html_keeps_music_and_the_music_videos_the_library_has(self):
        source, plays, counts = imports.read(YOUTUBE_HTML.encode(), "Takeout/YouTube and YouTube Music/history/watch-history.html")
        self.assertEqual(source, "youtube")
        self.assertEqual(counts, {"read": 5, "notMusic": 1, "tooShort": 0})  # the advert
        self.assertEqual(plays[0]["title"], "Low Tide")              # "Watched&nbsp;" comes off like "Watched "
        self.assertEqual(plays[0]["at"], 1709324100.0)               # 3:15 PM EST = 20:15 UTC
        self.assertEqual(plays[1]["at"], 1709384400.0)               # the narrow no-break space before AM
        events, matched = imports.events(source, plays, library())
        # the music video of a library song counts; the cover video and the unknown video do not
        self.assertEqual([(e["songID"], e["title"]) for e in events], [("s1", "Low Tide"), ("s2", "Paper Moons (Remastered)")])
        self.assertEqual(matched, 2)

    def test_a_name_with_no_latin_letters_is_not_every_such_name(self):
        self.assertTrue(imports.key("\u03a9\u03bc\u03ad\u03b3\u03b1"))
        self.assertNotEqual(imports.key("\u03a9\u03bc\u03ad\u03b3\u03b1"), imports.key("\u0394\u03ad\u03bb\u03c4\u03b1"))
        self.assertEqual(imports.key("Beyonc\u00e9 Caf\u00e9"), imports.key("beyonce cafe"))
        db = library()
        self.assertIsNone(db.find("\u0394\u03ad\u03bb\u03c4\u03b1", "\u03a9\u03bc\u03ad\u03b3\u03b1"))

    def test_youtube_plays_run_until_the_next_entry_and_skips_are_passed_over(self):
        def entry(title, channel, at):
            return {"header": "YouTube Music", "title": f"Watched {title}", "subtitles": [{"name": channel}], "time": at}
        history = [                                     # newest first, as Takeout writes it
            entry("Unknown Song", "Somebody - Topic", "2024-03-01T20:20:00Z"),
            entry("Paper Moons", "Juniper Vale - Topic", "2024-03-01T20:18:30Z"),
            entry("Low Tide", "The Lanterns - Topic", "2024-03-01T20:18:20Z"),
            entry("Low Tide", "The Lanterns - Topic", "2024-03-01T20:10:00Z"),
            entry("Paper Moons", "Juniper Vale - Topic", "2024-03-01T20:10:00Z"),  # same second, began first
        ]
        source, plays, counts = imports.read(json.dumps(history).encode(), "watch-history.json")
        self.assertEqual(counts["tooShort"], 2)          # Low Tide after 10 s, Paper Moons at once
        events, _ = imports.events(source, plays, library())
        self.assertEqual([(e["title"], e["duration"]) for e in events],
                         [("Unknown Song", imports.TYPICAL_SECONDS), ("Paper Moons (Remastered)", 90), ("Low Tide", 201)])

    def test_a_video_played_in_youtube_music_is_read_like_a_music_video(self):
        history = [{"header": "YouTube Music", "title": "Watched Juniper Vale - Paper Moons (Official Video)",
                    "subtitles": [{"name": "JuniperValeVEVO"}], "time": "2024-03-01T20:00:00Z"}]
        source, plays, _ = imports.read(json.dumps(history).encode(), "watch-history.json")
        events, matched = imports.events(source, plays, library())
        self.assertEqual((matched, events[0]["songID"]), (1, "s2"))

    def test_a_remaster_in_brackets_is_the_same_song(self):
        self.assertEqual(imports.key("Paper Moons (2012 - Remaster)"), imports.key("Paper Moons"))
        self.assertEqual(imports.key("Paper Moons - 2012 Remaster"), imports.key("Paper Moons"))
        self.assertEqual(imports.key("Low Tide (2021 remaster)"), imports.key("Low Tide"))

    @mock.patch.dict(imports.ALIASES, {"othername": "testartist"})
    def test_a_remix_or_a_live_take_is_not_the_song_played(self):
        db = sqlite3.connect(":memory:")
        db.execute("create table media_file (id text, title text, artist text, album text, album_id text,"
                   " album_artist_id text, artist_id text, duration real, tags text)")
        rows = [
            # Navidrome lists the remix first; the album is filed under the artist's other name
            ("r1", "Paper Moons (Club remix)", "Test Artist", "Remixed"),
            ("g1", "Paper Moons", "Other Name", "First Album"),
            ("r2", "Low Light (Night remix)", "Test Artist", "Remixed"),
            ("l1", "Harbour Song (live at the Town Hall, 4/22/1982)", "Iron Meadow", "Live Rules"),
            ("p1", "Harbour Song", "Iron Meadow", "Harbour Song"),
            ("m1", "Field Lines (mono single)", "Paper Gulls", "The Singles Collection"),
            ("m2", "Field Lines", "Paper Gulls", "Second Album"),
            ("c1", "Have You Seen the Tide? (mono single)", "Paper Gulls", "The Singles Collection"),
            ("d1", "Low Tide", "The Lanterns", "Best Of"),
            ("d2", "Low Tide", "The Lanterns", "Glass Harbor"),
        ]
        for sid, title, artist, album in rows:
            db.execute("insert into media_file values (?, ?, ?, ?, ?, '', '', 200, '{}')", (sid, title, artist, album, "a" + sid))
        lib = imports.Library(db)

        def found(artist, title, album=None):
            song = lib.find(artist, title, album)
            return song["songID"] if song else None

        self.assertEqual(found("Test Artist", "Paper Moons", "First Album"), "g1")   # the album, under the other name
        self.assertEqual(found("Test Artist", "Paper Moons"), "g1")                  # the other name is the artist's
        self.assertIsNone(found("Test Artist", "Low Light", "First Album"))          # only the remix is here
        self.assertEqual(found("Test Artist", "Paper Moons (Club remix)"), "r1")
        self.assertEqual(found("Iron Meadow", "Harbour Song"), "p1")
        self.assertEqual(found("Iron Meadow", "Harbour Song (Live)"), "l1")
        self.assertEqual(found("Paper Gulls", "Field Lines"), "m2")                  # the plain one first
        self.assertEqual(found("Paper Gulls", "Have You Seen the Tide?"), "c1")      # mono is the same take
        self.assertEqual(found("The Lanterns", "Low Tide", "Glass Harbor"), "d2")
        self.assertEqual(imports.recording("Live Wires"), frozenset())
        self.assertEqual(imports.recording("Forever (Mono Mix)"), frozenset())
        self.assertEqual(imports.recording("Forever - Live at Wembley"), {"live"})
        self.assertEqual(imports.recording("F-L-Y (1991 Mix)"), {"mix"})

    def test_aliases_come_from_the_data_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "artist-aliases.json"
            self.assertEqual(imports.aliases(path), {})
            path.write_text(json.dumps({"Other Name": "Test Artist"}), encoding="utf-8")
            self.assertEqual(imports.aliases(path), {"othername": "testartist"})
            path.write_text("{not json", encoding="utf-8")
            with self.assertRaises(ValueError):
                imports.aliases(path)

    def test_takeout_times(self):
        self.assertEqual(imports.takeout_time("Aug 1, 2026, 8:23:17 PM EDT"), 1785630197.0)
        self.assertEqual(imports.takeout_time("1 Aug 2026, 20:23:17 CEST"), 1785608597.0)
        self.assertEqual(imports.takeout_time("Aug 1, 2026, 8:23:17 PM GMT+05:30"), 1785595997.0)
        self.assertIsNone(imports.takeout_time("Watched at 1:23 AM"))

    def test_apple_activity_counts_listens_and_drops_short_ones(self):
        source, plays, counts = imports.read(APPLE.encode(), "Apple Music Play Activity.csv")
        self.assertEqual((source, len(plays), counts["tooShort"]), ("apple", 1, 1))
        self.assertEqual(plays[0]["seconds"], 201)

    def test_apple_daily_expands_a_day_into_its_plays(self):
        source, plays, _ = imports.read(DAILY.encode(), "Apple Music - Play History Daily Tracks.csv")
        self.assertEqual((source, len(plays)), ("apple", 2))
        self.assertEqual([p["seconds"] for p in plays], [200, 200])
        self.assertEqual((plays[0]["artist"], plays[0]["title"]), ("The Lanterns", "Low Tide"))

    def test_apple_activity_with_no_artist_takes_it_from_the_rest_of_the_export(self):
        # Apple's own export since about 2023: no Artist Name; starts, lyrics and a paused song.
        activity = """Song Name,Album Name,Container Artist Name,Event Type,Event Start Timestamp,Event End Timestamp,Play Duration Milliseconds,Media Duration In Milliseconds,Start Position In Milliseconds,End Position In Milliseconds
Low Tide,Glass Harbor,,PLAY_START,2023-06-01T10:00:00.000Z,,0,201600,0,0
Low Tide,Glass Harbor,,PLAY_END,2023-06-01T10:00:00.000Z,2023-06-01T10:01:00.000Z,60000,201600,0,60000
Low Tide,Glass Harbor,,LYRIC_DISPLAY,2023-06-01T10:00:05.000Z,2023-06-01T10:00:55.000Z,50000,201600,0,0
Low Tide,Glass Harbor,,PLAY_END,2023-06-01T10:20:00.000Z,2023-06-01T10:22:21.000Z,141000,201600,60500,201600
Paper Moons (Remastered),Night Bus,,PLAY_END,2023-06-02T08:00:00.000Z,2023-06-02T08:00:20.000Z,20000,180000,0,20000
Paper Moons (Remastered),Night Bus,,PLAY_END,2023-06-02T08:05:00.000Z,2023-06-02T08:05:20.000Z,20000,180000,20000,40000
Paper Moons (Remastered),Night Bus,,PLAY_END,2023-06-03T09:00:00.000Z,2023-06-03T09:03:00.000Z,180000,180000,0,180000
Elsewhere,Somewhere,,PLAY_END,2023-06-04T09:00:00.000Z,2023-06-04T09:03:00.000Z,180000,180000,0,180000
"""
        daily = """Country,Track Identifier,Date Played,Hours,Play Duration Milliseconds,Play Count,Track Description
US,1,20230601,"9, 10",201000,1,The Lanterns - Low Tide
US,2,20230601,10,100000,1,Somebody Else - Low Tide
"""
        library_tracks = json.dumps([{"Title": "Paper Moons (Remastered)", "Artist": "Juniper Vale", "Album": "Night Bus",
                                      "Album Artist": "Juniper Vale"},
                                     {"Title": "Low Tide", "Artist": "The Lanterns", "Album": "Glass Harbor"}])
        inner = io.BytesIO()
        with zipfile.ZipFile(inner, "w") as z:
            z.writestr("Apple Music Activity/Apple Music Play Activity.csv", activity)
            z.writestr("Apple Music Activity/Apple Music - Play History Daily Tracks.csv", daily)
            tracks = io.BytesIO()
            with zipfile.ZipFile(tracks, "w") as t:
                t.writestr("Apple Music Library Tracks.json", library_tracks)
            z.writestr("Apple Music Activity/Apple Music Library Tracks.json.zip", tracks.getvalue())
        source, plays, counts = imports.read(inner.getvalue(), "Apple_Media_Services.zip")
        self.assertEqual(source, "apple")
        # Low Tide: one listen of 201 s (paused and taken up again), the start and the lyrics not plays;
        # two artists sang a Low Tide that hour, so the library's song on that album decides.
        # Paper Moons: two 20 s pieces of one listen make a play; the whole one another.
        self.assertEqual([(p["artist"], p["title"], p["seconds"]) for p in plays], [
            ("The Lanterns", "Low Tide", 201),
            ("Juniper Vale", "Paper Moons (Remastered)", 40),
            ("Juniper Vale", "Paper Moons (Remastered)", 180),
            ("Unknown Artist", "Elsewhere", 180),
        ])
        self.assertEqual((counts["notPlays"], counts["joined"], counts["tooShort"], counts["noArtist"]), (2, 2, 0, 1))
        events, matched = imports.events(source, plays, library())
        self.assertEqual((matched, events[0]["songID"], events[1]["songID"]), (3, "s1", "s2"))

    def test_apple_a_listen_dragged_along_is_one_and_never_longer_than_the_song(self):
        activity = """Song Name,Album Name,Artist Name,Event Type,Event Start Timestamp,Event End Timestamp,Play Duration Milliseconds,Media Duration In Milliseconds,Start Position In Milliseconds,End Position In Milliseconds,End Reason Type
Low Tide,Glass Harbor,The Lanterns,PLAY_END,2023-06-01T10:00:00.000Z,2023-06-01T10:01:00.000Z,60000,201600,0,60000,SCRUB_BEGIN
Low Tide,Glass Harbor,The Lanterns,PLAY_END,2023-06-01T10:01:02.000Z,2023-06-01T10:02:02.000Z,60000,201600,120000,180000,NATURAL_END_OF_TRACK
Low Tide,Glass Harbor,The Lanterns,PLAY_END,2023-06-02T03:00:00.000Z,2023-06-02T23:00:00.000Z,72000000,201600,0,50000,OTHER
"""
        _, plays, counts = imports.read(activity.encode(), "Apple Music Play Activity.csv")
        self.assertEqual([p["seconds"] for p in plays], [120, 201])
        self.assertEqual(counts["joined"], 1)

    def test_finds_the_history_inside_nested_zips(self):
        inner = io.BytesIO()
        with zipfile.ZipFile(inner, "w") as z:
            z.writestr("Apple Music Activity/Apple Music Play Activity.csv", APPLE)
        outer = io.BytesIO()
        with zipfile.ZipFile(outer, "w") as z:
            z.writestr("Apple_Media_Services.zip", inner.getvalue())
            z.writestr("Other/notes.txt", "nothing here")
        source, plays, _ = imports.read(outer.getvalue(), "export.zip")
        self.assertEqual((source, len(plays)), ("apple", 1))

    def test_the_same_file_twice_adds_nothing(self):
        store = taste.TasteStore.__new__(taste.TasteStore)
        taste.TasteStore.__init__(store, __import__("pathlib").Path(":memory:"))
        _, plays, _ = imports.read(json.dumps(YOUTUBE).encode(), "watch-history.json")
        events, _ = imports.events("youtube", plays, library())
        self.assertEqual(store.add("import-youtube", events)["added"], 3)
        self.assertEqual(store.add("import-youtube", events)["added"], 0)

    def test_spotify_extended_and_basic_histories(self):
        extended = [
            {"ts": "2022-05-01T20:03:21Z", "ms_played": 201000, "master_metadata_track_name": "Low Tide",
             "master_metadata_album_artist_name": "The Lanterns", "master_metadata_album_album_name": "Glass Harbor"},
            {"ts": "2022-05-01T20:04:00Z", "ms_played": 5000, "master_metadata_track_name": "Low Tide",
             "master_metadata_album_artist_name": "The Lanterns"},
            {"ts": "2022-05-02T08:00:00Z", "ms_played": 1800000, "episode_name": "A podcast"},
        ]
        source, plays, counts = imports.read(json.dumps(extended).encode(), "Streaming_History_Audio_2022.json")
        self.assertEqual((source, len(plays), counts["tooShort"]), ("spotify", 1, 1))
        self.assertEqual(plays[0]["seconds"], 201)
        self.assertEqual(plays[0]["at"], imports.when("2022-05-01T20:00:00Z"))
        basic = [{"endTime": "2021-03-04 10:05", "artistName": "Juniper Vale", "trackName": "Paper Moons", "msPlayed": 180000}]
        source, plays, _ = imports.read(json.dumps(basic).encode(), "StreamingHistory_music_0.json")
        events, matched = imports.events(source, plays, library())
        self.assertEqual((source, matched, events[0]["songID"]), ("spotify", 1, "s2"))

    def test_anything_else_is_refused(self):
        with self.assertRaises(imports.Unreadable):
            imports.read(b"just some text", "notes.txt")


if __name__ == "__main__":
    unittest.main()
