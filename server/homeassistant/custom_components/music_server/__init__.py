"""Music Server: The owner's music system in Home Assistant. Each device that plays (the iPhone,
the computers) is a media player; what plays, likes, new albums, Soulseek requests, recaps and
milestones are `music_server_event` events for automations; and listening time is a sensor.

It talks to the music API (sonic's /v2) on the home network or Tailscale, with a key made for
Home Assistant (scopes read + play; library to like from automations)."""

from __future__ import annotations

import asyncio
import logging

from homeassistant.config_entries import ConfigEntry
from homeassistant.const import Platform
from homeassistant.core import HomeAssistant
from homeassistant.helpers.aiohttp_client import async_get_clientsession
from homeassistant.helpers.dispatcher import async_dispatcher_send

from .api import ApiError, MusicApi
from .const import CONF_KEY, CONF_URL, DOMAIN, EVENT, SIGNAL_UPDATE

_LOGGER = logging.getLogger(__name__)
PLATFORMS = [Platform.MEDIA_PLAYER, Platform.SENSOR]


class MusicHub:
    """The devices as last read, kept current by the event stream (and a poll as a backstop)."""

    def __init__(self, hass: HomeAssistant, entry: ConfigEntry, api: MusicApi) -> None:
        self.hass, self.entry, self.api = hass, entry, api
        self.devices: dict[str, dict] = {}
        self.active: str | None = None
        self._tasks: list[asyncio.Task] = []
        self.on_new_device = None

    async def refresh(self) -> None:
        try:
            answer = await self.api.devices()
        except ApiError as error:
            _LOGGER.debug("devices: %s", error)
            return
        new = [d for d in answer.get("items", []) if d["id"] not in self.devices]
        self.devices = {d["id"]: d for d in answer.get("items", [])}
        self.active = answer.get("active")
        if new and self.on_new_device:
            self.on_new_device(new)
        async_dispatcher_send(self.hass, SIGNAL_UPDATE.format(self.entry.entry_id))

    def start(self) -> None:
        self._tasks.append(self.entry.async_create_background_task(self.hass, self._listen(), "music_server events"))
        self._tasks.append(self.entry.async_create_background_task(self.hass, self._poll(), "music_server poll"))

    async def stop(self) -> None:
        for task in self._tasks:
            task.cancel()

    async def _poll(self) -> None:
        while True:
            await asyncio.sleep(30)
            await self.refresh()

    async def _listen(self) -> None:
        since = 0
        wait = 2
        while True:
            try:
                async for event in self.api.events(since):
                    since = max(since, int(event.get("id") or 0))
                    wait = 2
                    self.hass.bus.async_fire(EVENT, {"type": event.get("type"), "at": event.get("at"),
                                                     **(event.get("data") or {})})
                    if str(event.get("type", "")).startswith(("playback.", "device.", "queue.")):
                        await self.refresh()
            except asyncio.CancelledError:
                raise
            except Exception as error:  # noqa: BLE001 — reconnect whatever it was
                _LOGGER.debug("event stream ended: %s", error)
            await asyncio.sleep(wait)
            wait = min(wait * 2, 60)


async def async_setup_entry(hass: HomeAssistant, entry: ConfigEntry) -> bool:
    api = MusicApi(async_get_clientsession(hass), entry.data[CONF_URL], entry.data[CONF_KEY])
    hub = MusicHub(hass, entry, api)
    await hub.refresh()
    hass.data.setdefault(DOMAIN, {})[entry.entry_id] = hub
    await hass.config_entries.async_forward_entry_setups(entry, PLATFORMS)
    hub.start()
    return True


async def async_unload_entry(hass: HomeAssistant, entry: ConfigEntry) -> bool:
    hub: MusicHub = hass.data[DOMAIN].pop(entry.entry_id)
    await hub.stop()
    return await hass.config_entries.async_unload_platforms(entry, PLATFORMS)
