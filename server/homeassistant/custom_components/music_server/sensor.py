"""Listening time: today, this week, this month, this year (hours), from the whole history."""

from __future__ import annotations

from datetime import timedelta

from homeassistant.components.sensor import SensorEntity, SensorStateClass
from homeassistant.config_entries import ConfigEntry
from homeassistant.core import HomeAssistant
from homeassistant.helpers.entity_platform import AddEntitiesCallback

from .api import ApiError
from .const import DOMAIN

SCAN_INTERVAL = timedelta(minutes=10)
PERIODS = {"today": "Listening today", "week": "Listening this week", "month": "Listening this month",
           "year": "Listening this year"}


async def async_setup_entry(hass: HomeAssistant, entry: ConfigEntry, add: AddEntitiesCallback) -> None:
    hub = hass.data[DOMAIN][entry.entry_id]
    add([Listening(hub, period, name) for period, name in PERIODS.items()], update_before_add=True)


class Listening(SensorEntity):
    _attr_native_unit_of_measurement = "h"
    _attr_state_class = SensorStateClass.MEASUREMENT
    _attr_icon = "mdi:music-note"
    _attr_has_entity_name = True

    def __init__(self, hub, period: str, name: str) -> None:
        self.hub, self.period = hub, period
        self._attr_name = name
        self._attr_unique_id = f"music_server_listening_{period}"
        self._attr_device_info = {"identifiers": {(DOMAIN, "server")}, "name": "Music Server", "manufacturer": "Music"}

    async def async_update(self) -> None:
        try:
            stats = await self.hub.api.stats(self.period)
        except ApiError:
            self._attr_available = False
            return
        self._attr_available = True
        self._attr_native_value = stats.get("hours")
        self._attr_extra_state_attributes = {
            "plays": stats.get("plays"),
            "top_artists": [a["name"] for a in stats.get("topArtists", [])],
            "top_songs": [f"{s['title']} by {s['artist']}" for s in stats.get("topSongs", [])],
        }
