"""`music tui`.  OWNER: the TUI agent (qwen/cli-tui)."""

from __future__ import annotations

from ..api import SonicClient


def run(client: SonicClient) -> None:
    """Start the Textual app on `client` and return when the person quits."""
    raise NotImplementedError
