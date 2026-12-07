"""A small wrapper around an `mpv --idle --no-video --input-ipc-server=<socket>` process.

OWNER: the player agent (qwen/cli-player). mpv plays the stream (URL + headers from
SonicClient.auth_headers, through `--http-header-fields`); this speaks its JSON IPC over the unix
socket: commands out, property-watch events back. `--ao=null` whenever MUSIC_CLI_NO_AUDIO=1 (set for
the terminal client's tests) so nothing ever sounds from a test.

Nothing here polls in a loop: property changes arrive as they happen and go to whoever watches.
"""

from __future__ import annotations

import json
import os
import socket
import subprocess
import tempfile
import threading
import time
from collections.abc import Callable, Sequence

TIMEOUT = 5.0


class MpvError(Exception):
    """mpv would not do it (a failed command, a dead process, a timeout)."""


class MpvPlayer:
    def __init__(self, mpv: str = "mpv", extra_args: Sequence[str] = ()):
        self.mpv = mpv
        self.extra_args = list(extra_args)
        self.on_ended: Callable[[], None] | None = None    # fired when the song finishes
        self.on_idle: Callable[[], None] | None = None     # fired when it goes idle again
        self._proc: subprocess.Popen | None = None
        self._sock_path = ""
        self._conn: socket.socket | None = None
        self._reader: threading.Thread | None = None
        self._rid = 0
        self._lock = threading.Lock()
        self._pending: dict[int, dict] = {}
        self._watchers: dict[str, list[Callable[[object], None]]] = {}
        self._stopped = False

    # MARK: - life

    def start(self) -> None:
        """Spawn mpv and connect to its IPC socket."""
        fd, self._sock_path = tempfile.mkstemp(prefix="music-cli-mpv-", suffix=".sock")
        os.close(fd)
        os.unlink(self._sock_path)                      # mpv makes it itself
        args = [self.mpv, "--idle", "--no-video", "--really-quiet", "--no-terminal",
                f"--input-ipc-server={self._sock_path}"]
        if os.environ.get("MUSIC_CLI_NO_AUDIO") == "1":
            args.append("--ao=null")
        args += self.extra_args
        self._proc = subprocess.Popen(args, stdin=subprocess.DEVNULL,
                                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.time() + TIMEOUT
        while not os.path.exists(self._sock_path):
            if self._proc.poll() is not None:
                raise MpvError("mpv died starting up")
            if time.time() > deadline:
                raise MpvError("mpv never opened its IPC socket")
            time.sleep(0.02)
        self._conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._conn.connect(self._sock_path)
        self._conn.settimeout(1.0)
        self._reader = threading.Thread(target=self._read_loop, daemon=True)
        self._reader.start()

    def shutdown(self) -> None:
        """Tell mpv to quit, then make sure the process is gone and the socket removed."""
        self._stopped = True
        try:
            if self._proc is not None and self._proc.poll() is None:
                self.command("quit")
                self._proc.wait(timeout=TIMEOUT)
        except (MpvError, subprocess.TimeoutExpired):
            if self._proc is not None:
                self._proc.kill()
        finally:
            if self._conn is not None:
                self._conn.close()
            for path in (self._sock_path,):
                try:
                    os.unlink(path)
                except OSError:
                    pass

    # MARK: - the wire

    def command(self, *parts: object) -> None:
        """Send one IPC command, no answer awaited."""
        self._send({"command": list(parts)})

    def get(self, name: str) -> object:
        """Read one property now (blocks up to TIMEOUT)."""
        with self._lock:
            self._rid += 1
            rid = self._rid
            future: dict = {}
            self._pending[rid] = {"event": threading.Event(), "value": None}
            self._send({"command": ["get_property", name], "request_id": rid})
            entry = self._pending[rid]
        if not entry["event"].wait(TIMEOUT):
            self._pending.pop(rid, None)
            raise MpvError(f"mpv did not answer for {name!r}")
        return entry["value"]

    def watch(self, name: str, callback: Callable[[object], None]) -> None:
        """Call `callback(value)` whenever mpv reports a change of `name`."""
        self._watchers.setdefault(name, []).append(callback)
        with self._lock:
            self._rid += 1
            observer_id = self._rid
        self.command("observe_property", observer_id, name)

    def _send(self, message: dict) -> None:
        if self._conn is None:
            raise MpvError("mpv is not running")
        self._conn.sendall((json.dumps(message) + "\n").encode())

    def _read_loop(self) -> None:
        buf = b""
        assert self._conn is not None
        while not self._stopped:
            try:
                chunk = self._conn.recv(65536)
            except (TimeoutError, socket.timeout):
                continue
            except OSError:
                break
            if not chunk:
                break
            buf += chunk
            while b"\n" in buf:
                line, _, buf = buf.partition(b"\n")
                if line:
                    self._dispatch(line)
        if self._proc is not None and self._proc.poll() is None:
            self._proc.kill()

    def _dispatch(self, line: bytes) -> None:
        try:
            message = json.loads(line)
        except ValueError:
            return
        if "event" in message:                          # {"event": "property-change", ...}
            if message["event"] == "property-change":
                for callback in self._watchers.get(message.get("name", ""), ()):
                    try:
                        callback(message.get("data"))
                    except Exception:
                        pass
            return
        if "request_id" in message and message["request_id"] in self._pending:
            with self._lock:
                entry = self._pending.pop(message["request_id"])
            entry["value"] = message.get("data")     # replies carry "data", not "value"
            entry["event"].set()

    # MARK: - playing

    def load(self, url: str, headers: dict[str, str] | None = None) -> None:
        """Play a URL (the stream needs the auth header, as `--http-header-fields` entries)."""
        if headers:
            self.command("set_property", "http-header-fields",
                         [f"{k}: {v}" for k, v in headers.items()])
        self.command("loadfile", url, "replace")

    def pause(self) -> None:
        self.command("set_property", "pause", True)

    def resume(self) -> None:
        self.command("set_property", "pause", False)

    def toggle_pause(self) -> None:
        self.command("cycle", "pause")

    def seek(self, seconds: float, absolute: bool = False) -> None:
        """Jump to `seconds` into the song (`absolute`), or move that far (`relative`)."""
        self.command("seek", seconds, "absolute" if absolute else "relative")

    def set_volume(self, level: float) -> None:
        """0..100 (mpv's own scale; above 100 it goes louder)."""
        self.command("set_property", "volume", max(0.0, min(130.0, float(level))))

    def stop(self) -> None:
        """Stop the song; mpv itself stays up (`--idle`)."""
        self.command("stop")

    @property
    def running(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    def position(self) -> float:
        value = self.get("time-pos")
        return float(value) if value is not None else 0.0

    def duration(self) -> float:
        value = self.get("duration")
        return float(value) if value is not None else 0.0

    def paused(self) -> bool:
        return bool(self.get("pause"))

    def idle(self) -> bool:
        """No song loaded (mpv in its `--idle` rest)."""
        return bool(self.get("idle-active"))

    def watch_ended(self) -> None:
        """Fire `on_ended` when the loaded song finishes and mpv goes idle again
        (idle-active flips from False back to True: the song ended, not a failed load)."""
        was_idle = True

        def on_change(value: object) -> None:
            nonlocal was_idle
            idle = bool(value)
            if idle and not was_idle and self.on_ended is not None:
                self.on_ended()
            was_idle = idle

        self.watch("idle-active", on_change)