"""The devices, linked to the server: where the music plays, and the way to reach a device
on any network that can reach home (see docs/CONNECT.md).

**The link.** A device opens `GET /v2/link` with its key: a server-sent event stream that
stays open, down which the server sends `rpc` events (`{"rid", "op", ...}`) and a ping
every 15 s. The device answers each with `POST /v2/link/reply {"rid", "status", "body"}`,
and posts what it would tell a follower anyway to `POST /v2/link/frames`: the same
`hello`, `queue`, `state` and `now` frames its own event streams carry, and `session`, the
shared queue. Nothing on a timer: a frame is news.

**Relayed.** Each linked device is presented at `/v2/devices/<id>/` with the paths it
serves itself (`v1/events`, `v1/now`, `v1/now/events`, `v1/queue`, `v1/command`,
`v1/release`, `v1/info`): the frames it posted, replayed to a newcomer and then passed on
as they come, and the rest carried over the link. A device reached through here looks the
same as one reached directly, so the apps have one code path for both.

**Playback events** come from the `state` frames: a song starting, a pause, a seek, the
music moving from one device to another."""

from __future__ import annotations

import asyncio
import json
import logging
import secrets
import time
from dataclasses import dataclass, field
from pathlib import Path

log = logging.getLogger("sonic.devices")

RPC_TIMEOUT = 10.0
PING = 15.0


@dataclass
class Device:
    id: str
    name: str
    kind: str = "unknown"            # "ios", "linux", ...
    version: str = ""
    addresses: list[str] = field(default_factory=list)
    port: int | None = None
    linked: bool = False
    linked_at: float | None = None
    last_seen: float | None = None
    frames: dict[str, str] = field(default_factory=dict)      # name -> data (JSON text)
    frame_at: dict[str, float] = field(default_factory=dict)  # name -> when it came
    state: dict | None = None
    state_at: float | None = None
    played_at: float | None = None                              # last time it was playing
    played_since: float | None = None                           # when it last started playing

    def json(self) -> dict:
        state = self.state or {}
        song = state.get("song") or {}
        return {
            "id": self.id, "name": self.name, "kind": self.kind, "version": self.version,
            "addresses": self.addresses, "port": self.port, "online": self.linked,
            "linkedAt": self.linked_at, "lastSeen": self.last_seen, "playedAt": self.played_at,
            "playing": bool(state.get("isPlaying")),
            "song": {k: song.get(k) for k in ("id", "title", "artist", "album", "coverArt", "duration")} if song else None,
            "elapsed": self.elapsed(), "volume": state.get("volume"),
        }

    def elapsed(self) -> float | None:
        """Where the song is now, worked out from the last state and the time since."""
        if not self.state:
            return None
        elapsed = float(self.state.get("elapsed") or 0)
        if self.state.get("isPlaying") and not self.state.get("isBuffering") and self.state_at:
            elapsed += (time.time() - self.state_at) * float(self.state.get("speed") or 1)
        duration = float(self.state.get("duration") or 0)
        return round(min(elapsed, duration) if duration else elapsed, 2)


class Unreachable(Exception):
    pass


class Hub:
    def __init__(self, data_dir: Path, emit):
        self.path = data_dir / "devices.json"
        self.session_path = data_dir / "session.json"
        self.emit = emit
        self.devices: dict[str, Device] = {}
        self._down: dict[str, asyncio.Queue] = {}                # device id -> its link's outbox
        self._pending: dict[str, asyncio.Future] = {}
        self._followers: dict[tuple[str, str], set[asyncio.Queue]] = {}   # (device, stream) -> inboxes
        self.session: dict | None = None
        self._load()

    # MARK: - Keeping

    def _load(self) -> None:
        try:
            for item in json.loads(self.path.read_text()):
                device = Device(id=item["id"], name=item.get("name") or item["id"], kind=item.get("kind", "unknown"),
                                version=item.get("version", ""), addresses=item.get("addresses") or [],
                                port=item.get("port"), last_seen=item.get("lastSeen"), played_at=item.get("playedAt"))
                self.devices[device.id] = device
        except (OSError, ValueError, KeyError, TypeError):
            pass
        try:
            self.session = json.loads(self.session_path.read_text())
        except (OSError, ValueError):
            self.session = None

    def _save(self) -> None:
        items = [{"id": d.id, "name": d.name, "kind": d.kind, "version": d.version, "addresses": d.addresses,
                  "port": d.port, "lastSeen": d.last_seen, "playedAt": d.played_at} for d in self.devices.values()]
        partial = self.path.with_suffix(".part")
        partial.write_text(json.dumps(items, indent=1))
        partial.replace(self.path)

    # MARK: - Which device

    def listing(self) -> list[dict]:
        return [d.json() for d in sorted(self.devices.values(), key=lambda d: (not d.linked, -(d.last_seen or 0)))]

    def find(self, name_or_id: str | None) -> Device | None:
        if not name_or_id:
            return self.active()
        wanted = name_or_id.strip().lower()
        for device in self.devices.values():
            if device.id.lower() == wanted:
                return device
        matches = [d for d in self.devices.values() if wanted in d.name.lower() or wanted == d.kind]
        matches.sort(key=lambda d: (not d.linked, -(d.played_at or 0)))
        return matches[0] if matches else None

    def active(self) -> Device | None:
        """Where music is playing now; else the device that played last (his choice, 12-03)."""
        online = [d for d in self.devices.values() if d.linked]
        playing = [d for d in online if d.state and d.state.get("isPlaying")]
        if playing:
            return max(playing, key=lambda d: d.state_at or 0)
        candidates = online or list(self.devices.values())
        if not candidates:
            return None
        return max(candidates, key=lambda d: (d.played_at or 0, d.last_seen or 0))

    # MARK: - The link

    async def link(self, device_id: str, name: str, kind: str, version: str, addresses: list[str],
                   port: int | None):
        """The stream down to a device, for as long as it stays open."""
        device = self.devices.get(device_id) or Device(id=device_id, name=name)
        device.name, device.kind, device.version = name or device.name, kind or device.kind, version
        device.addresses, device.port = addresses or device.addresses, port or device.port
        device.linked, device.linked_at, device.last_seen = True, time.time(), time.time()
        self.devices[device_id] = device
        self._save()
        outbox: asyncio.Queue = asyncio.Queue()
        previous = self._down.get(device_id)
        if previous is not None:
            previous.put_nowait(None)          # a second link replaces the first
        self._down[device_id] = outbox
        self.emit("device.online", {"device": device_id, "name": device.name, "kind": device.kind})
        self._tell_devices(but=device_id)
        try:
            yield f"event: linked\ndata: {json.dumps({'devices': self.listing(), 'session': self.session})}\n\n"
            while True:
                try:
                    message = await asyncio.wait_for(outbox.get(), timeout=PING)
                except asyncio.TimeoutError:
                    yield ": ping\n\n"
                    continue
                if message is None:
                    return
                if isinstance(message, tuple):          # (event name, data): news, not an rpc
                    yield f"event: {message[0]}\ndata: {json.dumps(message[1], separators=(',', ':'))}\n\n"
                    continue
                yield f"event: rpc\ndata: {json.dumps(message, separators=(',', ':'))}\n\n"
        finally:
            if self._down.get(device_id) is outbox:
                del self._down[device_id]
                device.linked = False
                device.last_seen = time.time()
                self._save()
                self.emit("device.offline", {"device": device_id, "name": device.name})
                self._tell_devices()
                # A device gone is not playing any more, as far as anyone here can tell.
                for stream in ("events", "now"):
                    for inbox in self._followers.get((device_id, stream), set()):
                        inbox.put_nowait(None)

    def _tell_devices(self, but: str | None = None) -> None:
        """Every linked device hears that the list changed: who is linked now, and where."""
        listing = {"devices": self.listing()}
        for device_id, outbox in list(self._down.items()):
            if device_id != but:
                outbox.put_nowait(("devices", listing))

    def frames(self, device_id: str, frames: list[dict]) -> None:
        """What a device posted: kept, passed on, and read for playback events."""
        device = self.devices.get(device_id)
        if device is None:
            raise KeyError(device_id)
        device.last_seen = time.time()
        for frame in frames:
            name, data = frame.get("name"), frame.get("data")
            if not isinstance(name, str) or not isinstance(data, str):
                continue
            stream = "now" if name == "now" else ("session" if name == "session" else "events")
            device.frames[name] = data
            device.frame_at[name] = time.time()
            if name == "state":
                self._read_state(device, data)
            elif name == "session":
                self._read_session(device, data)
                continue
            text = f"event: {name}\ndata: {data}\n\n"
            for inbox in list(self._followers.get((device_id, stream), set())):
                if inbox.qsize() < 500:
                    inbox.put_nowait(text)

    def _read_state(self, device: Device, data: str) -> None:
        try:
            state = json.loads(data)
        except ValueError:
            return
        before, before_at = device.state, device.state_at
        device.state, device.state_at = state, time.time()
        if state.get("isPlaying"):
            device.played_at = time.time()
            if not (before or {}).get("isPlaying"):
                device.played_since = time.time()
        song = state.get("song") or {}
        old_song = (before or {}).get("song") or {}
        summary = {"device": device.id, "deviceName": device.name,
                   "song": {k: song.get(k) for k in ("id", "title", "artist", "album", "duration", "coverArt")} if song else None,
                   "elapsed": state.get("elapsed")}
        playing, was_playing = bool(state.get("isPlaying")), bool((before or {}).get("isPlaying"))
        if song.get("id") and song.get("id") != old_song.get("id") and playing:
            moved_from = self._moved_from(device, song.get("id"))
            if moved_from:
                self.emit("playback.moved", {**summary, "from": moved_from.id, "fromName": moved_from.name})
            self.emit("playback.started", summary)
        elif playing and not was_playing:
            moved_from = self._moved_from(device, song.get("id"))
            if moved_from:
                self.emit("playback.moved", {**summary, "from": moved_from.id, "fromName": moved_from.name})
            self.emit("playback.resumed", summary)
        elif was_playing and not playing:
            self.emit("playback.stopped" if not song else "playback.paused", summary)
            # Paused because the music went to another device, which started the same song
            # moments ago: a move, told from this side.
            taker = self._taken_by(device, song.get("id"))
            if taker:
                self.emit("playback.moved", {**summary, "device": taker.id, "deviceName": taker.name,
                                             "from": device.id, "fromName": device.name})
        elif before and song.get("id") == old_song.get("id") and before_at \
                and not state.get("isBuffering") and not before.get("isBuffering"):
            # Time passes only while it sounds: a device "playing" while still opening the
            # track stands still, which is not a seek.
            moving = was_playing and not before.get("isBuffering")
            expected = float(before.get("elapsed") or 0) + (
                (time.time() - before_at) * float(before.get("speed") or 1) if moving else 0)
            if abs(float(state.get("elapsed") or 0) - expected) > 5 and time.time() - (device.played_since or 0) > 5:
                self.emit("playback.seeked", {**summary, "from": round(expected, 1)})

    def _moved_from(self, device: Device, song_id: str | None) -> Device | None:
        """Another device that had this song, and stopped within the last half minute."""
        for other in self.devices.values():
            if other.id == device.id or not other.state:
                continue
            other_song = (other.state.get("song") or {}).get("id")
            if other_song == song_id and not other.state.get("isPlaying") and other.state_at \
                    and time.time() - other.state_at < 30:
                return other
        return None

    def _taken_by(self, device: Device, song_id: str | None) -> Device | None:
        """Another device playing this song, started within the last half minute."""
        for other in self.devices.values():
            if other.id == device.id or not other.state or not other.state.get("isPlaying"):
                continue
            if (other.state.get("song") or {}).get("id") == song_id and other.played_since \
                    and time.time() - other.played_since < 30:
                return other
        return None

    def _read_session(self, device: Device, data: str) -> None:
        """The shared queue, as its authority published it: kept if newer."""
        try:
            session = json.loads(data)
        except ValueError:
            return
        if not isinstance(session, dict):
            return
        if self.session and _version(session) <= _version(self.session):
            return
        changed = (self.session or {}).get("listID") != session.get("listID") or \
            (self.session or {}).get("count") != session.get("count")
        self.session = session
        partial = self.session_path.with_suffix(".part")
        partial.write_text(data)
        partial.replace(self.session_path)
        for other_id, outbox in list(self._down.items()):
            if other_id != device.id:
                outbox.put_nowait(("session", session))
        text = f"event: session\ndata: {data}\n\n"
        for followed in self.devices:
            for inbox in list(self._followers.get((followed, "session"), set())):
                inbox.put_nowait(text)
        for inbox in list(self._followers.get(("*", "session"), set())):
            inbox.put_nowait(text)
        if changed:
            self.emit("queue.changed", {"device": device.id, "deviceName": device.name,
                                        "count": session.get("count"), "source": session.get("source")})

    # MARK: - Following a device through here

    async def follow(self, device_id: str, stream: str):
        """`v1/events` (stream "events"), `v1/now/events` ("now") or the session, relayed."""
        device = self.devices.get(device_id)
        if device is None and device_id != "*":
            raise KeyError(device_id)
        inbox: asyncio.Queue = asyncio.Queue()
        self._followers.setdefault((device_id, stream), set()).add(inbox)
        try:
            if stream == "events":
                for name in ("hello", "queue", "state"):
                    if device and name in device.frames:
                        yield f"event: {name}\ndata: {device.frames[name]}\n\n"
            elif stream == "now" and device and "now" in device.frames:
                yield f"event: now\ndata: {device.frames['now']}\n\n"
            elif stream == "session" and self.session is not None:
                yield f"event: session\ndata: {json.dumps(self.session, separators=(',', ':'))}\n\n"
            while True:
                try:
                    text = await asyncio.wait_for(inbox.get(), timeout=PING)
                except asyncio.TimeoutError:
                    yield ": ping\n\n"
                    continue
                if text is None:
                    return
                yield text
        finally:
            self._followers[(device_id, stream)].discard(inbox)

    # MARK: - Asking a device

    async def ask(self, device_id: str, op: str, timeout: float = RPC_TIMEOUT, **body) -> tuple[int, object]:
        """Something only the device can do or say, over its link: (status, answer)."""
        outbox = self._down.get(device_id)
        if outbox is None:
            raise Unreachable(f"{self.devices[device_id].name if device_id in self.devices else device_id} "
                              "is not linked to the server now")
        rid = secrets.token_hex(8)
        future = asyncio.get_running_loop().create_future()
        self._pending[rid] = future
        outbox.put_nowait({"rid": rid, "op": op, **body})
        try:
            status, answer = await asyncio.wait_for(future, timeout=timeout)
        except asyncio.TimeoutError as error:
            raise Unreachable("the device did not answer in time") from error
        finally:
            self._pending.pop(rid, None)
        return status, answer

    def reply(self, rid: str, status: int, body) -> bool:
        future = self._pending.get(rid)
        if future is None or future.done():
            return False
        future.set_result((status, body))
        return True

    def now(self, device_id: str, extrapolated: bool = False) -> dict | None:
        """The device's last `now` frame; with `extrapolated`, its time moved on to this moment
        if it was playing then."""
        device = self.devices.get(device_id)
        if device is None or "now" not in device.frames:
            return None
        now = json.loads(device.frames["now"])
        if extrapolated:
            at = device.frame_at.get("now")
            state = now.get("state") or {}
            if at and state.get("isPlaying") and not state.get("isBuffering"):
                state["elapsed"] = float(state.get("elapsed") or 0) + (time.time() - at) * float(state.get("speed") or 1)
        return now


def _version(session: dict) -> tuple:
    version = session.get("version") or {}
    return (int(version.get("counter") or 0), str(version.get("device") or ""))
