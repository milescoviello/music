# Music Connect: how the devices work together

The design for the phone and the computers playing as one system, with or without the
home server. It replaces pairing codes, the per-device handoff, and the phone-to-desktop
remote with one model. Asked for on 12-03: "way better than it does now and way more
seamless", "it should also not have to rely on the server".

## What was wrong

- **Pairing.** Six-digit codes, one pair of devices at a time; a device that forgot its
  token had to be paired again by hand.
- **Handoff.** Each press of play asked every paired device what it was playing, then
  fetched its whole queue; a sleeping laptop slowed every press, and the server's saved
  queue (Subsonic `savePlayQueue`, every 20 s) was the only fallback.
- **Remote and follow-along.** Direct connections only: no way across networks unless both
  ends were on Tailscale, and each feature had its own stream.
- **Finding devices.** mDNS on the local network, or an address typed in. Campus Wi-Fi
  blocks mDNS between clients.

## The model: one session

There is one **session** for the account: the queue (songs, play order, position,
shuffle, repeat, where it came from, the station), the time into the current song at a
moment, playing or paused, and which device it plays on. Every device holds a copy and
shows it live, as Spotify Connect does.

- **The playing device is the authority.** It applies every change (its own presses and
  the commands other devices send it) and publishes the result. Copies carry a version
  (a counter and the device id); the higher one wins.
- **Paused everywhere:** the last device to play keeps the authority, and every other copy
  is already up to date, so play on any device carries on at once: no lookup, no fetch.
- **Press play on a device while another one is playing:** it asks: *Move it here* (the
  other stops once this one is sounding, as now) or *Play here separately*. Separately,
  this device leaves the session with a queue of its own until music is moved back to it.
- **Any device can send the music to any other** from a device picker, and control the one
  playing: the remote and the player are the same thing now.
- **Edits from anywhere:** add, play next, reorder, remove, shuffle, repeat, seek. Sent to
  the authority, which applies them in the order it gets them.

## Trust: the account is the pairing

Every app signed in to the same music server account is one of your devices. Two devices
prove it to each other with a challenge: each answers a random challenge with an HMAC
keyed by a secret derived from the account's password, which both apps already hold
(Subsonic sign-in needs it). No codes, nothing to forget. A password change is a new
secret, picked up on the next sign-in. sonic proves itself the same way, holding the
sign-in an app gave it when it linked.

## Finding each other: every path at once

- **sonic**, when it answers: the registry of every device, its addresses (local network
  and Tailscale), and whether it is linked now.
- **mDNS** on the local network, as now.
- **Gossip:** each device tells the others every address it knows for every device, so one
  that has been seen anywhere is reachable from everywhere it can be.
- **Tailscale** addresses (100.64.0.0/10), which reach across networks without sonic.

Every way to a device is tried at once and measured; the fastest working one is used:
the local network, then Tailscale, then sonic relaying (which reaches a phone on cellular
that can reach home). A link that drops falls back to the next path within a second or
two, and moves back when the faster one returns.

## No server needed

Everything above works device to device. sonic adds reach (a relay between networks that
cannot reach each other), a durable copy of the session, integrations (the API, MCP, Home
Assistant), and history. With it down, devices on the same network or on Tailscale go on
as before; the session lives on the devices.

**Downloads to the rescue.** Each device serves the songs it has downloaded to the others
(`GET /v1/media/<song id>`, byte ranges, same trust). When Navidrome cannot be reached, a
device asks the others who has the song and streams it from them; moving the music to a
device without the file works the same way.

## The wire

The devices keep the protocol they speak now (`RemoteControl.swift`): an event stream of
`hello`, `queue` and `state`, and `POST /v1/command` with a `RemoteCommand`. Added:

- `session` events and `GET /v1/session`: the shared session with its version.
- `GET /v1/challenge`, and `Authorization: Account <device id>:<hmac>` on every request
  instead of a paired token (paired tokens still work during the change-over).
- `GET /v1/peers`: the devices and addresses this one knows (gossip).
- `GET /v1/media/<song id>`: a downloaded song.
- `GET /v1/sound`: an event stream of what a visualizer draws, thirty times a second while this device plays: a
  `sound` event with 64 bands and the left and right level, a byte each, as hex. Open only while something draws it.

sonic presents every linked device at `/v2/devices/<id>/` with the same paths, relayed
over the device's own link to sonic (`/v2/link`), so a device reached through sonic looks
exactly like one reached directly: one code path for both.

## Unchanged

- The car (Audi MMI): it reaches the phone directly over the phone's Wi-Fi, with its own
  pairing and routes.
- Desktop Feishin: the session is still saved to Navidrome's play queue, so it keeps up.

## The remote's protocol

The desktop is the player: a phone drives it across the room. It runs a small HTTP server on the LAN and advertises it;
the phone finds it, pairs once, and from then on sends it commands and follows what
it plays. Nothing goes through Navidrome: both apps are signed in to the same server,
so a song sent from the phone is one the desktop can already stream by its id.

**Discovery.** DNS-SD over mDNS, type `_music-remote._tcp`, the computer's name as the
instance name, and TXT `id=<uuid>` (one per installation, so a renamed or readdressed
desktop is still the one that was paired) and `v=1`. Port 47823 when it is free, any
port otherwise. A desktop can also be added by address, for networks mDNS does not
cross. `GET /v1/info` answers anyone on the LAN with that same `RemoteInfo`.

**LAN only.** The server answers peers on loopback, private (RFC 1918), link-local and
Tailscale addresses, and closes anything else unanswered.

**Pairing.** Everything but `/v1/info` and pairing itself needs
`Authorization: Bearer <token>`, and a token comes only from pairing:

1. `POST /v1/pair/request` `{"device": "iPhone"}` → 202. The desktop shows a six-digit
   code, in its window and as a notification.
2. `POST /v1/pair/confirm` `{"device": "iPhone", "code": "123456"}` → 200 `RemotePairing.Grant`,
   or 403. A code lasts two minutes and five wrong tries, and a new request replaces it.

The desktop keeps one token per paired device until it is forgotten on either side:
in its settings, or by the phone with `DELETE /v1/pair`. A request with a token it
does not know is 401, which is the phone's cue to pair again.

**Commands.** `POST /v1/command` with one `RemoteCommand` → 204. Flat JSON, so a
terminal can send one: `{"action": "seek", "seconds": 42}`. Queue indices are places in
the desktop's play order, which `RemoteMirror` translates from the phone's window.

**State.** `GET /v1/events` is a server-sent event stream. `hello` comes once, then the
`queue` window and the `state`, and after that `queue` whenever the list or its window
moves and `state` whenever something a player screen shows changes. Never on a timer:
`elapsed` goes with the moment it was read and the phone extrapolates, as a lock screen
does, so a `state` is sent for a seek, a stall or a drift past a second, not every
second. A `: ping` comment every 15 seconds keeps the connection honest; after 40
silent seconds the phone reconnects. Each event is exactly one `event:` line and one
`data:` line of JSON, and is acted on at its `data:` line, because the phone's line
reader drops the blank line that ends an event.

**The car.** A car's head unit (an Audi MMI 3G+) follows the phone as a remote too, on
the car's own Wi-Fi: the phone plays, its sound goes to the car over Bluetooth as ever,
and the car's screen shows the player. Its screen has no way to the server, so the
phone serves it what it would otherwise fetch (`RemoteCarProvider`), every route below
under the same token, all additions a remote that doesn't ask for them never sees:

- `GET /v1/clock`: `RemoteClock`, the phone's monotonic clock, for the car to measure
  its own against.
- `state` carries `mediaTime`, `atUptime`, `rate` and `outputLatency`: the song
  position leaving the speakers at a moment of that clock. Bluetooth plays the audio
  a fifth of a second after the phone has it; with these the car lights lyrics and
  draws its spectrum for what is heard, not for what has been sent.
- `GET /v1/spectrum`: an event stream of `spectrum` events, `<mediaTime> <128 hex>`:
  64 bands, each tagged with where in the song its samples were.
- `GET /v1/art/<coverArt>/<size>`: the cover as `size`×`size` raw RGB, with `X-Width`
  and `X-Height`; the car has no JPEG decoder.
- `GET /v1/palette/<coverArt>`: `RemoteCarPalette`, the colours the player takes from it.
- `GET /v1/lyrics/<song>`: `RemoteCarLyrics`, the lines as the lyrics screen has them,
  timed, with word timing, translation and romanization where there are.
- `GET /v1/levels/<song>`: `RemoteCarLevels`, the loudness-shaped seekbar's bars.
- `GET /v1/browse/<path>`: `RemoteCarBrowse`, the library a page at a time, and the
  `playItem` command to play from it.
- `POST /v1/trips/<id>`: a drive the car's GPS recorded, as CSV, kept on the phone.

Parameters go in the path: the server reads no query string.

HTTP and server-sent events rather than a socket protocol of its own: URLSession
streams them on the phone, curl drives them from a terminal, and the desktop's server
stays a page of code.
