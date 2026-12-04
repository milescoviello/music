"""`/v1`, exactly as before: the standard-library server in `http.py` still answers it, on
the loopback only (`SONIC_LEGACY_PORT`, 8649), and the new server passes every `/v1` request
and its answer through untouched, streamed both ways (history imports, the video relay and
its byte ranges included). The apps in use speak `/v1`; nothing they get changes."""

from __future__ import annotations

import logging
import threading
from http.server import ThreadingHTTPServer

import httpx
from fastapi import Request
from fastapi.responses import StreamingResponse

from .http import make_handler

log = logging.getLogger("sonic.legacy")

HOP = {"connection", "keep-alive", "transfer-encoding", "te", "trailer", "upgrade", "proxy-authorization",
       "proxy-authenticate", "host", "content-length"}


class Legacy:
    def __init__(self, service, port: int):
        self.port = port
        self.base = f"http://127.0.0.1:{port}"
        self.server = ThreadingHTTPServer(("127.0.0.1", port), make_handler(service))
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, name="legacy-http", daemon=True).start()
        log.info("/v1 answered on 127.0.0.1:%d", port)
        self.client = httpx.AsyncClient(base_url=self.base, timeout=httpx.Timeout(None, connect=5))

    async def forward(self, request: Request, path: str | None = None) -> StreamingResponse:
        target = path or request.url.path
        headers = [(k, v) for k, v in request.headers.items() if k.lower() not in HOP]
        length = request.headers.get("content-length")
        if length:
            headers.append(("content-length", length))
        upstream = self.client.build_request(
            request.method, target, params=request.query_params.multi_items(), headers=headers,
            content=request.stream() if request.method in ("POST", "PUT", "PATCH") else None)
        response = await self.client.send(upstream, stream=True)
        out_headers = {k: v for k, v in response.headers.items() if k.lower() not in HOP - {"content-length"}}

        async def body():
            try:
                async for chunk in response.aiter_raw():
                    yield chunk
            finally:
                await response.aclose()
        return StreamingResponse(body(), status_code=response.status_code, headers=out_headers)
