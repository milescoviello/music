"""Smooth Shuffle: a shuffle ordered for its transitions (asked for 12-01).

Still random in what comes when, but each next song is the best fit, out of the next
few dozen of a plain shuffle, for the one before it:

- a tempo close to it, or at half or double, the closest being what beat-matched fades
  can match (within 8%);
- a key that blends, by the DJ's key wheel (Camelot): the same key, its relative major
  or minor, or a fifth either way;
- a loudness near it, so a quiet song does not follow a loud one;
- a sound near it, by sonic's own vectors;
- and not the same artist twice running.

Choosing from a window of the shuffle rather than from everything keeps it a shuffle:
the whole list drifts through, and the order is new each time. Songs sonic has not
analysed are not left out: they go in at random places.
"""

from __future__ import annotations

import math
import random
from dataclasses import dataclass

import numpy as np

# Pitch classes for the spellings Essentia gives.
_PITCH = {"C": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4, "F": 5, "F#": 6, "Gb": 6,
          "G": 7, "G#": 8, "Ab": 8, "A": 9, "A#": 10, "Bb": 10, "B": 11}

#: How many songs ahead of a plain shuffle each next one is chosen from.
WINDOW = 40
#: Beat-matched fades' pitch range: tempos this close count as the same.
SAME_TEMPO = math.log2(1.08)
#: The confidence beat-matched fades trust beats from (the apps' `BeatMatch`).
SURE_BEATS = 1.5
#: Taken off a pair both of whose beats are sure and whose tempos match: the fades the
#: apps can beat-match, which is most of what makes a transition seamless.
MATCHABLE_BONUS = 0.5

WEIGHTS = {"tempo": 1.0, "key": 0.6, "loudness": 0.5, "sound": 1.2}


@dataclass
class Song:
    id: str
    bpm: float | None = None
    key: str | None = None
    scale: str | None = None
    loudness: float | None = None
    artist: str | None = None
    #: A unit vector in sonic's space, or None.
    vector: np.ndarray | None = None
    #: The beat tracker's confidence, Essentia's scale (to about 5.3).
    confidence: float | None = None


def camelot(key: str | None, scale: str | None) -> tuple[int, str] | None:
    """(1-12, "A" for minor or "B" for major): C major is 8B, A minor 8A."""
    if key not in _PITCH or scale not in ("major", "minor"):
        return None
    pitch = _PITCH[key] if scale == "major" else (_PITCH[key] + 3) % 12
    return (pitch * 7 % 12 + 7) % 12 + 1, "B" if scale == "major" else "A"


def key_steps(a: Song, b: Song) -> int | None:
    """Steps between two keys on the wheel: round it, plus one to cross between major and
    minor. 0 the same key, 1 its neighbours and its relative."""
    first, second = camelot(a.key, a.scale), camelot(b.key, b.scale)
    if first is None or second is None:
        return None
    around = abs(first[0] - second[0])
    return min(around, 12 - around) + (first[1] != second[1])


def tempo_gap(a: Song, b: Song) -> float | None:
    """How far apart two tempos are, in octaves, counting half and double as the same."""
    if not a.bpm or not b.bpm or a.bpm <= 0 or b.bpm <= 0:
        return None
    gap = abs(math.log2(b.bpm / a.bpm)) % 1
    return min(gap, 1 - gap)


def cost(a: Song, b: Song, recent: list[str | None]) -> float:
    """How rough the change from `a` to `b` is: 0 seamless, a few for a jolt. `recent` is
    the artists of the last few songs, newest last."""
    total = 0.0

    gap = tempo_gap(a, b)
    total += WEIGHTS["tempo"] * (0.6 if gap is None else 0 if gap <= SAME_TEMPO else min((gap - SAME_TEMPO) / 0.2, 1.0))
    if gap is not None and gap <= SAME_TEMPO and (a.confidence or 0) >= SURE_BEATS and (b.confidence or 0) >= SURE_BEATS:
        total -= MATCHABLE_BONUS

    steps = key_steps(a, b)
    total += WEIGHTS["key"] * (0.5 if steps is None else {0: 0.0, 1: 0.25, 2: 0.6}.get(steps, 1.0))

    if a.loudness is not None and b.loudness is not None and a.loudness > -40 and b.loudness > -40:
        total += WEIGHTS["loudness"] * min(abs(a.loudness - b.loudness) / 8, 1.0)
    else:
        total += WEIGHTS["loudness"] * 0.5

    if a.vector is not None and b.vector is not None:
        distance = 1 - float(np.dot(a.vector, b.vector))
        total += WEIGHTS["sound"] * min(distance / 0.4, 1.5)
    else:
        total += WEIGHTS["sound"] * 0.75

    if b.artist and recent:
        if recent[-1] == b.artist:
            total += 3.0
        elif b.artist in recent:
            total += 0.7
    return total


def order(songs: list[Song], unknown: list[str], start: str | None = None, seed: int | None = None) -> list[str]:
    """Every id, `songs` (which sonic knows) ordered for their transitions and `unknown`
    put in at random places. `start` first, when it is one of them."""
    rng = random.Random(seed)
    pool = songs[:]
    rng.shuffle(pool)
    if start is not None:
        first = next((index for index, song in enumerate(pool) if song.id == start), None)
        if first is not None:
            pool.insert(0, pool.pop(first))

    ordered: list[Song] = []
    if pool:
        ordered.append(pool.pop(0))
    while pool:
        previous = ordered[-1]
        recent = [song.artist for song in ordered[-3:]]
        window = min(WINDOW, len(pool))
        # A little noise, so the same list does not come out the same way twice.
        best = min(range(window), key=lambda index: cost(previous, pool[index], recent) + rng.uniform(0, 0.15))
        ordered.append(pool.pop(best))

    result = [song.id for song in ordered]
    for track_id in unknown:
        result.insert(rng.randint(1 if result else 0, len(result)), track_id)
    if start is not None and result and result[0] != start and start in result:
        result.remove(start)
        result.insert(0, start)
    return result


def roughness(songs: list[Song]) -> float:
    """The average cost of a run of songs, for comparing orders."""
    if len(songs) < 2:
        return 0.0
    return sum(cost(a, b, []) for a, b in zip(songs, songs[1:])) / (len(songs) - 1)
