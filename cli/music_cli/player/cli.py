"""The player's commands: `music here [play ...]` (status, and playing in this terminal with
a one-line live status) and `music daemon` (the player + the device link, in the background).

OWNER: the player agent (qwen/cli-player). `music here play` resolves the query through the
contract (search / album / playlist / starred), puts the list on, and watches the keys while it
sounds: space pauses, n and p move, q stops.
"""

from __future__ import annotations

import json
import os
import select
import socket
import sys
import termios
import time
import tty
import uuid
from pathlib import Path

import typer

from ..models import Song
from .control import Playback
from .queue import Queue

STATE_PATH = Path.home() / ".local" / "state" / "music-cli" / "here.json"
STATE_STALE = 120.0


def register(app: typer.Typer) -> None:
    """Add the player's commands to the root app (called by music_cli/cli.py)."""
    app.add_typer(here_app, name="here", help="Play in this terminal; `music here` shows what plays.")
    app.command("daemon", help="Play as a device: the player plus the link the other apps use.")(daemon)


here_app = typer.Typer(no_args_is_help=False, invoke_without_command=True)


@here_app.callback(invoke_without_command=True)
def here_status(ctx: typer.Context) -> None:
    """What plays here now, from the last state the player said (nothing when it is stale)."""
    if ctx.invoked_subcommand is not None:
        return
    try:
        state = json.loads(STATE_PATH.read_text())
    except (OSError, ValueError):
        typer.echo("nothing playing here")
        return
    if time.time() - float(state.get("at", 0)) > STATE_STALE:
        typer.echo("nothing playing here")
        return
    song = state.get("song") or {}
    mark = "▶" if state.get("isPlaying") else "⏸"
    typer.echo(f"{mark} {song.get('title', '?')} — {song.get('artist', '')}  "
               f"{_clock(state.get('elapsed', 0))} / {_clock(state.get('duration', 0))}")


@here_app.command("play")
def here_play(query: str = typer.Argument("", help="what to play"),
              album: str = typer.Option("", "--album"),
              playlist: str = typer.Option("", "--playlist"),
              liked: bool = typer.Option(False, "--liked", help="play the starred songs")) -> None:
    """Resolve the query to songs and play them in this terminal."""
    from ..commands import client_from_config
    client = client_from_config()
    songs = songs_for(client, query, album=album, playlist=playlist, liked=liked)
    if not songs:
        typer.echo("nothing to play", err=True)
        raise typer.Exit(code=1)
    run_terminal(Playback(url_for=client.stream_url), songs, headers=client.auth_headers())


def songs_for(client, query: str, album: str = "", playlist: str = "", liked: bool = False) -> list[Song]:
    """The list `music here play` should play, from the contract's reading methods."""
    if liked:
        return client.starred()
    if album:
        for hit in client.search(album or query).albums:
            if hit.id == album or hit.name.lower() == album.lower():
                return client.album(hit.id).songs
        return []
    if playlist:
        for listed in client.playlists():
            if listed.id == playlist or listed.name.lower() == playlist.lower():
                return client.playlist(listed.id).songs
        return []
    return client.search(query).songs


# MARK: - the terminal session

def run_terminal(playback: Playback, songs: list[Song], headers: dict[str, str] | None = None) -> None:
    """Play the list in this terminal: one line, keys while it sounds (space, n, p, q)."""
    playback.play(songs, headers=headers)
    _write_state(playback)
    playback.on_change = lambda change: _write_state(playback)
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    try:
        tty.setcbreak(fd)
        _render(playback)
        while playback.queue.songs:
            ready, _, _ = select.select([sys.stdin], [], [], 0.5)
            if not ready:
                _render(playback)
                continue
            key = sys.stdin.read(1)
            if key in (" ", "\x03"):
                playback.toggle()
            elif key == "n":
                if playback.next() is None:
                    break
            elif key == "p":
                playback.previous()
            elif key == "q":
                break
            _render(playback)
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)
        playback.stop()
        playback.mpv.shutdown()
        sys.stdout.write("\r\x1b[K")
        sys.stdout.flush()


def _render(playback: Playback) -> None:
    song = playback.queue.current()
    if song is None:
        return
    mark = "▶" if playback.playing() else "⏸"
    line = (f"{mark} {song.title} — {song.artist}  "
            f"{_clock(playback.elapsed())} / {_clock(playback.duration())}")
    sys.stdout.write("\r\x1b[K" + line)
    sys.stdout.flush()


def _clock(seconds: float) -> str:
    seconds = max(0, int(seconds))
    return f"{seconds // 60}:{seconds % 60:02d}"


def _write_state(playback: Playback) -> None:
    """The `music here` status: what the player last said, with the time it said it."""
    STATE_PATH.parent.mkdir(parents=True, exist_ok=True)
    state = playback.state()
    state["at"] = time.time()
    STATE_PATH.write_text(json.dumps(state))


# MARK: - the daemon

def daemon() -> None:
    """Run the player and the link: the terminal shows up as a device and obeys it."""
    from ..commands import client_from_config
    from .link import DeviceLink
    client = client_from_config()
    device_id = _device_id()
    name = _device_name()
    link = DeviceLink(client, device_id, name)
    link.playback.on_change = lambda change: link.publish("state", "now")
    typer.echo(f"linked as {name} ({device_id})")
    try:
        link.run()
    except KeyboardInterrupt:
        link.stop()


def _device_id() -> str:
    """A stable id for this terminal, kept in the config dir."""
    path = Path.home() / ".config" / "music-cli" / "device-id"
    try:
        stored = path.read_text().strip()
        if stored:
            return stored
    except OSError:
        pass
    fresh = f"cli-{uuid.uuid4().hex[:12]}"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(fresh)
    return fresh


def _device_name() -> str:
    from ..config import load
    name = load().device_name
    return name or f"{socket.gethostname()} terminal"