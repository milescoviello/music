"""The mpv wrapper against a real mpv (`--ao=null`, MUSIC_CLI_NO_AUDIO=1 in the environment):
a tiny generated WAV served over plain HTTP on localhost, never the real server."""

from __future__ import annotations

import functools
import http.server
import math
import struct
import threading
import time
import wave

import pytest

from music_cli.player.mpv import MpvPlayer, MpvError

SECONDS = 3.0
RATE = 8000


def make_wav(path) -> None:
    """A quiet 3 s tone: enough for mpv to play and to finish."""
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(RATE)
        frames = bytearray()
        for i in range(int(RATE * SECONDS)):
            value = int(3000 * math.sin(2 * math.pi * 440 * i / RATE))
            frames += struct.pack("<h", value)
        wav.writeframes(bytes(frames))


class _Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args) -> None:  # silence
        pass


@pytest.fixture()
def served_wav(tmp_path):
    wav = tmp_path / "tone.wav"
    make_wav(wav)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0),
                                             functools.partial(_Quiet, directory=str(tmp_path)))
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    yield f"http://127.0.0.1:{server.server_address[1]}/tone.wav"
    server.shutdown()


@pytest.fixture()
def player():
    player = MpvPlayer()
    player.start()
    yield player
    player.shutdown()


def wait_for(predicate, timeout=8.0, step=0.05):
    deadline = time.time() + timeout
    while time.time() < deadline:
        if predicate():
            return True
        time.sleep(step)
    return False


def test_start_and_idle(player):
    assert player.running
    assert wait_for(player.idle, 5.0)


def test_load_plays_advances_and_pauses(player, served_wav):
    player.load(served_wav)
    assert wait_for(lambda: not player.idle()), "mpv never started playing"
    assert wait_for(lambda: player.position() > 0.3), "time-pos never moved"
    before = player.position()
    player.pause()
    assert wait_for(lambda: player.paused(), 5.0)
    time.sleep(0.4)
    assert abs(player.position() - before) < 0.35, "position moved while paused"
    player.resume()
    assert wait_for(lambda: not player.paused() and player.position() > before + 0.2)


def test_seek_and_volume(player, served_wav):
    player.load(served_wav)
    assert wait_for(lambda: player.position() > 0.5)
    player.seek(2.0, absolute=True)
    assert wait_for(lambda: player.position() >= 1.9), "seek did not take"
    player.set_volume(42)
    assert wait_for(lambda: abs(float(player.get("volume")) - 42) < 0.5)


def test_ended_fires_when_the_song_finishes(player, served_wav):
    ended = []
    player.on_ended = lambda: ended.append(True)
    player.watch_ended()
    player.load(served_wav)
    assert wait_for(lambda: ended, timeout=SECONDS + 6), "on_ended never fired"


def test_get_timeout_when_dead(player):
    player.shutdown()
    time.sleep(0.2)
    with pytest.raises((MpvError, OSError)):
        player.get("pause")