import io
import json
import sqlite3
import unittest
import zipfile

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
