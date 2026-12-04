"""Setting up Music Server: the music API's address and a key."""

from __future__ import annotations

import voluptuous as vol

from homeassistant.config_entries import ConfigFlow, ConfigFlowResult
from homeassistant.helpers.aiohttp_client import async_get_clientsession

from .api import ApiError, MusicApi
from .const import CONF_KEY, CONF_URL, DOMAIN

SCHEMA = vol.Schema({
    vol.Required(CONF_URL, default="http://192.168.1.148:8650"): str,
    vol.Required(CONF_KEY): str,
})


class MusicServerFlow(ConfigFlow, domain=DOMAIN):
    VERSION = 1

    async def async_step_user(self, user_input: dict | None = None) -> ConfigFlowResult:
        errors: dict[str, str] = {}
        if user_input is not None:
            api = MusicApi(async_get_clientsession(self.hass), user_input[CONF_URL], user_input[CONF_KEY])
            try:
                me = await api.me()
            except ApiError:
                errors["base"] = "cannot_connect"
            else:
                if "play" not in me.get("scopes", []) and "admin" not in me.get("scopes", []):
                    errors["base"] = "needs_play"
                else:
                    await self.async_set_unique_id(user_input[CONF_URL].rstrip("/"))
                    self._abort_if_unique_id_configured()
                    return self.async_create_entry(title="Music Server", data=user_input)
        return self.async_show_form(step_id="user", data_schema=SCHEMA, errors=errors)
