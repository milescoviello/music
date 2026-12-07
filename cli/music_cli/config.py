"""Where the client finds its server and key.  OWNER: the core agent (qwen/cli-core).

~/.config/music-cli/config.toml (created with mode 0600):  server = "http://host:8650", key = "smk_...",
device_name = "<hostname> terminal".  Environment overrides: MUSIC_SERVER, MUSIC_KEY.  `music config` (the CLI agent)
calls `save`.
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

CONFIG_PATH = Path.home() / ".config" / "music-cli" / "config.toml"


@dataclass
class Config:
    server: str = ""
    key: str = ""
    device_name: str = ""


def load(path: Path = CONFIG_PATH) -> Config:
    """The file, then the environment over it.  Missing file: an empty Config (the CLI tells the person to run `music config`)."""
    raise NotImplementedError


def save(cfg: Config, path: Path = CONFIG_PATH) -> None:
    """Write the file with mode 0600 (it holds the key)."""
    raise NotImplementedError
