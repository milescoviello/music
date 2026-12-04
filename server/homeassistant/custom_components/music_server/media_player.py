"""Each device that plays (iPhone, computers) as a media player."""

from __future__ import annotations

from datetime import datetime, timedelta

from homeassistant.components.media_player import (
    MediaPlayerEntity,
    MediaPlayerEntityFeature,
    MediaPlayerState,
    MediaType,
    RepeatMode,
)
from homeassistant.config_entries import ConfigEntry
from homeassistant.core import HomeAssistant, callback
from homeassistant.helpers.dispatcher import async_dispatcher_connect
from homeassistant.helpers.entity_platform import AddEntitiesCallback
from homeassistant.util import dt as dt_util

from .api import ApiError
from .const import DOMAIN, SIGNAL_UPDATE

FEATURES = (
    MediaPlayerEntityFeature.PLAY | MediaPlayerEntityFeature.PAUSE | MediaPlayerEntityFeature.STOP
    | MediaPlayerEntityFeature.NEXT_TRACK | MediaPlayerEntityFeature.PREVIOUS_TRACK
    | MediaPlayerEntityFeature.VOLUME_SET | MediaPlayerEntityFeature.SEEK | MediaPlayerEntityFeature.PLAY_MEDIA
    | MediaPlayerEntityFeature.SHUFFLE_SET | MediaPlayerEntityFeature.REPEAT_SET
)


async def async_setup_entry(hass: HomeAssistant, entry: ConfigEntry, add: AddEntitiesCallback) -> None:
    hub = hass.data[DOMAIN][entry.entry_id]
    add([MusicDevice(hub, device_id) for device_id in hub.devices])
    hub.on_new_device = lambda devices: add([MusicDevice(hub, d["id"]) for d in devices])


class MusicDevice(MediaPlayerEntity):
    _attr_has_entity_name = True
    _attr_name = None
    _attr_supported_features = FEATURES
    _attr_media_content_type = MediaType.MUSIC

    def __init__(self, hub, device_id: str) -> None:
        self.hub = hub
        self.device_id = device_id
        self._attr_unique_id = f"music_server_{device_id}"
        self._shuffle = False
        self._repeat = RepeatMode.OFF

    @property
    def device(self) -> dict:
        return self.hub.devices.get(self.device_id, {})

    @property
    def device_info(self):
        return {"identifiers": {(DOMAIN, self.device_id)}, "name": self.device.get("name", "Music"),
                "manufacturer": "Music", "model": {"ios": "iPhone", "linux": "Computer"}.get(self.device.get("kind"), "Device"),
                "sw_version": self.device.get("version")}

    async def async_added_to_hass(self) -> None:
        self.async_on_remove(async_dispatcher_connect(self.hass, SIGNAL_UPDATE.format(self.hub.entry.entry_id), self._update))

    @callback
    def _update(self) -> None:
        self.async_write_ha_state()

    @property
    def available(self) -> bool:
        return bool(self.device)

    @property
    def state(self) -> MediaPlayerState:
        device = self.device
        if not device.get("online"):
            return MediaPlayerState.OFF
        if device.get("playing"):
            return MediaPlayerState.PLAYING
        return MediaPlayerState.PAUSED if device.get("song") else MediaPlayerState.IDLE

    @property
    def extra_state_attributes(self) -> dict:
        return {"active": self.hub.active == self.device_id, "device_id": self.device_id,
                "last_seen": self.device.get("lastSeen")}

    def _song(self) -> dict:
        return self.device.get("song") or {}

    @property
    def media_content_id(self) -> str | None:
        return self._song().get("id")

    @property
    def media_title(self) -> str | None:
        return self._song().get("title")

    @property
    def media_artist(self) -> str | None:
        return self._song().get("artist")

    @property
    def media_album_name(self) -> str | None:
        return self._song().get("album")

    @property
    def media_duration(self) -> int | None:
        return self._song().get("duration")

    @property
    def media_position(self) -> float | None:
        return self.device.get("elapsed")

    @property
    def media_position_updated_at(self) -> datetime | None:
        return dt_util.utcnow() if self.device.get("elapsed") is not None else None

    @property
    def volume_level(self) -> float | None:
        return self.device.get("volume")

    @property
    def shuffle(self) -> bool:
        return self._shuffle

    @property
    def repeat(self) -> RepeatMode:
        return self._repeat

    @property
    def media_image_hash(self) -> str | None:
        return self._song().get("coverArt")

    async def async_get_media_image(self) -> tuple[bytes | None, str | None]:
        cover = self._song().get("coverArt")
        if not cover:
            return None, None
        found = await self.hub.api.cover(cover)
        return found if found else (None, None)

    async def _send(self, command: dict) -> None:
        try:
            await self.hub.api.command(self.device_id, command)
        except ApiError as error:
            raise RuntimeError(str(error)) from error
        await self.hub.refresh()

    async def async_media_play(self) -> None:
        await self._send({"action": "play"})

    async def async_media_pause(self) -> None:
        await self._send({"action": "pause"})

    async def async_media_stop(self) -> None:
        await self._send({"action": "pause"})

    async def async_media_next_track(self) -> None:
        await self._send({"action": "next"})

    async def async_media_previous_track(self) -> None:
        await self._send({"action": "previous"})

    async def async_set_volume_level(self, volume: float) -> None:
        await self._send({"action": "volume", "value": volume})

    async def async_media_seek(self, position: float) -> None:
        await self._send({"action": "seek", "seconds": position})

    async def async_set_shuffle(self, shuffle: bool) -> None:
        await self._send({"action": "shuffle", "shuffled": shuffle})
        self._shuffle = shuffle

    async def async_set_repeat(self, repeat: RepeatMode) -> None:
        await self._send({"action": "repeat", "repeatMode": {"off": "off", "all": "all", "one": "one"}[repeat]})
        self._repeat = repeat

    async def async_play_media(self, media_type: str, media_id: str, **kwargs) -> None:
        """`album:<id>`, `artist:<id>`, `playlist:<id>`, `song:<id>`, `radio[:<song id>]`, `liked`,
        or any words to search for (a song, album or artist name)."""
        kind, _, item = media_id.partition(":")
        body = {"device": self.device_id}
        if kind in ("album", "artist", "playlist", "song", "radio", "liked") and (item or kind in ("radio", "liked")):
            body.update(kind=kind, id=item or None)
        else:
            body.update(kind="search", query=media_id)
        try:
            await self.hub.api.play(body)
        except ApiError as error:
            raise RuntimeError(str(error)) from error
        await self.hub.refresh()
