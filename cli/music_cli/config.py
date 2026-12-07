"""Where the client finds its server and key.  OWNER: the core agent (qwen/cli-core).

~/.config/music-cli/config.toml (created with mode 0600):  server = "http://host:8650", key = "smk_...",
device_name = "<hostname> terminal".  Environment overrides: MUSIC_SERVER, MUSIC_KEY.  `music config` (the CLI agent)
calls `save`.
"""

from __future__ import annotations

import json
import os
import tomllib
from dataclasses import dataclass
from pathlib import Path

CONFIG_PATH = Path.home() / ".config" / "music-cli" / "config.toml"


@dataclass
class Config:
    server: str = ""
    key: str = ""
    device_name: str = ""


def _quoted(value: str) -> str:
    """A TOML string; JSON's escapes are a subset of TOML's, so this is safe to write by hand."""
    return json.dumps(value)


def load(path: Path = CONFIG_PATH) -> Config:
    """The file, then the environment over it.  Missing file: an empty Config (the CLI tells the person to run `music config`)."""
    cfg = Config()
    try:
        with open(path, "rb") as handle:
            data = tomllib.load(handle)
    except (OSError, ValueError):
        data = {}
    if isinstance(data, dict):
        cfg = Config(server=str(data.get("server") or ""), key=str(data.get("key") or ""),
                     device_name=str(data.get("device_name") or ""))
    cfg.server = os.environ.get("MUSIC_SERVER") or cfg.server
    cfg.key = os.environ.get("MUSIC_KEY") or cfg.key
    return cfg


def save(cfg: Config, path: Path = CONFIG_PATH) -> None:
    """Write the file with mode 0600 (it holds the key)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    text = (f"server = {_quoted(cfg.server)}\n"
            f"key = {_quoted(cfg.key)}\n"
            f"device_name = {_quoted(cfg.device_name)}\n")
    # Write-then-chmod: the file exists at 0600 from the first byte (umask can only take bits off,
    # never add, so the chmod is what guarantees it).
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        os.write(fd, text.encode())
    finally:
        os.close(fd)
    path.chmod(0o600)