"""The music API (sonic's /v2), as Home Assistant needs it: devices, commands, play, stats, and
the event stream."""

from __future__ import annotations

import asyncio
import json
import logging
from collections.abc import AsyncIterator

import aiohttp

_LOGGER = logging.getLogger(__name__)


class ApiError(Exception):
    """The server refused, or could not be reached."""


class MusicApi:
    def __init__(self, session: aiohttp.ClientSession, url: str, key: str) -> None:
        self._session = session
        self.url = url.rstrip("/")
        self._key = key

    @property
    def headers(self) -> dict[str, str]:
        return {"Authorization": f"Bearer {self._key}"}

    async def _call(self, method: str, path: str, **kwargs):
        try:
            async with self._session.request(method, f"{self.url}{path}", headers=self.headers,
                                             timeout=aiohttp.ClientTimeout(total=20), **kwargs) as response:
                if response.status == 204:
                    return None
                body = await response.json(content_type=None)
                if response.status >= 400:
                    raise ApiError(body.get("error") if isinstance(body, dict) else f"status {response.status}")
                return body
        except (aiohttp.ClientError, asyncio.TimeoutError) as error:
            raise ApiError(f"can't reach the music server: {error}") from error

    async def me(self) -> dict:
        return await self._call("GET", "/v2/me")

    async def devices(self) -> dict:
        return await self._call("GET", "/v2/devices")

    async def command(self, device: str, command: dict) -> None:
        await self._call("POST", f"/v2/devices/{device}/command", json=command)

    async def play(self, body: dict) -> dict:
        return await self._call("POST", "/v2/play", json=body)

    async def stats(self, period: str) -> dict:
        return await self._call("GET", "/v2/stats", params={"period": period, "top": "5"})

    async def cover(self, cover_id: str, size: int = 600) -> tuple[bytes, str] | None:
        try:
            async with self._session.get(f"{self.url}/v2/cover/{cover_id}", params={"size": str(size)},
                                         headers=self.headers, timeout=aiohttp.ClientTimeout(total=20)) as response:
                if response.status != 200:
                    return None
                return await response.read(), response.headers.get("Content-Type", "image/jpeg")
        except (aiohttp.ClientError, asyncio.TimeoutError):
            return None

    async def events(self, since: int = 0) -> AsyncIterator[dict]:
        """Every event as it happens, resumed from `since`; ends when the stream does."""
        async with self._session.get(f"{self.url}/v2/events/stream", params={"since": str(since)},
                                     headers=self.headers,
                                     timeout=aiohttp.ClientTimeout(total=None, sock_read=60)) as response:
            if response.status != 200:
                raise ApiError(f"event stream: status {response.status}")
            async for raw in response.content:
                line = raw.decode(errors="replace").rstrip("\r\n")
                if line.startswith("data:"):
                    try:
                        yield json.loads(line[5:].strip())
                    except ValueError:
                        continue
