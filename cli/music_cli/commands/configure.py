"""`music config`: show or set the server, key and device name.  OWNER: the CLI agent (qwen/cli-commands)."""

from __future__ import annotations

import typer

from .. import config as _config
from . import echo_json, wants_json


def _mask(key: str) -> str:
    if not key:
        return "(not set)"
    return key[:7] + "…" if len(key) > 7 else "…"


def config(ctx: typer.Context, server: str = typer.Option(None, "--server", help="Base URL, e.g. http://host:8650."),
           key: str = typer.Option(None, "--key", help="The API key (smk_...)."),
           device_name: str = typer.Option(None, "--device-name", help="The name this terminal plays under.")) -> None:
    """Show the config, or set it (the key is masked when shown)."""
    cfg = _config.load()
    if server is not None:
        cfg.server = server.strip().rstrip("/")
    if key is not None:
        cfg.key = key.strip()
    if device_name is not None:
        cfg.device_name = device_name.strip()
    changed = server is not None or key is not None or device_name is not None
    if changed:
        _config.save(cfg)
        typer.echo(f"saved to {_config.CONFIG_PATH}")
    if wants_json(ctx):
        echo_json({"server": cfg.server, "key": _mask(cfg.key), "device_name": cfg.device_name,
                   "path": str(_config.CONFIG_PATH)})
        return
    typer.echo(f"server:      {cfg.server or '(not set)'}")
    typer.echo(f"key:         {_mask(cfg.key)}")
    typer.echo(f"device-name: {cfg.device_name or '(not set)'}")
    typer.echo(f"file:        {_config.CONFIG_PATH}")
    if not cfg.server or not cfg.key:
        typer.echo("\nrun `music config --server http://host:8650 --key smk_...` to set up")


def register(app: typer.Typer) -> None:
    app.command(name="config", help="Show or set the server, key and device name.")(config)