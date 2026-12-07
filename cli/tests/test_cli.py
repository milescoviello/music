"""The CLI's own tests: Typer's CliRunner with a mocked SonicClient (cli_support).  Nothing here touches a server."""

from __future__ import annotations

import json

import pytest

from music_cli import config as cfg_mod
from music_cli.api import SonicError
from music_cli.cli import app
from music_cli import commands as C
from music_cli.commands import configure, events, library, playback
from cli_support import (device, mock_client, now_playing, patched, playlist_obj, results, runner, song)

r = runner()


def test_help_lists_commands():
    res = r.invoke(app, ["--help"])
    assert res.exit_code == 0
    for name in ("now", "play", "queue", "search", "lyrics", "like", "rate", "playlists", "history", "stats",
                 "status", "events", "config", "devices", "radio", "liked", "seek", "volume", "tui"):
        assert name in res.output


# --- config --------------------------------------------------------------------

def test_config_shows_masked_key(monkeypatch):
    monkeypatch.setattr(cfg_mod, "load", lambda: cfg_mod.Config(server="http://h:8650", key="smk_secret123",
                                                                device_name="my laptop"))
    res = r.invoke(app, ["config"])
    assert res.exit_code == 0
    assert "http://h:8650" in res.output
    assert "smk_sec…" in res.output
    assert "secret123" not in res.output
    assert "my laptop" in res.output


def test_config_saves_what_is_given(monkeypatch):
    saved = {}
    monkeypatch.setattr(cfg_mod, "load", lambda: cfg_mod.Config(server="http://old", key="smk_old"))
    monkeypatch.setattr(cfg_mod, "save", lambda c, path=None: saved.update(server=c.server, key=c.key))
    res = r.invoke(app, ["config", "--server", "http://new:1/", "--key", "smk_new"])
    assert res.exit_code == 0
    assert saved == {"server": "http://new:1", "key": "smk_new"}
    assert "saved to" in res.output


def test_config_unconfigured_hint(monkeypatch):
    monkeypatch.setattr(cfg_mod, "load", lambda: cfg_mod.Config())
    res = r.invoke(app, ["config"])
    assert res.exit_code == 0
    assert "run `music config --server" in res.output


# --- now -----------------------------------------------------------------------

def test_now_shows_song_and_progress(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing(position=0, elapsed=100.0,
                                          queue=[song(), song("s2", "Second", "Someone")],
                                          dev=device(song_obj=song()))
    res = r.invoke(app, ["now"])
    assert res.exit_code == 0
    assert "Fake Song" in res.output
    assert "Nobody" in res.output
    assert "playing" in res.output
    assert "1:40 / 3:20" in res.output
    assert "█" in res.output
    assert "test phone" in res.output


def test_now_paused(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing(playing=False, elapsed=10.0)
    res = r.invoke(app, ["now"])
    assert "paused" in res.output


def test_now_nothing_playing(monkeypatch):
    client = patched(monkeypatch, mock_client())
    from music_cli.models import NowPlaying
    client.now.return_value = NowPlaying(playing=False)
    res = r.invoke(app, ["now"])
    assert res.exit_code == 0
    assert "nothing playing" in res.output


def test_now_json(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing(position=0, elapsed=5.0)
    res = r.invoke(app, ["--json", "now"])
    data = json.loads(res.output)
    assert data["playing"] is True
    assert data["queue"][0]["title"] == "Fake Song"
    assert "raw" not in data["queue"][0]


def test_unconfigured_message(monkeypatch):
    monkeypatch.setattr(cfg_mod, "load", lambda: cfg_mod.Config())
    res = r.invoke(app, ["now"])
    assert res.exit_code == 1
    assert "music config" in res.output + res.stderr


# --- devices ---------------------------------------------------------------------

def test_devices_table(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.devices.return_value = [device("d1", "phone", song_obj=song()), device("d2", "desktop", playing=False)]
    res = r.invoke(app, ["devices"])
    assert res.exit_code == 0
    assert "phone" in res.output and "d1" in res.output
    assert "desktop" in res.output
    assert "Fake Song" in res.output


# --- play --------------------------------------------------------------------------

def test_play_query_plays_best_song(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song("s1", "A"), song("s2", "B")])
    res = r.invoke(app, ["play", "anything"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("song", id="s1", device=None, shuffle=False)
    assert "playing" in res.output and "A" in res.output


def test_play_no_match(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results()
    res = r.invoke(app, ["play", "zzz"])
    assert res.exit_code == 1
    assert "nothing found" in res.output + res.stderr
    client.play.assert_not_called()


def test_play_needs_something(monkeypatch):
    client = patched(monkeypatch, mock_client())
    res = r.invoke(app, ["play"])
    assert res.exit_code == 1
    assert "play what?" in res.output + res.stderr


def test_play_album_by_name(monkeypatch):
    from music_cli.models import Album
    client = patched(monkeypatch, mock_client())
    client.album.side_effect = SonicError(404, "no such album")  # a name is not an id
    client.albums.return_value = [Album(id="al1", name="Greatest Hits", artist="Nobody"),
                                  Album(id="al2", name="Other Thing")]
    res = r.invoke(app, ["play", "--album", "greatest hits"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("album", id="al1", device=None, shuffle=False)


def test_play_album_by_id(monkeypatch):
    from music_cli.models import Album
    client = patched(monkeypatch, mock_client())
    client.album.return_value = Album(id="al9", name="By Id")
    res = r.invoke(app, ["play", "--album", "al9"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("album", id="al9", device=None, shuffle=False)


def test_play_artist_and_playlist_and_shuffle(monkeypatch):
    from music_cli.models import Artist
    client = patched(monkeypatch, mock_client())
    client.artists.return_value = [Artist(id="ar1", name="The Band")]
    res = r.invoke(app, ["play", "--artist", "the band", "--shuffle"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("artist", id="ar1", device=None, shuffle=True)

    client.reset_mock()
    client.playlist.side_effect = SonicError(404, "no such playlist")
    client.playlists.return_value = [playlist_obj("pl1", "Road trip vol 2")]
    res = r.invoke(app, ["play", "--playlist", "road"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("playlist", id="pl1", device=None, shuffle=False)


def test_play_playlist_unknown(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.playlists.return_value = [playlist_obj("pl1", "Road trip")]
    client.playlist.side_effect = SonicError(404, "nope")
    res = r.invoke(app, ["play", "--playlist", "missing"])
    assert res.exit_code == 1
    assert "no playlist matching" in res.output + res.stderr


def test_play_device_and_radio_and_liked(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.devices.return_value = [device("d1", "kitchen"), device("d2", "KITCHEN SIDE")]
    client.search.return_value = results(songs=[song()])
    res = r.invoke(app, ["play", "x", "--device", "kitchen"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("song", id="s1", device="d1", shuffle=False)

    client.reset_mock()
    res = r.invoke(app, ["radio", "jazz"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("radio", query="jazz", device=None)

    client.reset_mock()
    res = r.invoke(app, ["liked"])
    assert res.exit_code == 0
    client.play.assert_called_once_with("liked", device=None)


def test_play_query_and_kind_conflict(monkeypatch):
    client = patched(monkeypatch, mock_client())
    res = r.invoke(app, ["play", "x", "--album", "y"])
    assert res.exit_code == 1
    assert "not both" in res.output + res.stderr


# --- transport -----------------------------------------------------------------------

@pytest.mark.parametrize("cmd,action", [("pause", "pause"), ("resume", "play"), ("toggle", "toggle"),
                                        ("next", "next"), ("prev", "previous")])
def test_transport_buttons(monkeypatch, cmd, action):
    client = patched(monkeypatch, mock_client())
    res = r.invoke(app, [cmd])
    assert res.exit_code == 0
    client.control.assert_called_once_with(action, device=None, value=None)


def test_transport_with_device(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.devices.return_value = [device("d1", "phone")]
    res = r.invoke(app, ["pause", "--device", "phone"])
    assert res.exit_code == 0
    client.control.assert_called_once_with("pause", device="d1", value=None)


def test_transport_unknown_device(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.devices.return_value = [device("d1", "phone")]
    res = r.invoke(app, ["pause", "--device", "nope"])
    assert res.exit_code == 1
    assert "no device matching" in res.output + res.stderr


@pytest.mark.parametrize("when,want", [("+10", 10.0), ("-10", -10.0), ("1:23", 83.0), ("1:02:03", 3723.0),
                                       ("90", 90.0)])
def test_seek_parses(monkeypatch, when, want):
    client = patched(monkeypatch, mock_client())
    res = r.invoke(app, ["seek", when])
    assert res.exit_code == 0
    client.control.assert_called_once_with("seek", device=None, value=want)


def test_seek_garbage(monkeypatch):
    client = patched(monkeypatch, mock_client())
    res = r.invoke(app, ["seek", "soon"])
    assert res.exit_code == 1
    assert "cannot read the time" in res.output + res.stderr


def test_volume_absolute(monkeypatch):
    client = patched(monkeypatch, mock_client())
    res = r.invoke(app, ["volume", "75"])
    assert res.exit_code == 0
    client.control.assert_called_once_with("volume", device=None, value=75.0)


def test_volume_relative_uses_playing_device(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.devices.return_value = [device("d1", "phone", volume=40), device("d2", "tv", playing=False, volume=10)]
    res = r.invoke(app, ["volume", "+5"])
    assert res.exit_code == 0
    client.control.assert_called_once_with("volume", device="d1", value=45.0)


def test_volume_relative_clamps(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.devices.return_value = [device("d1", "phone", playing=True, volume=2)]
    res = r.invoke(app, ["volume", "-5"])
    assert res.exit_code == 0
    client.control.assert_called_once_with("volume", device="d1", value=0.0)


# --- queue ----------------------------------------------------------------------------

def test_queue_shows_and_marks_current(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.queue.return_value = now_playing(position=1, elapsed=30.0,
                                            queue=[song("s1", "First"), song("s2", "Second"), song("s3", "Third")])
    res = r.invoke(app, ["queue"])
    assert res.exit_code == 0
    assert "First" in res.output and "Third" in res.output
    assert "▶" in res.output
    client.queue.assert_called_once_with(None)


def test_queue_empty(monkeypatch):
    client = patched(monkeypatch, mock_client())
    from music_cli.models import NowPlaying
    client.queue.return_value = NowPlaying(playing=False)
    res = r.invoke(app, ["queue"])
    assert "empty" in res.output


def test_queue_add(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song()])
    res = r.invoke(app, ["queue", "add", "fake"])
    assert res.exit_code == 0
    client.enqueue.assert_called_once_with(["s1"], next=False)
    assert "added" in res.output

    client.reset_mock()
    res = r.invoke(app, ["queue", "add", "fake", "--next"])
    assert res.exit_code == 0
    client.enqueue.assert_called_once_with(["s1"], next=True)


# --- search ------------------------------------------------------------------------------

def test_search_all_sections(monkeypatch):
    from music_cli.models import Album, Artist
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song()], albums=[Album(id="a", name="Alb", artist="Nobody")],
                                         artists=[Artist(id="r", name="Nobody")])
    res = r.invoke(app, ["search", "fake"])
    assert res.exit_code == 0
    client.search.assert_called_once_with("fake", 20)
    assert "Fake Song" in res.output and "Alb" in res.output and "Nobody" in res.output


def test_search_only_songs_and_limit(monkeypatch):
    from music_cli.models import Artist
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song()], artists=[Artist(id="r", name="Nobody")])
    res = r.invoke(app, ["search", "fake", "--songs", "--limit", "3"])
    assert res.exit_code == 0
    client.search.assert_called_once_with("fake", 3)
    assert "Fake Song" in res.output
    assert "artists" not in res.output.lower()


# --- lyrics -------------------------------------------------------------------------------

def test_lyrics_prints_lines(monkeypatch):
    from music_cli.models import LyricLine, Lyrics
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    client.lyrics.return_value = Lyrics(synced=True, lines=[LyricLine(0.0, "hello"), LyricLine(10.0, "world")])
    res = r.invoke(app, ["lyrics"])
    assert res.exit_code == 0
    assert "hello" in res.output and "world" in res.output
    client.lyrics.assert_called_once_with("s1")


def test_lyrics_none(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    client.lyrics.return_value = None
    res = r.invoke(app, ["lyrics"])
    assert res.exit_code == 1
    assert "no lyrics" in res.output + res.stderr


def test_lyrics_follow_prints_as_sung(monkeypatch):
    from music_cli.models import LyricLine, Lyrics
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    data = Lyrics(synced=True, lines=[LyricLine(0.0, "one"), LyricLine(60.0, "two"), LyricLine(None, "tail")])
    client.lyrics.return_value = data
    client.now.side_effect = [now_playing(), now_playing(elapsed=0.0), now_playing(elapsed=65.0)]
    slept = []

    def fake_sleep(s):
        slept.append(s)
        if len(slept) >= 2:
            raise KeyboardInterrupt

    monkeypatch.setattr(library, "_sleep", fake_sleep)
    res = r.invoke(app, ["lyrics", "--follow"])
    assert res.exit_code == 0
    assert "one" in res.output
    assert "two" in res.output
    assert "tail" not in res.output  # unsynced lines are not sung
    assert len(slept) <= 2


def test_lyrics_follow_stops_on_song_change(monkeypatch):
    from music_cli.models import LyricLine, Lyrics
    client = patched(monkeypatch, mock_client())
    data = Lyrics(synced=True, lines=[LyricLine(0.0, "one")])
    client.lyrics.return_value = data
    client.now.side_effect = [now_playing(), now_playing(position=0, elapsed=0.0, queue=[song("sX", "Other"), song()])]
    monkeypatch.setattr(library, "_sleep", lambda s: None)
    res = r.invoke(app, ["lyrics", "--follow"])
    assert "song changed" in res.output


# --- like / rate ----------------------------------------------------------------------------

def test_like_current_song(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    res = r.invoke(app, ["like"])
    assert res.exit_code == 0
    client.like.assert_called_once_with("s1")


def test_like_by_query(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song("s9", "Found")])
    res = r.invoke(app, ["like", "found"])
    assert res.exit_code == 0
    client.like.assert_called_once_with("s9")


def test_unlike(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    res = r.invoke(app, ["unlike"])
    assert res.exit_code == 0
    client.unlike.assert_called_once_with("s1")


def test_rate(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    res = r.invoke(app, ["rate", "4"])
    assert res.exit_code == 0
    client.rate.assert_called_once_with("s1", 4)


def test_rate_out_of_range(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.now.return_value = now_playing()
    res = r.invoke(app, ["rate", "9"])
    assert res.exit_code == 1
    client.rate.assert_not_called()


# --- playlists / history / stats / status ---------------------------------------------------

def test_playlists_table(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.playlists.return_value = [playlist_obj("pl1", "Road trip"), playlist_obj("pl2", "Chill")]
    res = r.invoke(app, ["playlists"])
    assert res.exit_code == 0
    assert "Road trip" in res.output and "Chill" in res.output


def test_playlist_by_name_shows_songs(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.playlists.return_value = [playlist_obj("pl1", "Road trip")]
    client.playlist.return_value = playlist_obj("pl1", "Road trip", songs=[song()])
    res = r.invoke(app, ["playlist", "road"])
    assert res.exit_code == 0
    client.playlist.assert_called_once_with("pl1")
    assert "Fake Song" in res.output


def test_history(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.history.return_value = [{"at": 0.0, "song": {"id": "s1", "title": "Fake Song", "artist": "Nobody"},
                                    "source": "cli"}]
    res = r.invoke(app, ["history", "--limit", "5"])
    assert res.exit_code == 0
    client.history.assert_called_once_with(5)
    assert "Fake Song" in res.output


def test_stats(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.stats.return_value = {"period": "week", "plays": 30, "minutes": 120, "artists": 5, "songs": 20,
                                 "topArtists": [{"name": "Nobody", "plays": 10, "minutes": 40}],
                                 "topSongs": [{"title": "Fake Song", "artist": "Nobody", "plays": 7}]}
    res = r.invoke(app, ["stats"])
    assert res.exit_code == 0
    assert "30 plays" in res.output
    assert "Nobody" in res.output


def test_status(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.status.return_value = {"server": "mine", "sonic": {"tracks": 100, "analysed": 99, "failed": 1,
                                                              "analysing": False},
                                  "navidrome": {"url": "http://nd", "signedIn": True}}
    res = r.invoke(app, ["status"])
    assert res.exit_code == 0
    assert "tracks: 100" in res.output
    assert "navidrome" in res.output


# --- events --------------------------------------------------------------------------------

def test_events_lines(monkeypatch):
    from music_cli.models import Event
    client = patched(monkeypatch, mock_client())
    client.events.return_value = iter([Event(type="playback.started", at=0.0, data={"x": 1}),
                                       Event(type="device.online", at=1.0)])
    res = r.invoke(app, ["events"])
    assert res.exit_code == 0
    assert "playback.started" in res.output
    assert "device.online" in res.output
    client.events.assert_called_once_with(None)


def test_events_types_filter(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.events.return_value = iter([])
    res = r.invoke(app, ["events", "--type", "playback.started", "--type", "like.added"])
    assert res.exit_code == 0
    client.events.assert_called_once_with(["playback.started", "like.added"])


def test_events_error_friendly(monkeypatch):
    from music_cli.models import Event
    client = patched(monkeypatch, mock_client())

    def boom(types):
        yield Event(type="x", at=0.0)
        raise SonicError(403, "key needs read scope")

    client.events.side_effect = boom
    res = r.invoke(app, ["events"])
    assert "read" in res.output + res.stderr


# --- friendly errors --------------------------------------------------------------------------

def test_friendly_unreachable():
    assert C.friendly(SonicError(0, "connection refused")) == "cannot reach the server: connection refused"


def test_friendly_scope():
    msg = C.friendly(SonicError(403, "key is missing scope 'play'"))
    assert "play" in msg and "scope" in msg


def test_friendly_not_found():
    assert C.friendly(SonicError(404, "no such song")) == "not found: no such song"

def test_play_json_prints_the_answer(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song()])
    client.play.return_value = {"ok": True, "song": "s1"}
    res = r.invoke(app, ["--json", "play", "fake"])
    assert res.exit_code == 0
    assert json.loads(res.output) == {"ok": True, "song": "s1"}


def test_pause_json_prints_the_answer(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.control.return_value = {"playing": False}
    res = r.invoke(app, ["--json", "pause"])
    assert res.exit_code == 0
    assert json.loads(res.output) == {"playing": False}


def test_queue_add_json(monkeypatch):
    client = patched(monkeypatch, mock_client())
    client.search.return_value = results(songs=[song()])
    client.enqueue.return_value = {"count": 2}
    res = r.invoke(app, ["--json", "queue", "add", "fake"])
    assert res.exit_code == 0
    assert json.loads(res.output) == {"count": 2}
