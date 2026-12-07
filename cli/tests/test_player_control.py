"""The playback controller: queue moves through a fake mpv, state frames out."""

from __future__ import annotations

from music_cli.models import Song
from music_cli.player.control import Playback

S = [Song(id=f"s{i}", title=f"Song {i}", artist="Someone", duration=100) for i in range(4)]


class FakeMpv:
    """Records what the controller asked; `position` stands still unless told."""

    def __init__(self):
        self.loaded: list[tuple[str, dict | None]] = []
        self.paused = False
        self.stopped = 0
        self.seeked: list[tuple[float, bool]] = []
        self.volumes: list[float] = []
        self.on_ended = None

    def load(self, url, headers=None):
        self.loaded.append((url, headers))

    def toggle_pause(self):
        self.paused = not self.paused

    def stop(self):
        self.stopped += 1

    def seek(self, seconds, absolute=True):
        self.seeked.append((seconds, absolute))

    def set_volume(self, level):
        self.volumes.append(level)

    def position(self):
        return 12.5

    def duration(self):
        return 100.0


def playback() -> tuple[Playback, FakeMpv]:
    mpv = FakeMpv()
    return Playback(mpv, url_for=lambda sid: f"http://fake/{sid}/stream"), mpv


def test_play_loads_the_stream_with_headers():
    p, mpv = playback()
    p.play(S, headers={"Authorization": "Bearer k"})
    url, headers = mpv.loaded[0]
    assert url == "http://fake/s0/stream"
    assert headers == {"Authorization": "Bearer k"}
    assert p.queue.current().id == "s0"


def test_next_and_previous_move_the_queue():
    p, mpv = playback()
    p.play(S)
    assert p.next().id == "s1" and p.queue.current().id == "s1"
    assert p.previous().id == "s0"
    assert len(mpv.loaded) == 3


def test_ended_moves_on_and_stops_at_the_end():
    p, mpv = playback()
    p.play(S[:2])
    p.mpv.on_ended()
    assert p.queue.current().id == "s1"
    p.mpv.on_ended()
    assert p.queue.current().id == "s1"        # end of list: nothing loads, stays


def test_repeat_one_replays():
    p, mpv = playback()
    p.play(S)
    p.queue.set_repeat("one")
    p.mpv.on_ended()
    assert p.queue.current().id == "s0" and len(mpv.loaded) == 2


def test_toggle_flips_paused():
    p, mpv = playback()
    p.play(S)
    assert p.playing()
    p.toggle()
    assert not p.playing() and mpv.paused
    p.toggle()
    assert p.playing() and not mpv.paused


def test_seek_and_volume_reach_mpv():
    p, mpv = playback()
    p.play(S)
    p.seek(30)
    p.volume(55)
    assert mpv.seeked == [(30, True)]
    assert mpv.volumes == [55]


def test_state_frame():
    p, _ = playback()
    p.play(S)
    state = p.state()
    assert state["song"]["id"] == "s0" and state["song"]["title"] == "Song 0"
    assert state["isPlaying"] and state["elapsed"] == 12.5 and state["duration"] == 100.0
    p.toggle()
    assert not p.state()["isPlaying"]


def test_state_frame_when_empty():
    p, _ = playback()
    state = p.state()
    assert state["song"] is None and not state["isPlaying"]


def test_change_callback_hears_every_move():
    heard = []
    mpv = FakeMpv()
    p = Playback(mpv, url_for=lambda sid: f"http://fake/{sid}", on_change=heard.append)
    p.play(S)
    p.next()
    assert len(heard) == 2
    assert heard[-1].song.id == "s1" and heard[-1].playing