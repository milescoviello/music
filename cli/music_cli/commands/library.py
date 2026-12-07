"""Looking things up and marking them: search, lyrics, like/rate, playlists, history, stats, status.

OWNER: the CLI agent (qwen/cli-commands).
"""

from __future__ import annotations

import time

import typer
from rich import box
from rich.table import Table

from ..api import SonicClient, SonicError
from ..models import Lyrics
from . import clock, current_song, echo_json, fail, friendly, get_client, match_name, wants_json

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
    try:
        return fn(*args, **kwargs)
    except SonicError as err:
        fail(friendly(err))


def _song_table(songs, title: str) -> Table:
    table = _table(title)
    table.add_column("#", justify="right", style="dim")
    table.add_column("title")
    table.add_column("artist")
    table.add_column("album")
    table.add_column("time", justify="right", style="dim")
    for i, song in enumerate(songs, 1):
        table.add_row(str(i), song.title, song.artist or "?", song.album or "", clock(song.duration))
    return table


# --- search --------------------------------------------------------------------

def search(ctx: typer.Context, query: str = typer.Argument(...),
           songs: bool = typer.Option(False, "--songs", help="Only songs."),
           albums: bool = typer.Option(False, "--albums", help="Only albums."),
           artists: bool = typer.Option(False, "--artists", help="Only artists."),
           limit: int = typer.Option(20, "--limit", min=1, help="How many of each.")) -> None:
    """Search songs, albums and artists."""
    client = get_client()
    results = _client_call(client.search, query, limit)
    if wants_json(ctx):
        echo_json(results)
        return
    chosen = [k for k, on in (("songs", songs), ("albums", albums), ("artists", artists)) if on]
    if not chosen:
        chosen = ["songs", "albums", "artists"]
    for kind in chosen:
        items = getattr(results, kind)[:limit]
        if not items:
            _console().print(f"[dim]no {kind} for {query!r}[/dim]")
            continue
        if kind == "songs":
            _console().print(_song_table(items, f"songs — {query!r}"))
        elif kind == "albums":
            table = _table(f"albums — {query!r}")
            table.add_column("name")
            table.add_column("artist")
            table.add_column("year", justify="right", style="dim")
            table.add_column("songs", justify="right", style="dim")
            for a in items:
                table.add_row(a.name, a.artist or "?", str(a.year or ""), str(a.song_count))
            _console().print(table)
        else:
            table = _table(f"artists — {query!r}")
            table.add_column("name")
            table.add_column("albums", justify="right", style="dim")
            for ar in items:
                table.add_row(ar.name, str(ar.album_count))
            _console().print(table)


# --- lyrics --------------------------------------------------------------------

LYRICS_POLL = 1.0  # seconds between polls in --follow; tests shrink it
_sleep = time.sleep  # tests patch this instead of the clock


def lyrics(ctx: typer.Context, follow: bool = typer.Option(False, "--follow",
                                                           help="Print synced lines as they are sung, until Ctrl-C.")) -> None:
    """The lyrics of the current song."""
    client = get_client()
    song = current_song(client)
    data = _client_call(client.lyrics, song.id)
    if data is None:
        fail(f"no lyrics for {song.title!r} — {song.artist or '?'}")
        return
    if wants_json(ctx):
        echo_json(data)
        return
    if not follow:
        _print_lyrics(data)
        return
    _follow_lyrics(client, song.id, data)


def _print_lyrics(data: Lyrics) -> None:
    for line in data.lines:
        prefix = f"[{clock(line.start)}] " if line.start is not None else ""
        _console().print(f"{prefix}{line.text}")


def _follow_lyrics(client: SonicClient, song_id: str, data: Lyrics) -> None:
    """Print each synced line once, as elapsed time passes; Ctrl-C stops."""
    if not data.synced:
        _console().print("[dim]these lyrics are not synced; showing them all[/dim]")
        _print_lyrics(data)
        return
    lines = [l for l in data.lines if l.start is not None]
    shown = 0
    _console().print("[dim]following… Ctrl-C to stop[/dim]")
    try:
        while True:
            np = client.now()
            song = None
            if 0 <= np.position < len(np.queue):
                song = np.queue[np.position]
            if song is None or song.id != song_id:
                _console().print("[dim]the song changed[/dim]")
                return
            elapsed = np.elapsed or (np.device.elapsed if np.device else 0.0)
            while shown < len(lines) and (lines[shown].start or 0.0) <= elapsed:
                _console().print(f"[{clock(lines[shown].start or 0.0)}] {lines[shown].text}")
                shown += 1
            _sleep(LYRICS_POLL)
    except KeyboardInterrupt:
        _console().print()


def _mark(query: str | None) -> str:
    """The song id to act on: the best search match for `query`, else the current song."""
    client = get_client()
    if query:
        results = _client_call(client.search, query)
        if not results.songs:
            fail(f"nothing found for {query!r}")
        return results.songs[0].id
    return current_song(client).id


def like(ctx: typer.Context, query: str = typer.Argument(None, help="Which song; default: what is playing.")) -> None:
    """Like a song (the current one by default)."""
    song_id = _mark(query)
    _client_call(get_client().like, song_id)
    _console().print("liked")


def unlike(ctx: typer.Context, query: str = typer.Argument(None, help="Which song; default: what is playing.")) -> None:
    """Un-like a song (the current one by default)."""
    song_id = _mark(query)
    _client_call(get_client().unlike, song_id)
    _console().print("unliked")


def rate(ctx: typer.Context, stars: int = typer.Argument(..., help="0 to 5 (0 removes the rating)."),
         query: str = typer.Argument(None, help="Which song; default: what is playing.")) -> None:
    """Rate the current song (or one by search)."""
    if not 0 <= stars <= 5:
        fail("rate 0 to 5 stars")
        return
    song_id = _mark(query)
    _client_call(get_client().rate, song_id, stars)
    _console().print("rated " + "★" * stars + "☆" * (5 - stars) if stars else "rating removed")


# --- playlists -------------------------------------------------------------------

def playlists(ctx: typer.Context) -> None:
    """The playlists."""
    client = get_client()
    items = _client_call(client.playlists)
    if wants_json(ctx):
        echo_json(items)
        return
    table = _table("playlists")
    table.add_column("name")
    table.add_column("id", style="dim")
    table.add_column("songs", justify="right")
    table.add_column("time", justify="right", style="dim")
    table.add_column("owner")
    for p in items:
        table.add_row(p.name, p.id, str(p.song_count), clock(p.duration), p.owner or "")
    _console().print(table)


def playlist(ctx: typer.Context, ref: str = typer.Argument(..., help="Name or id.")) -> None:
    """Show one playlist's songs."""
    client = get_client()
    try:
        pl_id = match_name([(p.id, p.name) for p in _client_call(client.playlists)], ref, "playlist")
        pl = _client_call(client.playlist, pl_id)
    except SystemExit:
        pl = _client_call(client.playlist, ref)  # an id the list did not show
    if wants_json(ctx):
        echo_json(pl)
        return
    _console().print(f"[bold]{pl.name}[/bold] — {pl.song_count} songs, {clock(pl.duration)}"
                     + (f"  [dim]by {pl.owner}[/dim]" if pl.owner else ""))
    if not pl.songs:
        _console().print("[dim](empty)[/dim]")
        return
    _console().print(_song_table(pl.songs, ""))


# --- history, stats, status --------------------------------------------------------

def history(ctx: typer.Context, limit: int = typer.Option(20, "--limit", min=1)) -> None:
    """What was played lately."""
    client = get_client()
    items = _client_call(client.history, limit)
    if wants_json(ctx):
        echo_json(items)
        return
    if not items:
        _console().print("[dim]nothing yet[/dim]")
        return
    table = _table("heard lately")
    table.add_column("when", style="dim")
    table.add_column("title")
    table.add_column("artist")
    table.add_column("source", style="dim")
    for item in items:
        song = item.get("song") or {}
        when = time.strftime("%m-%d %H:%M", time.localtime(item.get("at", 0)))
        table.add_row(when, song.get("title", "?"), song.get("artist", "?"), item.get("source", ""))
    _console().print(table)


def stats(ctx: typer.Context) -> None:
    """Listening statistics."""
    client = get_client()
    data = _client_call(client.stats)
    if wants_json(ctx):
        echo_json(data)
        return
    _console().print(f"[bold]{data.get('period', '?')}[/bold]: {data.get('plays', 0)} plays, "
                     f"{data.get('minutes', 0)} minutes, {data.get('artists', 0)} artists, {data.get('songs', 0)} songs")
    top = _table("top artists")
    top.add_column("artist")
    top.add_column("plays", justify="right")
    top.add_column("minutes", justify="right")
    for a in data.get("topArtists", []):
        top.add_row(a.get("name", "?"), str(a.get("plays", 0)), str(a.get("minutes", 0)))
    _console().print(top)
    top = _table("top songs")
    top.add_column("song")
    top.add_column("artist")
    top.add_column("plays", justify="right")
    for s in data.get("topSongs", []):
        top.add_row(s.get("title", "?"), s.get("artist", "?"), str(s.get("plays", 0)))
    _console().print(top)


def status(ctx: typer.Context) -> None:
    """The server's own view: library size, scanning, navidrome link."""
    client = get_client()
    data = _client_call(client.status)
    if wants_json(ctx):
        echo_json(data)
        return
    sonic = data.get("sonic") or {}
    navidrome = data.get("navidrome") or {}
    _console().print(f"[bold]{data.get('server', '?')}[/bold]")
    _console().print(f"  tracks: {sonic.get('tracks', 0)}   analysed: {sonic.get('analysed', 0)}   "
                     f"failed: {sonic.get('failed', 0)}   "
                     + ("analysing…" if sonic.get("analysing") else "idle"))
    if navidrome.get("url"):
        _console().print(f"  navidrome: {navidrome['url']} (signed in: {'yes' if navidrome.get('signedIn') else 'no'})")


def register(app: typer.Typer) -> None:
    app.command(name="search", help="Search songs, albums, artists.")(search)
    app.command(name="lyrics", help="Lyrics of the current song.")(lyrics)
    app.command(name="like", help="Like a song (default: the one playing).")(like)
    app.command(name="unlike", help="Un-like a song (default: the one playing).")(unlike)
    app.command(name="rate", help="Rate 0-5 (default: the one playing).")(rate)
    app.command(name="playlists", help="The playlists.")(playlists)
    app.command(name="playlist", help="Show one playlist's songs.")(playlist)
    app.command(name="history", help="What was played lately.")(history)
    app.command(name="stats", help="Listening statistics.")(stats)
    app.command(name="status", help="The server's view.")(status)