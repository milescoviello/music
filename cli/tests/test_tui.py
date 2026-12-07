"""Tests for `music tui`: a fake SonicClient (made-up data, recorded calls) driven through Textual's pilot.

Nothing here reaches the real server; play/control/enqueue are only ever seen by the fake.
"""

from __future__ import annotations

import asyncio

from music_cli.api import SonicError
from music_cli.models import (
    Album,
    Artist,
    Device,
    Event,
    Lyrics,
    LyricLine,
    NowPlaying,
    Playlist,
    SearchResults,
    Song,
)
from music_cli.tui.app import MusicApp
from music_cli.tui.panes import LibraryTree, LyricsPane, PlayerBar, QueuePane, fmt
from textual.widgets import ProgressBar, Tree


def song(sid: str = "s1", title: str = "Test Song", duration: int = 200) -> Song:
    return Song(id=sid, title=title, artist="Some Artist", album="Some Album", duration=duration)


class FakeClient:
    """Stands in for SonicClient: made-up data, recorded calls, event batches you feed it."""

    def __init__(self) -> None:
        self.now_state = NowPlaying(playing=False)
        self.devices_list: list[Device] = []
        self.artists_list: list[Artist] = []
        self.artist_detail: dict[str, Artist] = {}
        self.playlists_list: list[Playlist] = []
        self.playlist_detail: dict[str, Playlist] = {}
        self.album_detail: dict[str, Album] = {}
        self.starred_list: list[Song] = []
        self.search_result = SearchResults()
        self.lyrics_result: Lyrics | None = None
        self.play_calls: list[tuple] = []
        self.control_calls: list[tuple] = []
        self.enqueue_calls: list[tuple] = []
        self.search_calls: list[str] = []
        self.event_batches: list[list[Event]] = []
        self.event_calls = 0
        self.fail_control: SonicError | None = None

    def now(self) -> NowPlaying:
        return self.now_state

    def devices(self) -> list[Device]:
        return list(self.devices_list)

    def artists(self) -> list[Artist]:
        return list(self.artists_list)

    def artist(self, id: str) -> Artist:
        return self.artist_detail[id]

    def playlists(self) -> list[Playlist]:
        return list(self.playlists_list)

    def playlist(self, id: str) -> Playlist:
        return self.playlist_detail[id]

    def album(self, id: str) -> Album:
        return self.album_detail[id]

    def starred(self) -> list[Song]:
        return list(self.starred_list)

    def search(self, query: str, limit: int = 20) -> SearchResults:
        self.search_calls.append(query)
        return self.search_result

    def lyrics(self, song_id: str) -> Lyrics | None:
        return self.lyrics_result

    def play(self, kind: str, id: str | None = None, query: str | None = None,
             device: str | None = None, shuffle: bool = False) -> dict:
        self.play_calls.append((kind, id, device))
        return {}

    def control(self, action: str, device: str | None = None, value: float | None = None) -> dict:
        self.control_calls.append((action, device, value))
        if self.fail_control is not None:
            raise self.fail_control
        return {}

    def enqueue(self, song_ids: list[str], next: bool = False, device: str | None = None) -> dict:
        self.enqueue_calls.append((list(song_ids), device))
        return {}

    def events(self, types: list[str] | None = None):
        self.event_calls += 1
        batch = self.event_batches.pop(0) if self.event_batches else []
        return iter(batch)


async def _wait_for(cond, timeout: float = 3.0) -> None:
    """Wait for a condition the app's workers will meet, yielding to the loop."""
    loop = asyncio.get_running_loop()
    deadline = loop.time() + timeout
    while not cond():
        if loop.time() > deadline:
            raise AssertionError("condition not met in time")
        await asyncio.sleep(0.01)


def _elapsed_of(time_text: str) -> int:
    """The seconds part of "0:31 / 3:20"."""
    minutes, seconds = time_text.split(" /")[0].split(":")
    return int(minutes) * 60 + int(seconds)


def _playing_client(elapsed: float = 30.0) -> FakeClient:
    client = FakeClient()
    client.now_state = NowPlaying(
        playing=True,
        device=Device(id="d1", name="Phone", kind="iphone", online=True, volume=80),
        queue=[song()],
        position=0,
        elapsed=elapsed,
    )
    return client


async def test_bar_shows_what_plays():
    client = _playing_client()
    app = MusicApp(client)
    async with app.run_test() as pilot:
        bar = app.query_one(PlayerBar)
        await _wait_for(lambda: "Test Song" in bar.title_text)
        assert "Some Artist" in bar.title_text
        assert "Some Album" in bar.title_text
        assert bar.time_text == "0:30 / 3:20"
        assert bar.device_text == "@ Phone"
        assert app.volume == 80  # taken from the device that reports it
        progress = app.query_one("#np-progress", ProgressBar)
        await _wait_for(lambda: progress.total == 200 and progress.progress == 30)


async def test_time_moves_between_polls():
    client = _playing_client(elapsed=59.0)
    app = MusicApp(client)
    async with app.run_test() as pilot:
        bar = app.query_one(PlayerBar)
        await _wait_for(lambda: "Test Song" in bar.title_text)
        app._tick()
        assert _elapsed_of(bar.time_text) == 60
        app._tick()
        assert _elapsed_of(bar.time_text) == 61
        # the bar never runs past the song's length
        client.now_state.elapsed = 199.0
        app._tick()
        assert _elapsed_of(bar.time_text) == 200
        app._tick()
        assert _elapsed_of(bar.time_text) == 200


async def test_server_error_shows_instead_of_crashing():
    client = _playing_client()
    client.fail_control = SonicError(403, "this key cannot play")
    app = MusicApp(client)
    async with app.run_test() as pilot:
        bar = app.query_one(PlayerBar)
        await _wait_for(lambda: "Test Song" in bar.title_text)
        await pilot.press("n")
        await _wait_for(lambda: "cannot play" in bar.status_text)
        assert client.control_calls == [("next", None, None)]
        assert app.is_running  # the app lives on


async def test_seek_and_volume_keys():
    client = _playing_client(elapsed=65.0)
    app = MusicApp(client)
    async with app.run_test() as pilot:
        await _wait_for(lambda: "Test Song" in app.query_one(PlayerBar).title_text)
        await pilot.press("right")
        await _wait_for(lambda: len(client.control_calls) == 1)
        assert client.control_calls[-1] == ("seek", None, 75.0)
        await pilot.press("left")
        await _wait_for(lambda: len(client.control_calls) == 2)
        assert client.control_calls[-1] == ("seek", None, 55.0)
        await pilot.press("plus")
        await _wait_for(lambda: len(client.control_calls) == 3)
        assert client.control_calls[-1] == ("volume", None, 85.0)
        await pilot.press("minus")
        await _wait_for(lambda: len(client.control_calls) == 4)
        assert client.control_calls[-1] == ("volume", None, 80.0)


async def test_search_then_enter_plays():
    client = FakeClient()
    client.search_result = SearchResults(songs=[song("s9", "Love Me Now", 120)])
    app = MusicApp(client)
    async with app.run_test() as pilot:
        app.action_search()  # the `/` key
        await pilot.pause()
        for letter in "love":
            await pilot.press(letter)
        await pilot.press("enter")
        await _wait_for(lambda: client.search_calls == ["love"])
        tree = app.query_one("#search-tree", Tree)
        await _wait_for(lambda: len(tree.root.children) == 1)
        folder = tree.root.children[0]
        await _wait_for(lambda: len(folder.children) == 1)
        song_node = folder.children[0]
        tree.post_message(Tree.NodeSelected(song_node).set_sender(tree))
        await _wait_for(lambda: client.play_calls == [("song", "s9", None)])


async def test_library_walks_to_a_song_and_plays_it():
    client = FakeClient()
    client.artists_list = [Artist(id="a1", name="Alpha")]
    client.artist_detail["a1"] = Artist(
        id="a1", name="Alpha", albums=[Album(id="al1", name="Record", artist="Alpha")]
    )
    client.album_detail["al1"] = Album(
        id="al1", name="Record", artist="Alpha", songs=[song("s1")]
    )
    app = MusicApp(client)
    async with app.run_test() as pilot:
        tree = app.query_one("#library-tree", LibraryTree)
        artists = tree._folders["artists"]
        artists.toggle()
        await _wait_for(lambda: len(artists.children) == 1 and artists.children[0].data[0] == "artist")
        artist = artists.children[0]
        artist.toggle()
        await _wait_for(lambda: "album:al1" in tree._folders)
        album = tree._folders["album:al1"]
        album.toggle()
        await _wait_for(lambda: len(album.children) == 1 and album.children[0].data[0] == "song")
        song_node = album.children[0]
        # Enter on the song plays it…
        tree.post_message(Tree.NodeSelected(song_node).set_sender(tree))
        await _wait_for(lambda: client.play_calls == [("song", "s1", None)])
        # …and space on it is play/pause, not a node toggle
        await pilot.press("space")
        await _wait_for(lambda: client.control_calls == [("toggle", None, None)])


async def test_liked_lists_starred_songs():
    client = FakeClient()
    client.starred_list = [song("s2", "Starred One")]
    app = MusicApp(client)
    async with app.run_test() as pilot:
        tree = app.query_one("#library-tree", LibraryTree)
        liked = tree._folders["liked"]
        liked.toggle()
        await _wait_for(lambda: len(liked.children) == 1 and liked.children[0].data[0] == "song")
        assert liked.children[0].data == ("song", client.starred_list[0])


async def test_a_adds_the_song_under_the_cursor():
    client = FakeClient()
    client.starred_list = [song("s2", "Starred One")]
    app = MusicApp(client)
    async with app.run_test() as pilot:
        tree = app.query_one("#library-tree", LibraryTree)
        liked = tree._folders["liked"]
        liked.toggle()
        await _wait_for(lambda: len(liked.children) == 1 and liked.children[0].data[0] == "song")
        song_node = liked.children[0]
        line = next(i for i, l in enumerate(tree._tree_lines) if l.path[-1] is song_node)
        tree.move_cursor_to_line(line)
        await pilot.press("a")
        await _wait_for(lambda: client.enqueue_calls == [(["s2"], None)])


async def test_lyrics_follow_the_music():
    client = _playing_client(elapsed=10.0)
    client.lyrics_result = Lyrics(
        synced=True,
        lines=[LyricLine(0.0, "one"), LyricLine(10.0, "two"), LyricLine(20.0, "three")],
        translation=[LyricLine(10.0, "two in English")],
    )
    app = MusicApp(client)
    async with app.run_test() as pilot:
        pane = app.query_one(LyricsPane)
        await _wait_for(lambda: pane._current_index == 1)
        assert pane._current is not None
        assert pane._current.has_class("-current")
        row = pane._rows[1][0]
        assert len(row.children) == 2  # the line and its translation
        pane.set_elapsed(20.5)
        await _wait_for(lambda: pane._current_index == 2)
        assert not pane._rows[1][0].has_class("-current")


async def test_unsynced_lyrics_are_plain():
    client = _playing_client()
    client.lyrics_result = Lyrics(synced=False, lines=[LyricLine(None, "la la")])
    app = MusicApp(client)
    async with app.run_test() as pilot:
        pane = app.query_one(LyricsPane)
        await _wait_for(lambda: len(pane._rows) == 1)
        pane.set_elapsed(99.0)
        assert pane._current_index == -2  # nothing highlighted, nothing moved


async def test_queue_marks_the_playing_song():
    client = FakeClient()
    client.now_state = NowPlaying(
        playing=True, queue=[song("s1", "First"), song("s2", "Second")], position=1, elapsed=3.0
    )
    app = MusicApp(client)
    async with app.run_test() as pilot:
        table = app.query_one(QueuePane)
        await _wait_for(lambda: table.row_count == 2)
        marked = [str(table.get_row_at(i)[0]) for i in range(table.row_count)]
        assert marked.count("▶") == 1
        assert marked == ["", "▶"]


async def test_devices_picks_where_music_plays():
    client = FakeClient()
    client.devices_list = [
        Device(id="d1", name="Phone", kind="iphone", online=True),
        Device(id="d2", name="Laptop", kind="linux", online=True),
    ]
    app = MusicApp(client)
    async with app.run_test() as pilot:
        await _wait_for(lambda: len(app._devices) == 2)
        app.pick_device(client.devices_list[1])
        assert app.device == "d2"
        await pilot.press("n")
        await _wait_for(lambda: len(client.control_calls) == 1)
        assert client.control_calls[-1] == ("next", "d2", None)
        app.pick_device(client.devices_list[1])  # picking it again lets go
        assert app.device is None


async def test_events_stream_reconnects():
    client = FakeClient()
    client.event_batches = [
        [Event(type="playback.started", at=1.0)],
        [Event(type="playback.paused", at=2.0)],
    ]
    app = MusicApp(client)
    app.EVENT_RETRY = 0.05
    async with app.run_test() as pilot:
        bar = app.query_one(PlayerBar)
        await _wait_for(lambda: client.event_calls >= 2)
        await _wait_for(lambda: "reconnecting" in bar.status_text)
        assert app.is_running


async def test_help_overlay_opens_and_closes():
    client = _playing_client()
    app = MusicApp(client)
    async with app.run_test() as pilot:
        await _wait_for(lambda: "Test Song" in app.query_one(PlayerBar).title_text)
        await pilot.press("question_mark")
        await _wait_for(lambda: len(app.screen_stack) == 2)
        await pilot.press("escape")
        await _wait_for(lambda: len(app.screen_stack) == 1)


async def test_q_quits():
    client = _playing_client()
    app = MusicApp(client)
    async with app.run_test() as pilot:
        await _wait_for(lambda: "Test Song" in app.query_one(PlayerBar).title_text)
        await pilot.press("q")
        await _wait_for(lambda: not app.is_running)


def test_fmt():
    assert fmt(0) == "0:00"
    assert fmt(65) == "1:05"
    assert fmt(3600) == "1:00:00"
    assert fmt(3671) == "1:01:11"