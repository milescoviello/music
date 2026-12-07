"""The player's commands (`music here ...`, `music daemon`).  OWNER: the player agent (qwen/cli-player)."""

from __future__ import annotations

import typer


def register(app: typer.Typer) -> None:
    """Add the player's commands to the root app (called by music_cli/cli.py)."""
    return None
