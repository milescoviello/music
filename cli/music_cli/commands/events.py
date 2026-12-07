"""`music events`: the live stream, one line each.  OWNER: the CLI agent (qwen/cli-commands)."""

from __future__ import annotations

import json as _json
import time

import typer

from ..api import SonicError
from . import fail, friendly, get_client


def _line(ev) -> str:
    when = time.strftime("%H:%M:%S", time.localtime(ev.at))
    data = _json.dumps(ev.data) if ev.data else ""
    return f"{when} {ev.type} {data}".rstrip()


def events(ctx: typer.Context, types: list[str] = typer.Option(None, "--type",
                                                               help="Only these types (repeatable).")) -> None:
    """Watch the live event stream until Ctrl-C."""
    client = get_client()
    try:
        for ev in client.events(types or None):
            typer.echo(_line(ev))
    except KeyboardInterrupt:
        pass
    except SonicError as err:
        fail(friendly(err))


def register(app: typer.Typer) -> None:
    app.command(name="events", help="The live event stream, one line each.")(events)