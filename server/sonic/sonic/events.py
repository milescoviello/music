"""What happens in the music, told to whoever wants to know: the live stream (server-sent
events and a WebSocket), webhooks, and Hermes.

An event is `{"id", "type", "at", "data"}`: `id` a number that only grows, `type` dotted
(`playback.started`, `library.starred`, `request.done`, `recap.daily`...), `at` seconds
since 1970. The last few thousand are kept, in memory and in `events.jsonl`, so a client
that reconnects with `Last-Event-ID` (or `?since=`) misses nothing.

Webhooks are kept in `webhooks.json`: a URL, the types it wants (prefixes: `playback`
takes every `playback.*`), and a secret. Each delivery is a POST of the event as JSON with
`X-Music-Event` (the type) and `X-Music-Signature: sha256=<hex>` (HMAC-SHA256 of the body
with the secret), tried three times over a minute; a hook failing for a day is switched
off and says why."""

from __future__ import annotations

import asyncio
import hashlib
import hmac
import json
import logging
import queue
import secrets
import threading
import time
import urllib.error
import urllib.request
from collections import deque
from pathlib import Path

log = logging.getLogger("sonic.events")

KEEP = 5000

#: Every type the server sends, for the docs and the hooks page.
TYPES = {
    "playback.started": "a song began playing on a device (also after a skip)",
    "playback.paused": "playback paused",
    "playback.resumed": "playback resumed",
    "playback.stopped": "the queue ended or was cleared",
    "playback.seeked": "a jump within the song",
    "playback.moved": "the music moved from one device to another",
    "queue.changed": "the shared queue was edited (added, removed, reordered, replaced)",
    "device.online": "a device linked to the server",
    "device.offline": "a device's link dropped",
    "listen.recorded": "a play counted (half the song or four minutes)",
    "library.starred": "a song, album or artist was liked",
    "library.unstarred": "a like was taken back",
    "library.rated": "a rating changed",
    "playlist.created": "a playlist was made",
    "playlist.changed": "a playlist's songs or name changed",
    "playlist.deleted": "a playlist was deleted",
    "library.album_added": "an album arrived in the library",
    "library.scan_finished": "the music server finished a library scan",
    "request.done": "a Soulseek request finished and its music is in the library",
    "request.failed": "a Soulseek request gave up",
    "request.changed": "a Soulseek request moved on (searching, downloading, checking)",
    "recap.daily": "yesterday in music: time, plays, top artists and songs",
    "recap.weekly": "the last seven days in music",
    "milestone.reached": "a round number: an artist's 1,000th play, 500 hours in a year...",
    "lyrics.saved": "lyrics were fixed or found for a song",
    "key.created": "an API key was made",
    "key.revoked": "an API key was revoked",
}


class Bus:
    def __init__(self, data_dir: Path):
        self._lock = threading.Lock()
        self._recent: deque[dict] = deque(maxlen=KEEP)
        self._listeners: list[tuple[asyncio.AbstractEventLoop, asyncio.Queue]] = []
        self._plain: list[queue.Queue] = []
        self._file = data_dir / "events.jsonl"
        self._next = 1
        self._load()
        self.hooks = Webhooks(data_dir / "webhooks.json")
        self._outbox: queue.Queue = queue.Queue()
        threading.Thread(target=self._deliver_forever, name="webhooks", daemon=True).start()

    def _load(self) -> None:
        try:
            lines = self._file.read_text().splitlines()[-KEEP:]
        except OSError:
            return
        for line in lines:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            self._recent.append(event)
            self._next = max(self._next, int(event.get("id", 0)) + 1)
        # Keep the file from growing for ever: rewritten from what is kept, now and then.
        if len(lines) >= KEEP:
            self._file.write_text("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in self._recent))

    def emit(self, type_: str, data: dict | None = None) -> dict:
        """Tells everyone. Safe from any thread."""
        with self._lock:
            event = {"id": self._next, "type": type_, "at": round(time.time(), 3), "data": data or {}}
            self._next += 1
            self._recent.append(event)
            try:
                with self._file.open("a") as out:
                    out.write(json.dumps(event, separators=(",", ":"), ensure_ascii=False) + "\n")
            except OSError:
                log.warning("could not keep event %s", event["id"])
            listeners = list(self._listeners)
            plain = list(self._plain)
        for loop, inbox in listeners:
            try:
                loop.call_soon_threadsafe(inbox.put_nowait, event)
            except RuntimeError:
                pass   # its loop has closed; it will be dropped when it unsubscribes
        for inbox in plain:
            inbox.put(event)
        self._outbox.put(event)
        return event

    def since(self, after: int, types: list[str] | None = None, limit: int = 500) -> list[dict]:
        with self._lock:
            events = [e for e in self._recent if e["id"] > after]
        if types:
            events = [e for e in events if matches(e["type"], types)]
        return events[-limit:] if after == 0 else events[:limit]

    def subscribe(self) -> asyncio.Queue:
        inbox: asyncio.Queue = asyncio.Queue(maxsize=1000)
        with self._lock:
            self._listeners.append((asyncio.get_running_loop(), inbox))
        return inbox

    def unsubscribe(self, inbox: asyncio.Queue) -> None:
        with self._lock:
            self._listeners = [(loop, q) for loop, q in self._listeners if q is not inbox]

    def subscribe_plain(self) -> queue.Queue:
        """For a thread rather than an event loop (Hermes's relay, the tests)."""
        inbox: queue.Queue = queue.Queue()
        with self._lock:
            self._plain.append(inbox)
        return inbox

    def _deliver_forever(self) -> None:
        while True:
            event = self._outbox.get()
            for hook in self.hooks.wanting(event["type"]):
                threading.Thread(target=self.hooks.deliver, args=(hook, event), daemon=True).start()


def matches(type_: str, wanted: list[str]) -> bool:
    """`playback` takes `playback.*`; `*` takes everything."""
    return any(w == "*" or type_ == w or type_.startswith(w + ".") for w in wanted)


class Webhooks:
    def __init__(self, path: Path):
        self.path = path
        self._lock = threading.Lock()

    def _read(self) -> list[dict]:
        try:
            hooks = json.loads(self.path.read_text())
            return hooks if isinstance(hooks, list) else []
        except (OSError, ValueError):
            return []

    def _write(self, hooks: list[dict]) -> None:
        partial = self.path.with_suffix(".part")
        partial.write_text(json.dumps(hooks, indent=1))
        partial.chmod(0o600)
        partial.replace(self.path)

    def all(self) -> list[dict]:
        with self._lock:
            return self._read()

    def public(self) -> list[dict]:
        """Without the secrets."""
        return [{k: v for k, v in hook.items() if k != "secret"} for hook in self.all()]

    def add(self, url: str, types, name: str = "", secret: str | None = None, style: str = "plain") -> dict:
        if not isinstance(url, str) or not url.startswith(("http://", "https://")) or len(url) > 2000:
            raise ValueError("url must be an http(s) address")
        types = [types] if isinstance(types, str) else list(types or ["*"])
        if not all(isinstance(t, str) and t for t in types):
            raise ValueError("types must be event types or prefixes, or *")
        hook = {"id": secrets.token_hex(5), "name": (name or url)[:80], "url": url, "types": types,
                "secret": secret or secrets.token_urlsafe(24), "enabled": True, "created": time.time(),
                "style": style if style in ("plain", "hermes") else "plain",
                "lastStatus": None, "lastAt": None, "failingSince": None}
        with self._lock:
            hooks = self._read()
            hooks.append(hook)
            self._write(hooks)
        return hook

    def update(self, hook_id: str, **changes) -> dict | None:
        with self._lock:
            hooks = self._read()
            for hook in hooks:
                if hook["id"] == hook_id:
                    for name in ("url", "types", "name", "enabled", "style"):
                        if name in changes and changes[name] is not None:
                            hook[name] = changes[name]
                    if changes.get("enabled"):
                        hook["failingSince"] = None
                    self._write(hooks)
                    return {k: v for k, v in hook.items() if k != "secret"}
        return None

    def remove(self, hook_id: str) -> bool:
        with self._lock:
            hooks = self._read()
            kept = [hook for hook in hooks if hook["id"] != hook_id]
            if len(kept) == len(hooks):
                return False
            self._write(kept)
        return True

    def wanting(self, type_: str) -> list[dict]:
        return [hook for hook in self.all() if hook.get("enabled") and matches(type_, hook.get("types") or ["*"])]

    def deliver(self, hook: dict, event: dict) -> None:
        # Hermes's webhook adapter reads the type from `event_type` and checks GitHub's
        # signature header; any other receiver gets the event as it is.
        payload = {**event, "event_type": event["type"]} if hook.get("style") == "hermes" else event
        body = json.dumps(payload, separators=(",", ":"), ensure_ascii=False).encode()
        signature = hmac.new(hook["secret"].encode(), body, hashlib.sha256).hexdigest()
        headers = {
            "Content-Type": "application/json", "User-Agent": "music-server/2",
            "X-Music-Event": event["type"], "X-Music-Signature": f"sha256={signature}",
            "X-Music-Delivery": str(event["id"]), "X-Request-ID": f"music-{event['id']}",
        }
        if hook.get("style") == "hermes":
            headers["X-Hub-Signature-256"] = f"sha256={signature}"
        status = None
        for wait in (0, 5, 55):
            time.sleep(wait)
            request = urllib.request.Request(hook["url"], data=body, method="POST", headers=headers)
            try:
                with urllib.request.urlopen(request, timeout=10) as answer:
                    status = answer.status
                    break
            except urllib.error.HTTPError as error:
                status = error.code
                if 400 <= error.code < 500 and error.code not in (408, 429):
                    break
            except (OSError, ValueError) as error:
                status = f"{type(error).__name__}"
        self._record(hook["id"], status)

    def _record(self, hook_id: str, status) -> None:
        ok = isinstance(status, int) and 200 <= status < 300
        with self._lock:
            hooks = self._read()
            for hook in hooks:
                if hook["id"] != hook_id:
                    continue
                hook["lastStatus"], hook["lastAt"] = status, time.time()
                if ok:
                    hook["failingSince"] = None
                elif not hook.get("failingSince"):
                    hook["failingSince"] = time.time()
                elif time.time() - hook["failingSince"] > 86400:
                    hook["enabled"] = False
                    hook["disabledWhy"] = f"failing for a day (last: {status})"
                    log.warning("webhook %s switched off: %s", hook["name"], hook["disabledWhy"])
            self._write(hooks)
