"""The local queue: songs, where in it we are, next and previous, shuffle and repeat.

OWNER: the player agent (qwen/cli-player). Pure Python, no I/O: the player commands and the device link both drive
playback through this, and the tests here are the whole of the queue's behaviour.

The songs stay in `songs` as given (the order the source made); `order` is the play order (an index permutation
that shuffle changes) and `position` is a place in `order`.
"""

from __future__ import annotations

import random
from dataclasses import dataclass, field

from ..models import Song


@dataclass
class Repeat:
    """off, all or one: `mode` is one of those strings (the server's `repeatMode` uses the same words)."""
    mode: str = "off"

    def __post_init__(self) -> None:
        if self.mode not in ("off", "all", "one"):
            raise ValueError(f"unknown repeat mode {self.mode!r}")


@dataclass
class Queue:
    songs: list[Song] = field(default_factory=list)
    position: int = 0
    repeat: Repeat = field(default_factory=Repeat)
    is_shuffled: bool = False
    _order: list[int] = field(default_factory=list, repr=False)   # indices into songs, the play order

    def __post_init__(self) -> None:
        if not self._order:
            self._order = list(range(len(self.songs)))
        self._clamp()

    # MARK: - reading

    @property
    def is_empty(self) -> bool:
        return not self.songs

    def current(self) -> Song | None:
        """The song at `position`, or None when the queue is empty."""
        if not self.songs:
            return None
        return self.songs[self._order[self._clamp()]]

    def at(self, index: int) -> Song | None:
        """The `index`-th song of the play order."""
        if 0 <= index < len(self._order):
            return self.songs[self._order[index]]
        return None

    # MARK: - filling

    def replace(self, songs: list[Song], position: int = 0, shuffle: bool = False) -> None:
        """A new list from its first song; `shuffle` scrambles the play order (current stays first)."""
        self.songs = list(songs)
        self._order = list(range(len(songs)))
        self.position = position
        self.is_shuffled = shuffle
        if shuffle and len(self._order) > 1:
            first = self._order[position]
            rest = [i for i in self._order if i != first]
            random.shuffle(rest)
            self._order = [first, *rest]
        self._clamp()

    def add(self, songs: list[Song], next: bool = False) -> None:
        """Append songs at the end, or `next` ones right after the current place."""
        start = len(self.songs)
        self.songs.extend(songs)
        where = self.position + 1 if next else start
        self._order[where:where] = list(range(start, len(self.songs)))

    def remove(self, index: int) -> Song | None:
        """Take the `index`-th song of the play order out; the position follows it."""
        song = self.at(index)
        if song is None:
            return None
        self._order.pop(index)
        if index < self.position:
            self.position -= 1          # taking the current one leaves its place on the next
        self._clamp()
        return song

    def move(self, index: int, to: int) -> None:
        """Move the `index`-th song of the play order to place `to`."""
        if 0 <= index < len(self._order) and 0 <= to < len(self._order) and index != to:
            place = self._order.pop(index)
            self._order.insert(to, place)

    def clear(self) -> None:
        self.songs = []
        self._order = []
        self.position = 0
        self.is_shuffled = False

    def shuffle(self, on: bool) -> None:
        """Scramble the play order (the song on stays, first), or put it back (the song on
        stays where the plain order has it)."""
        if on == self.is_shuffled or not self._order:
            return
        playing = self._order[self.position]
        if on:
            rest = [i for i in self._order if i != playing]
            random.shuffle(rest)
            self._order = [playing, *rest]
        else:
            self._order = sorted(self._order)
            self.position = self._order.index(playing)
            self.is_shuffled = on
            return
        self.position = 0
        self.is_shuffled = on

    # MARK: - repeat

    def set_repeat(self, mode: str) -> None:
        self.repeat = Repeat(mode)

    # MARK: - moving through

    def next(self) -> Song | None:
        """The next song, and the place: None at the end (repeat off), the first again (all),
        or the same one again without moving (one)."""
        if not self.songs:
            return None
        self.position = self._clamp()
        if self.repeat.mode == "one":
            return self.current()
        if self.position + 1 < len(self._order):
            self.position += 1
        elif self.repeat.mode == "all":
            self.position = 0
        else:
            return None
        return self.current()

    def previous(self) -> Song | None:
        """The song before, wrapping to the last with repeat all, None at the start otherwise."""
        if not self.songs:
            return None
        self.position = self._clamp()
        if self.position > 0:
            self.position -= 1
        elif self.repeat.mode == "all":
            self.position = len(self._order) - 1
        else:
            return self.current()
        return self.current()

    def jump(self, index: int) -> Song | None:
        """Go to place `index` of the play order (clamped)."""
        self.position = self._clamp(index)
        return self.current()

    def _clamp(self, position: int | None = None) -> int:
        p = self.position if position is None else position
        if not self._order:
            self.position = 0
            return 0
        self.position = max(0, min(p, len(self._order) - 1))
        return self.position