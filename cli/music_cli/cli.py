"""The `music` command: a Typer app.  OWNER: the CLI agent (qwen/cli-commands).

The TUI agent provides `music_cli.tui.app.run(client)` and the player agent `music_cli.player.cli.register(app)`;
this file wires them in (below) and must keep doing so.
"""

from __future__ import annotations

import typer

app = typer.Typer(help="The Music app in a terminal.", no_args_is_help=True)


@app.callback()
def _root() -> None:
    """The Music app in a terminal: `music now`, `music play ...`, `music tui`."""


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


def main() -> None:
    app()
