"""API keys for the music API: each integration its own key, each key its own powers.

A key is shown once, when it is made; only its SHA-256 is kept. Scopes, each one
including the ones before it in `LADDER` except where noted:

- `read`     look at anything: library, devices, history and stats, lyrics, events
- `play`     control playback on the devices
- `library`  change the library's annotations and playlists: likes, ratings, playlists
- `get`      get music: Soulseek requests, lyrics found on LRCLIB
- `admin`    everything: deleting, keys, webhooks, rescans, writing into files,
             Navidrome's own settings

`admin` holds every other scope. A key may hold any set of them; `read` comes with
any of the others, since nothing can be done blind."""

from __future__ import annotations

import hashlib
import json
import secrets
import sqlite3
import threading
import time
from dataclasses import dataclass
from pathlib import Path

SCOPES = ("read", "play", "library", "get", "admin")
PREFIX = "smk_"


class KeyError_(Exception):
    """A key not known, revoked, or without the power asked for."""

    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status
        self.message = message


@dataclass(frozen=True)
class Key:
    id: str
    name: str
    scopes: frozenset[str]
    created: float
    last_used: float | None
    kind: str            # "integration", "device", "mcp", "admin"
    device: str | None   # a device's own key names its device
    revoked: bool = False

    def allows(self, scope: str) -> bool:
        return "admin" in self.scopes or scope in self.scopes or (scope == "read" and bool(self.scopes))

    def json(self) -> dict:
        return {"id": self.id, "name": self.name, "scopes": sorted(self.scopes, key=SCOPES.index),
                "created": self.created, "lastUsed": self.last_used, "kind": self.kind,
                "device": self.device, "revoked": self.revoked}


def normalise(scopes) -> frozenset[str]:
    if isinstance(scopes, str):
        scopes = [part for part in scopes.replace(" ", ",").split(",") if part]
    if not isinstance(scopes, (list, tuple, set, frozenset)) or not scopes:
        raise ValueError(f"scopes must be some of {', '.join(SCOPES)}")
    chosen = set()
    for scope in scopes:
        if scope not in SCOPES:
            raise ValueError(f"unknown scope {scope!r}; the scopes are {', '.join(SCOPES)}")
        chosen.add(scope)
    chosen.add("read")
    return frozenset(chosen)


class KeyStore:
    def __init__(self, path: Path):
        path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.Lock()
        self._db = sqlite3.connect(str(path), check_same_thread=False)
        self._db.execute(
            "create table if not exists keys ("
            " id text primary key,"
            " hash text unique not null,"
            " name text not null,"
            " scopes text not null,"
            " kind text not null default 'integration',"
            " device text,"
            " created real not null,"
            " last_used real,"
            " revoked real)"
        )
        self._db.commit()
        self._touched: dict[str, float] = {}

    @staticmethod
    def _hash(token: str) -> str:
        return hashlib.sha256(token.encode()).hexdigest()

    def create(self, name: str, scopes, kind: str = "integration", device: str | None = None) -> tuple[Key, str]:
        """A new key and its token, which is never shown again."""
        name = (name or "").strip()
        if not 0 < len(name) <= 80:
            raise ValueError("a key needs a name of at most 80 characters")
        if kind not in ("integration", "device", "mcp", "admin"):
            raise ValueError("kind is integration, device, mcp or admin")
        chosen = normalise(scopes)
        key_id = secrets.token_hex(6)
        token = PREFIX + secrets.token_urlsafe(32)
        now = time.time()
        with self._lock:
            self._db.execute(
                "insert into keys (id, hash, name, scopes, kind, device, created) values (?, ?, ?, ?, ?, ?, ?)",
                (key_id, self._hash(token), name, ",".join(sorted(chosen, key=SCOPES.index)), kind, device, now))
            self._db.commit()
        return Key(key_id, name, chosen, now, None, kind, device), token

    def check(self, token: str | None) -> Key:
        """The key a token is, or KeyError_(401)."""
        if not token or not token.startswith(PREFIX):
            raise KeyError_(401, "an API key is needed: Authorization: Bearer smk_...")
        with self._lock:
            row = self._db.execute(
                "select id, name, scopes, created, last_used, kind, device, revoked from keys where hash = ?",
                (self._hash(token),)).fetchone()
        if row is None or row[7] is not None:
            raise KeyError_(401, "that API key is not known, or was revoked")
        key = Key(row[0], row[1], frozenset(row[2].split(",")), row[3], row[4], row[5], row[6])
        self._touch(key.id)
        return key

    def _touch(self, key_id: str) -> None:
        """Last used, written at most once a minute per key."""
        now = time.time()
        if now - self._touched.get(key_id, 0) < 60:
            return
        self._touched[key_id] = now
        with self._lock:
            self._db.execute("update keys set last_used = ? where id = ?", (now, key_id))
            self._db.commit()

    def all(self, include_revoked: bool = False) -> list[Key]:
        with self._lock:
            rows = self._db.execute(
                "select id, name, scopes, created, last_used, kind, device, revoked from keys order by created").fetchall()
        return [Key(r[0], r[1], frozenset(r[2].split(",")), r[3], r[4], r[5], r[6], r[7] is not None)
                for r in rows if include_revoked or r[7] is None]

    def get(self, key_id: str) -> Key | None:
        return next((key for key in self.all(include_revoked=True) if key.id == key_id), None)

    def revoke(self, key_id: str) -> bool:
        with self._lock:
            changed = self._db.execute("update keys set revoked = ? where id = ? and revoked is null",
                                       (time.time(), key_id)).rowcount
            self._db.commit()
        return bool(changed)

    def update(self, key_id: str, name: str | None = None, scopes=None) -> Key | None:
        with self._lock:
            if name is not None:
                name = name.strip()
                if not 0 < len(name) <= 80:
                    raise ValueError("a key needs a name of at most 80 characters")
                self._db.execute("update keys set name = ? where id = ?", (name, key_id))
            if scopes is not None:
                chosen = normalise(scopes)
                self._db.execute("update keys set scopes = ? where id = ?",
                                 (",".join(sorted(chosen, key=SCOPES.index)), key_id))
            self._db.commit()
        return self.get(key_id)

    def device_key(self, device: str) -> Key | None:
        """The live key a device was given when it linked, if any."""
        return next((key for key in self.all() if key.kind == "device" and key.device == device), None)


class Secrets:
    """Small secrets kept beside the data, readable by the service's user only: the music
    server sign-in sonic uses to act for its user."""

    def __init__(self, path: Path):
        self.path = path

    def load(self) -> dict:
        try:
            value = json.loads(self.path.read_text())
            return value if isinstance(value, dict) else {}
        except (OSError, ValueError):
            return {}

    def save(self, value: dict) -> None:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        partial = self.path.with_suffix(".part")
        partial.touch(mode=0o600, exist_ok=True)
        partial.chmod(0o600)
        partial.write_text(json.dumps(value))
        partial.replace(self.path)
