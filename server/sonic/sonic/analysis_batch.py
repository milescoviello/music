"""Small projections of stored worker documents, with batch-local duplicate suggestions."""

import base64
import hashlib
import math

MAX_IDS = 100


def candidates(body: dict) -> list[str]:
    ids = body.get("ids")
    if not isinstance(ids, list) or not 1 <= len(ids) <= MAX_IDS:
        raise ValueError(f"expected 1 to {MAX_IDS} ids")
    if any(not isinstance(i, str) or not i.strip() or not i.isprintable() for i in ids):
        raise ValueError("expected nonblank string ids without control characters")
    return list(dict.fromkeys(ids))


def _fingerprint(value):
    if not isinstance(value, dict):
        return None
    rate, data = value.get("rate"), value.get("data")
    if type(rate) not in (float, int) or not math.isfinite(rate) or rate <= 0 or not isinstance(data, str):
        return None
    try:
        frames = base64.b64decode(data, validate=True)
    except ValueError:
        return None
    # The Rust comparator needs at least 256 complete little-endian u32 frames.
    if len(frames) < 256 * 4 or len(frames) % 4:
        return None
    return rate, hashlib.sha256(frames).digest()


def summaries(ids, analysis):
    items = []
    buckets = {}
    for track_id in ids:
        doc = analysis(track_id) or {}
        vocals = (doc.get("vocals") or {}).get("instrumental")
        key = doc.get("key") or {}
        items.append({
            "id": track_id,
            "instrumental": vocals if isinstance(vocals, bool) else None,
            "energy": (doc.get("summary") or {}).get("energy"),
            "loudnessLufs": (doc.get("loudness") or {}).get("integrated"),
            "bpm": (doc.get("tempo") or {}).get("bpm"),
            "key": {"tonic": key["tonic"], "scale": key["scale"]} if key.get("tonic") and key.get("scale") else None,
        })
        key = _fingerprint(doc.get("fingerprint"))
        if key is not None:
            buckets.setdefault(key, []).append(track_id)
    groups = sorted(sorted(group) for group in buckets.values() if len(group) > 1)
    return {"items": items, "duplicates": [
        {"comparison": "exactFingerprint", "ids": group} for group in groups
    ]}
