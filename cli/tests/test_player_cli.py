"""The player's commands: query resolution against a mocked client, and `music here` status."""

from __future__ import annotations

import json
import time

import pytest
from typer.testing import CliRunner

from music_cli import cli as root
from music_cli.models import Album, Playlist, SearchResults, Song
from music_cli.player import cli as player_cli
from music_cli.player.control import Playback
from test_player_control import FakeMpv

runner = CliRunner()


class FakeClient:
    def __init__(self):
        self.s = [Song(id=f"s{i}", title=f"Song {i}") for i in range(3)]

    def search(self, query, limit=20):
        return SearchResults(songs=self.s)

    def starred(self, limit=50):
        return [Song(id="star1", title="Starred")]

    def playlists(self):
        return [Playlist(id="p1", name="Chill")]

    def playlist(self, playlist_id):
        return Playlist(id=playlist_id, name="Chill", songs=[Song(id="c1", title="Cool")])


def test_search_resolves_a_query():
    songs = player_cli.songs_for(FakeClient(), "something")
    assert songs[0].title == "Song 0" and len(songs) == 3


def test_liked_resolves_to_starred():
    songs = player_cli.songs_for(FakeClient(), "", liked=True)
    assert songs[0].id == "star1"


def test_album_resolves_by_name():
    class Client(FakeClient):
        def search(self, query, limit=20):
            results = SearchResults()
            results.albums = [Album(id="a1", name="Fresh Air")]
            return results

        def album(self, album_id):
            class A:
                songs = [Song(id="x1", title="Track")]
            return A()

    songs = player_cli.songs_for(Client(), "fresh air", album="fresh air")
    assert songs[0].id == "x1"
    assert player_cli.songs_for(Client(), "", album="nope") == []


def test_playlist_resolves_by_name():
    songs = player_cli.songs_for(FakeClient(), "", playlist="chill")
    assert songs[0].id == "c1"
    assert player_cli.songs_for(FakeClient(), "", playlist="nope") == []


def test_here_status_reads_the_last_state(tmp_path, monkeypatch):
    path = tmp_path / "here.json"
    monkeypatch.setattr(player_cli, "STATE_PATH", path)
    playback = Playback(FakeMpv())
    playback.play([Song(id="s1", title="One", artist="Someone", duration=100)])
    player_cli._write_state(playback)
    result = runner.invoke(root.app, ["here"])
    assert result.exit_code == 0
    assert "One" in result.output and "Someone" in result.output
    state = json.loads(path.read_text())
    state["at"] = time.time() - 999
    path.write_text(json.dumps(state))
    result = runner.invoke(root.app, ["here"])
    assert "nothing playing here" in result.output


def test_daemon_wires_the_link_to_state_changes():
    """The daemon's playback publishes state+now on every change (no server here: the fake one)."""
    published = []

    class Client:
        def stream_url(self, song_id):
            return f"http://fake/v2/songs/{song_id}/stream"

        def auth_headers(self):
            return {}

    from music_cli.player.link import DeviceLink
    playback = Playback(FakeMpv())
    link = DeviceLink(Client(), "d1", "test")
    link.playback = playback
    link.playback.on_change = lambda change: published.append("state")
    playback.play([Song(id="s1", title="One")])
    assert published == ["state"]