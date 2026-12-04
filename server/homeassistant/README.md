# Music Server for Home Assistant

The music system in Home Assistant, through the music API (sonic's `/v2`, see `server/sonic`).

- **A media player per device**: the iPhone and each computer running Music, linked to the
  server. Play, pause, next, previous, seek, volume, shuffle, repeat, and `play_media`:
  `album:<id>`, `artist:<id>`, `playlist:<id>`, `song:<id>`, `radio`, `radio:<song id>`,
  `liked`, or any words (a song, album or artist name). Cover art comes through Home Assistant,
  so the key never reaches a browser.
- **Events**: every music event is a `music_server_event` on Home Assistant's bus, with `type`
  (`playback.started`, `playback.paused`, `library.starred`, `library.album_added`,
  `request.done`, `recap.daily`, `milestone.reached`, ... the full list is `GET /v2/events/types`)
  and the event's data. For example, lights following what plays:

  ```yaml
  trigger:
    - platform: event
      event_type: music_server_event
      event_data: { type: playback.started }
  action:
    - service: light.turn_on
      target: { entity_id: light.desk }
      data: { brightness_pct: 40 }
  ```
- **Sensors**: hours listened today, this week, this month and this year, with the top artists
  and songs as attributes, from the whole listening history.

## Setting it up

1. Copy `custom_components/music_server` into Home Assistant's `config/custom_components/`
   and restart Home Assistant.
2. Make a key for it: in the Music app, Settings, then Server API (or the server's `/admin`
   page), with **Read** and **Play** (and **Library** to like songs from automations).
3. Settings, Devices & Services, Add Integration, Music Server: the address
   (`http://192.168.1.148:8650`) and the key.

The server answers on the home network and Tailscale only.
