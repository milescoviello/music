"""The `music` command: a Typer app.  OWNER: the CLI agent (qwen/cli-commands).

The TUI agent provides `music_cli.tui.app.run(client)` and the player agent `music_cli.player.cli.register(app)`;
this file wires them in (below) and must keep doing so.
"""

from __future__ import annotations

import typer

app = typer.Typer(help="The Music app in a terminal.", no_args_is_help=True)


@app.callback()
def _root(ctx: typer.Context,
          json_out: bool = typer.Option(False, "--json", help="Print JSON for scripts instead of the friendly view.")) -> None:
    """The Music app in a terminal: `music now`, `music play ...`, `music tui`."""
    ctx.obj = {"json": json_out}


@app.command()
def tui() -> None:
    """Open the full-screen terminal app."""
    from .tui.app import run
    from .commands import client_from_config
    run(client_from_config())


def _register_player() -> None:
    from .player.cli import register
    register(app)


_register_player()

from . import commands  # noqa: E402  (after the player hook so both sets of commands coexist)

commands.register(app)


def main() -> None:
    app()
