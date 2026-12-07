"""The local queue: places, next and previous, shuffle and repeat."""

from __future__ import annotations

import pytest

from music_cli.models import Song
from music_cli.player.queue import Queue, Repeat


def songs(n: int) -> list[Song]:
    return [Song(id=f"s{i}", title=f"Song {i}") for i in range(n)]


def test_current_and_empty():
    q = Queue()
    assert q.is_empty and q.current() is None and q.next() is None and q.previous() is None
    q = Queue(songs(3))
    assert q.current().id == "s0"
    assert q.at(2).id == "s2"
    assert q.at(3) is None


def test_next_previous_walk():
    q = Queue(songs(3))
    assert q.next().id == "s1"
    assert q.next().id == "s2"
    assert q.next() is None                      # end, repeat off
    assert q.previous().id == "s1"
    assert q.previous().id == "s0"
    assert q.previous().id == "s0"               # start, stays


def test_repeat_all_wraps_both_ways():
    q = Queue(songs(3))
    q.set_repeat("all")
    assert q.jump(2) is not None
    assert q.next().id == "s0"
    assert q.previous().id == "s2"


def test_repeat_one_stays():
    q = Queue(songs(3))
    q.set_repeat("one")
    q.jump(1)
    assert q.next().id == "s1" and q.position == 1
    q.set_repeat("off")
    assert q.next().id == "s2"


def test_repeat_mode_rejects_nonsense():
    with pytest.raises(ValueError):
        Repeat("sometimes")


def test_replace_keeps_position_and_shuffle_keeps_current():
    q = Queue(songs(10))
    q.jump(4)
    q.replace(songs(10), position=0, shuffle=True)
    assert q.is_shuffled and q.current().id == "s0"
    assert sorted(s.id for s in q.songs) == sorted(s.id for s in songs(10))
    q.shuffle(False)
    q.jump(3)
    playing = q.current().id
    q.shuffle(True)
    assert q.current().id == playing and q.position == 0
    q.shuffle(False)
    assert q.current().id == playing and q.position == 3


def test_shuffle_unshuffle_restores_order():
    q = Queue(songs(6))
    q.shuffle(True)
    before = [s.id for s in songs(6)]
    assert sorted(q._order) == list(range(6))
    q.shuffle(False)
    assert q._order == list(range(6)) and not q.is_shuffled


def test_add_at_end_and_next():
    q = Queue(songs(3))
    q.jump(1)
    q.add(songs(2))
    assert len(q.songs) == 5 and q.current().id == "s1"
    q.add([Song(id="n1", title="Next")], next=True)
    assert q.next().id == "n1"
    assert len(q.songs) == 6


def test_remove_follows_the_current_song():
    q = Queue(songs(4))
    q.jump(2)
    assert q.remove(2).id == "s2" and q.current().id == "s3"
    q.jump(3)
    assert q.remove(1).id == "s1" and q.current().id == "s3"
    assert q.remove(9) is None


def test_move_and_clear():
    q = Queue(songs(4))
    q.move(0, 2)
    assert q.at(2).id == "s0"
    q.clear()
    assert q.is_empty and q.current() is None and q.next() is None


def test_jump_clamps():
    q = Queue(songs(3))
    q.jump(99)
    assert q.current().id == "s2"
    q.jump(-5)
    assert q.current().id == "s0"