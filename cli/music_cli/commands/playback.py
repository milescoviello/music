"""Playing and controlling: `now`, `devices`, `play`, `radio`, `liked`, the transport buttons, `queue`.

OWNER: the CLI agent (qwen/cli-commands).
"""

from __future__ import annotations

import typer
from rich import box
from rich.table import Table

from ..api import SonicClient, SonicError
from . import (bar, clock, current_song, echo_json, fail, friendly, get_client, match_name, parse_time,
               resolve_device, wants_json)

_console_inst = None


def _console():
    global _console_inst
    if _console_inst is None:
        from rich.console import Console
        _console_inst = Console()
    return _console_inst


def _table(title: str = "") -> Table:
    return Table(title=title, box=box.SIMPLE_HEAVY, header_style="bold", expand=False)


def _client_call(fn, *args, **kwargs):
    """Run one client call; a SonicError becomes one friendly line on stderr, exit 1."""
    try:
        return fn(*args, **kwargs)
    except SonicError as err:
        fail(friendly(err))


# --- now ---------------------------------------------------------------------

def now(ctx: typer.Context) -> None:
    """What is playing: song, artist, album, device, progress, state."""
    client = get_client()
    np = _client_call(client.now)
    if wants_json(ctx):
        echo_json(np)
        return
    song = None
    if 0 <= np.position < len(np.queue):
        song = np.queue[np.position]
    elif np.device and np.device.song:
        song = np.device.song
    if song is None:
        _console().print("[dim]nothing playing[/dim]")
        return
    state = "[green]▶ playing[/green]" if np.playing else "[yellow]❚❚ paused[/yellow]"
    _console().print(f"[bold]{song.title}[/bold] — {song.artist or '?'}")
    if song.album:
        _console().print(f"   {song.album}{'  (' + str(song.year) + ')' if song.year else ''}")
    if np.device:
        _console().print(f"   on {np.device.name}  [dim]vol {np.device.volume}[/dim]")
    _console().print(f"   {state}")
    elapsed = np.elapsed or (np.device.elapsed if np.device else 0.0)
    total = float(song.duration or 0)
    if total > 0:
        _console().print(f"   {bar(elapsed, total)}  {clock(elapsed)} / {clock(total)}")


# --- devices -----------------------------------------------------------------

def devices(ctx: typer.Context) -> None:
    """The devices this key can see."""
    client = get_client()
    items = _client_call(client.devices)
    if wants_json(ctx):
        echo_json(items)
        return
    table = _table("devices")
    table.add_column("name")
    table.add_column("id", style="dim")
    table.add_column("kind")
    table.add_column("online")
    table.add_column("playing")
    table.add_column("volume")
    table.add_column("now")
    for d in items:
        now_line = f"{d.song.title} — {d.song.artist}" if d.song else ""
        table.add_row(d.name, d.id, d.kind, "yes" if d.online else "no", "yes" if d.playing else "",
                      str(d.volume), now_line)
    _console().print(table)


# --- play --------------------------------------------------------------------

def play(ctx: typer.Context, query: str = typer.Argument(None, help="What to play; the best song match wins."),
         album: str = typer.Option(None, "--album", help="Play an album by name or id."),
         artist: str = typer.Option(None, "--artist", help="Play an artist by name or id."),
         playlist: str = typer.Option(None, "--playlist", help="Play a playlist by name or id."),
         device: str = typer.Option(None, "--device", help="Play on this device (name or id)."),
         shuffle: bool = typer.Option(False, "--shuffle", help="Shuffle the queue.")) -> None:
    """Play something: a search, an album, an artist or a playlist."""
    client = get_client()
    dev = resolve_device(client, device)
    kinds = [(k, v) for k, v in (("--album", album), ("--artist", artist), ("--playlist", playlist)) if v]
    if query and kinds:
        fail("give either a search or one of --album/--artist/--playlist, not both")
    if not query and not kinds:
        fail("play what? a search, or --album/--artist/--playlist <name>")
    if query:
        results = _client_call(client.search, query)
        if not results.songs:
            fail(f"nothing found for {query!r}")
        song = results.songs[0]
        answer = _client_call(client.play, "song", id=song.id, device=dev, shuffle=shuffle)
        if wants_json(ctx):
            echo_json(answer)
        else:
            _console().print(f"playing [bold]{song.title}[/bold] — {song.artist or '?'}")
        return
    kind, ref = kinds[0][0].lstrip("-"), kinds[0][1]
    if kind not in ("album", "artist", "playlist"):  # cannot happen; belt and braces
        fail(f"unknown kind {kind!r}")
    if kind == "album":
        ref = _album_id(client, ref)
    elif kind == "artist":
        ref = match_name([(a.id, a.name) for a in _client_call(client.artists)], ref, "artist")
    else:
        ref = _playlist_id(client, ref)
    answer = _client_call(client.play, kind, id=ref, device=dev, shuffle=shuffle)
    if wants_json(ctx):
        echo_json(answer)
    else:
        _console().print(f"playing {kind} {ref}")


def _album_id(client: SonicClient, ref: str) -> str:
    """An album by name (matched against the library list) or by id."""
    try:
        album = client.album(ref)
        return album.id
    except SonicError:
        pass
    return match_name([(a.id, a.name) for a in _client_call(client.albums)], ref, "album")


def _playlist_id(client: SonicClient, ref: str) -> str:
    """A playlist by id, or by name matched against the list."""
    try:
        pl = client.playlist(ref)
        return pl.id
    except SonicError:
        pass
    return match_name([(p.id, p.name) for p in _client_call(client.playlists)], ref, "playlist")


def radio(ctx: typer.Context, query: str = typer.Argument(..., help="Seed for the radio."),
          device: str = typer.Option(None, "--device")) -> None:
    """Play a radio seeded by a search."""
    client = get_client()
    dev = resolve_device(client, device)
    answer = _client_call(client.play, "radio", query=query, device=dev)
    if wants_json(ctx):
        echo_json(answer)
    else:
        _console().print(f"radio for {query!r} is on{f' {dev}' if dev else ''}")


def liked(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
    """Play the liked songs."""
    client = get_client()
    dev = resolve_device(client, device)
    answer = _client_call(client.play, "liked", device=dev)
    if wants_json(ctx):
        echo_json(answer)
    else:
        _console().print("playing liked songs")


# --- transport buttons ---------------------------------------------------------

def _control(ctx: typer.Context, action: str, device: str | None, value: float | None = None,
             said: str = "") -> None:
    client = get_client()
    dev = resolve_device(client, device)
    answer = _client_call(client.control, action, device=dev, value=value)
    if wants_json(ctx):
        echo_json(answer)
    elif said:
        _console().print(said)


def pause(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
    """Pause."""
    _control(ctx, "pause", device, said="paused")


def resume(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
    """Resume playing."""
    _control(ctx, "play", device, said="resumed")


def toggle(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
    """Pause or resume."""
    _control(ctx, "toggle", device, said="toggled")


def next_(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
    """Skip to the next song."""
    _control(ctx, "next", device, said="next")


def prev(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
    """Go back to the previous song."""
    _control(ctx, "previous", device, said="previous")


def seek(ctx: typer.Context, when: str = typer.Argument(..., help="+10, -10 or 1:23"),
         device: str = typer.Option(None, "--device")) -> None:
    """Seek by seconds or to a position like 1:23 (signed to move relative)."""
    try:
        value = parse_time(when)
    except ValueError:
        fail(f"cannot read the time {when!r}: use +10, -10 or 1:23")
        return
    _control(ctx, "seek", device, value=value, said=f"seeked to {value:+g}s")


def volume(ctx: typer.Context, level: str = typer.Argument(..., help="0-100, or +5 / -5"),
           device: str = typer.Option(None, "--device")) -> None:
    """Set the volume, or nudge it by +N / -N."""
    text = level.strip()
    relative = text[:1] in ("+", "-")
    try:
        amount = float(text)
    except ValueError:
        fail(f"cannot read the volume {level!r}: use 0-100 or +5 / -5")
        return
    client = get_client()
    if relative:
        dev = resolve_device(client, device or _active_device(client))
        if dev is None:
            fail("which device? pass --device NAME")
            return
        current = next((d.volume for d in _client_call(client.devices) if d.id == dev), None)
        if current is None:
            fail(f"cannot see the volume of {dev!r}")
            return
        amount = max(0.0, min(100.0, current + amount))
        _control(ctx, "volume", dev, value=amount, said=f"volume {amount:g}")
        return
    amount = max(0.0, min(100.0, amount))
    dev = resolve_device(client, device)
    _control(ctx, "volume", dev, value=amount, said=f"volume {amount:g}")


def _active_device(client: SonicClient) -> str | None:
    """The device that is playing, else the first online one — for relative volume without --device."""
    for d in _client_call(client.devices):
        if d.playing:
            return d.id
    for d in _client_call(client.devices):
        if d.online:
            return d.id
    return None


# --- queue ---------------------------------------------------------------------

def queue_group() -> typer.Typer:
    """The `music queue` group: bare `music queue` shows, `music queue add` appends."""
    group = typer.Typer(name="queue", help="The queue.", invoke_without_command=True, no_args_is_help=False)

    @group.callback(invoke_without_command=True)
    def show(ctx: typer.Context, device: str = typer.Option(None, "--device")) -> None:
        """Show the queue (or `music queue add <query>`)."""
        if ctx.invoked_subcommand is not None:
            return
        client = get_client()
        dev = resolve_device(client, device)
        np = _client_call(client.queue, dev)
        if wants_json(ctx):
            echo_json(np)
            return
        if not np.queue:
            _console().print("[dim]the queue is empty[/dim]")
            return
        table = _table(f"queue — {np.raw.get('source', '') or 'queue'}"
                       + (f"  [dim]{np.repeat_mode}[/dim]" if np.repeat_mode else ""))
        table.add_column("#", justify="right", style="dim")
        table.add_column("title")
        table.add_column("artist")
        for i, song in enumerate(np.queue):
            mark = "▶" if i == np.position else " "
            table.add_row(mark + str(i + 1), f"[bold]{song.title}[/bold]" if i == np.position else song.title,
                          song.artist or "?")
        _console().print(table)

    @group.command(name="add")
    def add(ctx: typer.Context, query: str = typer.Argument(..., help="What to add (best song match wins)."),
            next: bool = typer.Option(False, "--next", help="Play it right after the current song.")) -> None:
        """Add a song to the queue."""
        client = get_client()
        results = _client_call(client.search, query)
        if not results.songs:
            fail(f"nothing found for {query!r}")
        song = results.songs[0]
        answer = _client_call(client.enqueue, [song.id], next=next)
        if wants_json(ctx):
            echo_json(answer)
        else:
            _console().print(f"added {song.title} — {song.artist or '?'}{ ' (next)' if next else ''}")

    return group


_NEGATIVE_OK = {"ignore_unknown_options": True, "allow_extra_args": True}  # so `seek -10` parses, not as an option


def register(app: typer.Typer) -> None:
    app.command(name="now", help="What is playing.")(now)
    app.command(name="devices", help="The devices.")(devices)
    app.command(name="play", help="Play a search, album, artist or playlist.")(play)
    app.command(name="radio", help="Play a radio seeded by a search.")(radio)
    app.command(name="liked", help="Play the liked songs.")(liked)
    app.command(name="pause", help="Pause.")(pause)
    app.command(name="resume", help="Resume playing.")(resume)
    app.command(name="toggle", help="Pause or resume.")(toggle)
    app.command(name="next", help="Skip to the next song.")(next_)
    app.command(name="prev", help="Back to the previous song.")(prev)
    app.command(name="seek", help="Seek: +10, -10 or 1:23.", context_settings=_NEGATIVE_OK)(seek)
    app.command(name="volume", help="0-100, or +5 / -5.", context_settings=_NEGATIVE_OK)(volume)
    app.add_typer(queue_group())