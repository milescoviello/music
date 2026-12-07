"""The CLI's commands.  OWNER: the CLI agent (qwen/cli-commands)."""

from __future__ import annotations

from ..api import SonicClient


def client_from_config() -> SonicClient:
    """A SonicClient from config.load(); exits with a clear message when the server or key is not set."""
    raise NotImplementedError
