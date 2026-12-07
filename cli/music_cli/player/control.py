"""One place that owns playback: the queue plus an mpv, and the state anyone may look at.

OWNER: the player agent (qwen/cli-player). The terminal's `music here play` and `music daemon` both drive a
`Playback`; the device link publishes `state()` as its frames. `mpv` may be any object with the same handful of
methods (the tests pass a fake); nothing here knows about the server.
"""

from __future__ import annotations

from dataclasses import dataclass

from ..models import Song
from .mpv import MpvPlayer
from .queue import Queue


@dataclass
class Change:
    """What moved, for whoever is listening (`on_change`)."""
    song: Song | None
    playing: bool
    elapsed: float
    duration: float


class Playback:
    def __init__(self, mpv: MpvPlayer | None = None, url_for=None, on_change=None):
        """mpv: the player (default a real one); url_for: song_id -> stream URL (the client's
        stream_url); on_change: called with a Change after every move."""
        self.queue = Queue()
        self.mpv = mpv if mpv is not None else MpvPlayer()
        self.url_for = url_for
        self.on_change = on_change
        self._headers: dict[str, str] = {}
        self._paused = False
        self.mpv.on_ended = self._song_ended

    # MARK: - starting a list

    def play(self, songs: list[Song], position: int = 0, shuffle: bool = False,
             headers: dict[str, str] | None = None) -> None:
        """Put a list on and sound (or, in tests, silently) its first song."""
        self.queue.replace(songs, position=position, shuffle=shuffle)
        self._headers = dict(headers or {})
        self._load_current()

    def _load_current(self) -> None:
        song = self.queue.current()
        self._paused = False
        if song is None:
            self.mpv.stop()
            self._publish()
            return
        stream = _stream_url(song, self.url_for)
        if stream:
            self.mpv.load(stream, self._headers)
        self._publish()

    # MARK: - the presses

    def toggle(self) -> None:
        self.mpv.toggle_pause()
        self._paused = not self._paused
        self._publish()

    def pause(self) -> None:
        if not self._paused:
            self.toggle()

    def resume(self) -> None:
        if self._paused:
            self.toggle()

    def next(self) -> Song | None:
        song = self.queue.next()
        self._load_current()
        return song

    def previous(self) -> Song | None:
        song = self.queue.previous()
        self._load_current()
        return song

    def seek(self, seconds: float, absolute: bool = True) -> None:
        self.mpv.seek(seconds, absolute)
        self._publish()

    def volume(self, level: float) -> None:
        self.mpv.set_volume(level)

    def stop(self) -> None:
        self.queue.clear()
        self.mpv.stop()
        self._publish()

    def _song_ended(self) -> None:
        """mpv went idle after the song: move on, as the repeat mode says."""
        if self.queue.repeat.mode == "one":
            self._load_current()
            return
        song = self.queue.next()
        if song is None:
            self._publish()
        else:
            self._load_current()

    # MARK: - what is it doing

    def playing(self) -> bool:
        return bool(self.queue.songs) and not self._paused

    def elapsed(self) -> float:
        try:
            return self.mpv.position()
        except Exception:
            return 0.0

    def duration(self) -> float:
        try:
            return self.mpv.duration()
        except Exception:
            return float(self.queue.current().duration if self.queue.current() else 0)

    def state(self) -> dict:
        """The `state` frame: what the server reads to know what plays here."""
        song = self.queue.current()
        if song is None:
            return {"song": None, "isPlaying": False, "isBuffering": False, "elapsed": 0.0,
                    "duration": 0.0, "speed": 1.0, "volume": 1.0, "position": 0,
                    "repeatMode": self.queue.repeat.mode, "canAddToUpNext": True}
        return {
            "song": {"id": song.id, "title": song.title, "artist": song.artist, "album": song.album,
                    "coverArt": song.cover_art, "duration": song.duration},
            "isPlaying": self.playing(),
            "isBuffering": False,
            "elapsed": round(self.elapsed(), 2),
            "duration": self.duration(),
            "speed": 1.0,
            "volume": 1.0,
            "position": self.queue.position,
            "repeatMode": self.queue.repeat.mode,
            "canAddToUpNext": True,
        }

    def _publish(self) -> None:
        if self.on_change is not None:
            song = self.queue.current()
            self.on_change(Change(song=song, playing=self.playing(),
                                  elapsed=self.elapsed(), duration=self.duration()))


def _stream_url(song: Song, resolver) -> str | None:
    if resolver is None:
        return None
    try:
        return resolver(song.id) or None
    except Exception:
        return None