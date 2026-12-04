"""The music server: one address (port 8650) for the apps, integrations, Claude and Home Assistant.

- `/v1/*`        sonic's endpoints as they always were (`legacy`), for the apps in use
- `/v2/*`        the music API, under keys (`v2`); its reference at `/docs`
- `/mcp`         the MCP server (`mcp_server`), under the same keys
- `/admin`       a page for keys, webhooks and devices
- `/healthz`     up or not

It listens on the home network and Tailscale only (his rule, 12-03): no tunnel points here."""

from __future__ import annotations

import asyncio
import contextlib
import json
import logging
import threading
import time
from datetime import datetime, timedelta
from pathlib import Path

from fastapi import FastAPI, Request
from fastapi.responses import FileResponse, JSONResponse, RedirectResponse
from starlette.exceptions import HTTPException as StarletteHTTPException

from . import history as hist
from .devices import Hub
from .events import Bus
from .history import History
from .keys import KeyError_, KeyStore
from .legacy import Legacy
from .navidrome import GrabWatch, Navidrome, Watch
from .v2 import make_router, token_of

log = logging.getLogger("sonic.app")
HERE = Path(__file__).parent


class Music:
    """Everything the server is made of, in one place for the routes."""

    def __init__(self, service, config, legacy_port: int = 8649, watch: bool = True):
        data = config.data_dir
        self.service, self.config = service, config
        self.keys = KeyStore(data / "keys.db")
        self.bus = Bus(data)
        self.navidrome = Navidrome(config.navidrome_url, data)
        self.hub = Hub(data, self.bus.emit)
        self.history = History(data / "taste.db", config.navidrome_db)
        self.legacy = Legacy(service, legacy_port) if service is not None else None
        self.watching = watch
        self.recaps = Recaps(self, data / "recaps.json")

    def start_watching(self) -> None:
        if not self.watching:
            return
        Watch(self.config.navidrome_db, self.bus.emit).start()
        if self.service is not None:
            GrabWatch(self.service.grab, self.bus.emit).start()
        self.recaps.start()


class Recaps:
    """Yesterday at 8 in the morning, the week on Mondays, and round numbers as they are
    crossed (checked every ten minutes): events, which the hooks and Hermes pass on."""

    def __init__(self, music: Music, path: Path):
        self.music, self.path = music, path

    def start(self) -> None:
        threading.Thread(target=self._forever, name="recaps", daemon=True).start()

    def _state(self) -> dict:
        try:
            return json.loads(self.path.read_text())
        except (OSError, ValueError):
            return {}

    def _save(self, state: dict) -> None:
        self.path.write_text(json.dumps(state))

    def _forever(self) -> None:
        before = None
        while True:
            try:
                plays = self.music.history.plays()
                if before is not None:
                    for found in hist.milestones(before, plays):
                        self.music.bus.emit("milestone.reached", found)
                before = plays
                self._recaps(plays)
            except Exception:  # noqa: BLE001
                log.exception("recaps failed")
            time.sleep(600)

    def _recaps(self, plays) -> None:
        now = datetime.now(hist.ZONE)
        if now.hour < 8:
            return
        state = self._state()
        today = now.date().isoformat()
        if state.get("daily") != today:
            begin, end, _ = hist.period("yesterday", now=now)
            self.music.bus.emit("recap.daily", {"date": (now.date() - timedelta(days=1)).isoformat(),
                                                **hist.stats(plays, begin, end, 5)})
            state["daily"] = today
        if now.weekday() == 0 and state.get("weekly") != today:
            midnight = now.replace(hour=0, minute=0, second=0, microsecond=0)
            begin, end = (midnight - timedelta(days=7)).timestamp(), midnight.timestamp()
            self.music.bus.emit("recap.weekly", {"from": (now.date() - timedelta(days=7)).isoformat(),
                                                 **hist.stats(plays, begin, end, 10)})
            state["weekly"] = today
        self._save(state)


def build(music: Music) -> FastAPI:
    from .mcp_server import make_mcp

    app_holder: dict = {}
    mcp = make_mcp(lambda: app_holder["app"])
    mcp_app = mcp.streamable_http_app(streamable_http_path="/mcp", stateless_http=True, json_response=True,
                                      host="0.0.0.0")

    @contextlib.asynccontextmanager
    async def lifespan(app: FastAPI):
        music.start_watching()
        async with mcp_app.router.lifespan_context(mcp_app):
            yield

    app = FastAPI(title="Music", version="2", lifespan=lifespan,
                  description="The owner's music server: the library (Navidrome), the devices, the history, "
                              "and sonic's analysis. Every /v2 call takes a key: `Authorization: Bearer smk_...`.")
    app_holder["app"] = app
    app.include_router(make_router(music))

    @app.exception_handler(StarletteHTTPException)
    async def errors(request: Request, error: StarletteHTTPException):
        # The apps read {"error": ...}; FastAPI's own is {"detail": ...}. Both, then.
        return JSONResponse({"error": error.detail, "detail": error.detail}, status_code=error.status_code,
                            headers=getattr(error, "headers", None))

    class McpGate:
        """`/mcp`, behind a key: the MCP app itself, as a raw ASGI app (a plain function here
        would be taken for a request handler)."""

        async def __call__(self, scope, receive, send):
            request = Request(scope, receive)
            try:
                key = music.keys.check(token_of(request))
            except KeyError_ as error:
                response = JSONResponse({"error": error.message}, status_code=401,
                                        headers={"WWW-Authenticate": 'Bearer realm="music"'})
                await response(scope, receive, send)
                return
            scope.setdefault("state", {})["key"] = key
            await mcp_app(scope, receive, send)

    app.add_route("/mcp", McpGate(), methods=["GET", "POST", "DELETE"], include_in_schema=False)

    @app.get("/admin", include_in_schema=False)
    def admin_page():
        return FileResponse(HERE / "admin.html", headers={"Cache-Control": "no-store"})

    @app.get("/", include_in_schema=False)
    def root():
        return RedirectResponse("/admin")

    if music.legacy is not None:
        @app.api_route("/v1/{rest:path}", methods=["GET", "POST", "PUT", "DELETE"], include_in_schema=False)
        async def v1(rest: str, request: Request):
            return await music.legacy.forward(request)

        @app.get("/healthz", include_in_schema=False)
        async def healthz(request: Request):
            return await music.legacy.forward(request)

    return app


def serve(service, config) -> None:
    import os

    import uvicorn

    music = Music(service, config, legacy_port=int(os.environ.get("SONIC_LEGACY_PORT", "8649")),
                  watch=os.environ.get("SONIC_WATCH", "1") != "0")
    app = build(music)
    log.info("music server on %s:%d", config.host, config.port)
    uvicorn.run(app, host=config.host, port=config.port, log_level="warning", proxy_headers=False,
                timeout_keep_alive=30)
