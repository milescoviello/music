"""Every model's from_json: the camelCase mappings, missing fields, and the raw dict kept aside."""

from music_cli.models import (Album, Artist, Device, Event, LyricLine, Lyrics, NowPlaying,
                              Playlist, SearchResults, Song)

SONG = {
    "id": "s1", "title": "Silver Ferry", "artist": "The Paper Lamps", "album": "Harbour Lights",
    "albumId": "al1", "artistId": "ar1", "duration": 214, "track": 3, "year": 2019,
    "coverArt": "cover-1", "suffix": "flac", "bitRate": 1103,
}


def test_song_maps_camel_case_and_keeps_raw():
    song = Song.from_json(SONG)
    assert song.id == "s1" and song.title == "Silver Ferry"
    assert song.album_id == "al1" and song.artist_id == "ar1"
    assert song.duration == 214 and song.track == 3 and song.year == 2019
    assert song.cover_art == "cover-1" and song.suffix == "flac" and song.bit_rate == 1103
    assert song.raw is SONG


def test_song_tolerates_missing_fields():
    song = Song.from_json({"id": "s2"})
    assert song == Song(id="s2", title="", raw={"id": "s2"})
    assert Song.from_json({}).id == ""


def test_song_uses_display_artist_when_plain_artist_missing():
    assert Song.from_json({"id": "s3", "displayArtist": "Someone Feat. Another"}).artist == "Someone Feat. Another"


def test_album_from_list_and_detail_with_songs():
    album = Album.from_json({"id": "al1", "name": "Harbour Lights", "artist": "The Paper Lamps",
                             "artistId": "ar1", "year": 2019, "songCount": 9, "duration": 2100,
                             "coverArt": "cover-1", "song": [SONG]})
    assert album.song_count == 9 and album.duration == 2100
    assert [s.id for s in album.songs] == ["s1"]
    assert Album.from_json({"name": "X"}).name == "X"          # missing id tolerated


def test_artist_detail_carries_its_albums():
    artist = Artist.from_json({"id": "ar1", "name": "The Paper Lamps", "albumCount": 2,
                               "coverArt": "cover-1",
                               "album": [{"id": "al1", "name": "Harbour Lights"},
                                         {"id": "al2", "name": "Night Waves"}]})
    assert artist.album_count == 2
    assert [a.id for a in artist.albums] == ["al1", "al2"]
    assert Artist.from_json({"id": "ar2"}).albums == []


def test_playlist_detail_carries_its_entries():
    playlist = Playlist.from_json({"id": "pl1", "name": "For Rain", "songCount": 1, "duration": 214,
                                   "owner": "milescoviello", "coverArt": "",
                                   "entry": [SONG]})
    assert playlist.song_count == 1 and playlist.owner == "milescoviello"
    assert [s.id for s in playlist.songs] == ["s1"]


DEVICE = {"id": "d1", "name": "Desk", "kind": "linux", "online": True, "playing": True,
          "song": {"id": "s1", "title": "Silver Ferry"}, "elapsed": 12.5, "volume": 80,
          "lastSeen": 1796672846.1}


def test_device_maps_and_tolerates_no_song():
    device = Device.from_json(DEVICE)
    assert device.online and device.playing and device.elapsed == 12.5 and device.volume == 80
    assert device.song is not None and device.song.id == "s1"
    assert device.last_seen == 1796672846.1
    quiet = Device.from_json({"id": "d2", "name": "Away", "song": None, "volume": None})
    assert quiet.song is None and quiet.volume == 0 and not quiet.online


NOW = {
    "playing": True,
    "device": DEVICE,
    "session": {
        "elapsed": 30.0, "isPlaying": True,
        "queue": {"position": 1, "repeatMode": "all", "songs": [
            {"id": "s0", "title": "Harbour Line"},
            {"id": "s1", "title": "Silver Ferry"},
        ]},
    },
}


def test_now_playing_reads_the_session():
    now = NowPlaying.from_json(NOW)
    assert now.playing and now.device is not None and now.device.id == "d1"
    assert [s.id for s in now.queue] == ["s0", "s1"]
    assert now.position == 1 and now.elapsed == 30.0 and now.repeat_mode == "all"


def test_now_playing_without_a_session():
    now = NowPlaying.from_json({"playing": False, "device": None})
    assert not now.playing and now.device is None and now.queue == [] and now.position == 0


def test_queue_endpoint_answers_with_the_session_itself():
    session = {"isPlaying": False, "elapsed": 5.0,
               "queue": {"position": 0, "repeatMode": "off", "songs": [{"id": "s9", "title": "Late Train"}]}}
    now = NowPlaying.from_json(session)
    assert not now.playing and [s.id for s in now.queue] == ["s9"]
    assert now.position == 0 and now.repeat_mode == "off" and now.elapsed == 5.0


LYRICS = {"items": [
    {"lang": "xxx", "synced": True, "line": [{"start": 24720, "value": "First line"},
                                             {"start": 27620, "value": "Second"},
                                             {"value": "Untimed"}]},
    {"lang": "eng", "synced": True, "line": [{"start": 24720, "value": "Translated line"}]},
]}


def test_lyrics_seconds_and_translation():
    lyrics = Lyrics.from_json(LYRICS)
    assert lyrics.synced
    assert lyrics.lines == [LyricLine(24.72, "First line"), LyricLine(27.62, "Second"), LyricLine(None, "Untimed")]
    assert lyrics.translation == [LyricLine(24.72, "Translated line")]
    assert Lyrics.from_json({"items": []}).lines == []
    assert not Lyrics.from_json({}).synced


def test_search_results_split_the_three_kinds():
    results = SearchResults.from_json({
        "songs": [SONG],
        "albums": [{"id": "al1", "name": "Harbour Lights"}],
        "artists": [{"id": "ar1", "name": "The Paper Lamps", "albumCount": 2}],
    })
    assert [s.id for s in results.songs] == ["s1"]
    assert [a.id for a in results.albums] == ["al1"]
    assert results.artists[0].album_count == 2
    assert SearchResults.from_json({}) == SearchResults()


def test_event_keeps_type_at_and_data():
    event = Event.from_json({"id": 12, "type": "playback.started", "at": 1796672807.68,
                             "data": {"song": "Silver Ferry"}})
    assert event.type == "playback.started" and event.at == 1796672807.68
    assert event.data == {"song": "Silver Ferry"}
    assert Event.from_json({}).type == "" and Event.from_json({}).data == {}