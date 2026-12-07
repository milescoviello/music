"""The CLI's commands.  OWNER: the CLI agent (qwen/cli-commands).

Shared helpers every command uses: the client from config, JSON output, friendly errors, name and device matching.
Commands live in their own modules and register themselves through `register(app)` (called by cli.py).
"""

from __future__ import annotations

import json as _json
import re
from dataclasses import asdict, is_dataclass
from typing import Any

import typer

from .. import config as _config
from ..api import SonicClient, SonicError
from ..models import Song

_SCOPES = ("read", "play", "library", "admin")


def client_from_config() -> SonicClient:
    """A SonicClient from config.load(); exits with a clear message when the server or key is not set."""
    cfg = _config.load()
    if not cfg.server or not cfg.key:
        fail("not configured: run `music config --server http://host:8650 --key smk_...`")
    return SonicClient(cfg.server, cfg.key)


def get_client() -> SonicClient:
    """The client for this invocation; tests patch `client_from_config`."""
    return client_from_config()


def fail(message: str) -> "typer.Exit":
    """Print `message` on stderr and exit 1: the friendly way out, no traceback."""
    typer.secho(message, err=True, fg="red")
    raise typer.Exit(1)


def friendly(err: SonicError) -> str:
    """A SonicError in words a person can act on."""
    msg = err.message.strip()
    if err.status == 0:
        return f"cannot reach the server: {msg}" if msg else "cannot reach the server"
    if err.status == 403:
        for scope in _SCOPES:
            if scope in msg.lower():
                return f"this key cannot do that: it needs the {scope} scope ({msg})"
        return f"this key is not allowed to do that ({msg})" if msg else "this key is not allowed to do that"
    if err.status == 404:
        return f"not found: {msg}" if msg else "not found"
    return msg or f"the server refused the call (HTTP {err.status})"


def match_name(items: list[tuple[str, str]], ref: str, what: str) -> str:
    """Pick an id from (id, name) pairs by name or id: exact (case-insensitive) first, then substring. First wins."""
    low = ref.lower()
    exact = [i for i, n in items if n.lower() == low or i.lower() == low]
    if exact:
        return exact[0]
    loose = [i for i, n in items if low in n.lower() or low in i.lower()]
    if loose:
        return loose[0]
    fail(f"no {what} matching {ref!r}")
    return ""  # fail() always raises; for the type checker


def resolve_device(client: SonicClient, name: str | None) -> str | None:
    """Match a device by name or id, case-insensitive; None means 'let the server pick'."""
    if not name:
        return None
    for d in client.devices():
        if name.lower() in (d.name.lower(), d.id.lower()):
            return d.id
    fail(f"no device matching {name!r} (see `music devices`)")
    return None


def current_song(client: SonicClient) -> Song:
    """The song `music like`, `music rate` and friends act on: what is playing right now."""
    np = client.now()
    if 0 <= np.position < len(np.queue):
        return np.queue[np.position]
    if np.device and np.device.song:
        return np.device.song
    fail("nothing playing right now")
    return Song(id="")  # fail() always raises


def echo_json(data: Any) -> None:
    """One line of JSON on stdout, for scripts: dataclasses become plain dicts (minus their raw payloads)."""
    typer.echo(_json.dumps(_plain(data)))


def _plain(obj: Any) -> Any:
    if is_dataclass(obj) and not isinstance(obj, type):
        return _no_raw(asdict(obj))
    if isinstance(obj, (list, tuple)):
        return [_plain(x) for x in obj]
    if isinstance(obj, dict):
        return {k: _plain(v) for k, v in obj.items() if k != "raw"}
    return obj


def _no_raw(d: dict) -> dict:
    d.pop("raw", None)
    for v in d.values():
        if isinstance(v, dict):
            _no_raw(v)
        elif isinstance(v, list):
            for x in v:
                if isinstance(x, dict):
                    _no_raw(x)
    return d


def wants_json(ctx: typer.Context) -> bool:
    """True when the person ran `music --json ...` (the root option)."""
    return bool((getattr(ctx, "obj", None) or {}).get("json"))


def clock(seconds: float) -> str:
    """425 -> '7:05'; 3725 -> '1:02:05'."""
    s = max(int(seconds), 0)
    h, rem = divmod(s, 3600)
    m, s = divmod(rem, 60)
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m}:{s:02d}"


def bar(elapsed: float, total: float, width: int = 30) -> str:
    """A plain-text progress bar: 42% through is 13 filled blocks of 30."""
    if total <= 0:
        return ""
    frac = min(max(elapsed / total, 0.0), 1.0)
    filled = int(frac * width)
    return "█" * filled + "░" * (width - filled)


_TIME = re.compile(r"^(?:(\d+):)?(?:(\d+):)?([0-5]?\d)?([.,]\d+)?$")


def parse_time(text: str) -> float:
    """'1:23' -> 83.0; '1:02:03' -> 3723.0; '83' or '+10' or '-4.5' -> seconds, signed as written."""
    t = text.strip()
    sign = 1.0
    if t[:1] in ("+", "-"):
        sign = -1.0 if t[0] == "-" else 1.0
        t = t[1:]
    if not t:
        raise ValueError(text)
    if ":" in t:
        parts = t.split(":")
        if len(parts) > 3 or any(not p for p in parts):
            raise ValueError(text)
        values = [float(p.replace(",", ".")) for p in parts]
        seconds = 0.0
        for v in values:
            seconds = seconds * 60 + v
        return sign * seconds
    return sign * float(t)


def register(app: typer.Typer) -> None:
    """Add every command module's commands to the root app (cli.py calls this at import)."""
    from . import configure, events, library, playback

    for module in (configure, playback, library, events):
        module.register(app)