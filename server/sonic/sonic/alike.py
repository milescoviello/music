"""More like this: the tracks nearest by sound, put in order with the tempo and the key, each
with why it is here.

A track near in tempo (within 4%, or at double or half the tempo) and in a key that mixes
with this one's (on the Camelot wheel: the same code, one step either way, or the relative
key) moves up the list; the sound decides the rest.
"""

from __future__ import annotations

import math

MAJOR = ["B", "F#", "C#", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E"]
MINOR = ["Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#"]
# How much a matching tempo or key counts against the distance in sound.
TEMPO_WEIGHT = 0.04
KEY_WEIGHT = 0.04
TEMPO_SLACK = 0.04


def camelot(tonic: str | None, scale: str | None) -> tuple[int, str] | None:
    """(number 1-12, "A" for minor or "B" for major), or None for a key not on the wheel."""
    wheel, letter = (MINOR, "A") if scale == "minor" else (MAJOR, "B")
    return (wheel.index(tonic) + 1, letter) if tonic in wheel else None


def keys_mix(a: tuple[int, str] | None, b: tuple[int, str] | None) -> str | None:
    """How two Camelot keys mix, worded; None when they clash or either is unknown."""
    if a is None or b is None:
        return None
    if a == b:
        return "the same key"
    steps = (a[0] - b[0]) % 12
    if a[1] == b[1] and steps in (1, 11):
        return "a neighbouring key"
    if a[0] == b[0]:
        return "the relative key"
    return None


def tempo_match(a: float | None, b: float | None) -> str | None:
    """How two tempos match, worded; None when they do not."""
    if not a or not b or a <= 0 or b <= 0:
        return None
    for factor, words in ((1.0, "the same tempo"), (2.0, "half the tempo"), (0.5, "double the tempo")):
        if abs(math.log(b * factor / a)) <= TEMPO_SLACK:
            return words
    return None


def ordered(track: tuple, near: list[tuple[str, float]], features: dict[str, tuple], limit: int) -> list[dict]:
    """`near`: (id, distance in sound) nearest first; `track` and `features`: (bpm, key, scale, ...)."""
    bpm, key = track[0], camelot(track[1], track[2])
    scored = []
    for track_id, distance in near:
        theirs = features.get(track_id)
        why, score = ["a similar sound"], distance
        if theirs is not None:
            tempo = tempo_match(bpm, theirs[0])
            mix = keys_mix(key, camelot(theirs[1], theirs[2]))
            if tempo:
                why.append(tempo)
                score -= TEMPO_WEIGHT
            if mix:
                why.append(mix)
                score -= KEY_WEIGHT
        scored.append((score, track_id, distance, why))
    scored.sort(key=lambda s: s[0])
    return [{"id": track_id, "distance": round(distance, 5), "why": why} for _, track_id, distance, why in scored[:limit]]
