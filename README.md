# Music

A music player for a self-hosted [Navidrome](https://www.navidrome.org/) server: an
iPhone app and a Linux desktop app that share one core, and an optional service that
runs next to the server. It aims at what Plexamp does for a Plex library, for a
Navidrome one.

Play counts, ratings, favourites, playlists and the play queue all live on the
Navidrome server and go through the Subsonic API, so any other client on the same
server -- desktop Feishin, say -- stays in step. Neither app keeps that state to itself.

## What it does

- **Browse and play the library**: artists, albums, playlists, genres, decades,
  favourites and folders, with a Home of recently played, recently added and
  forgotten favourites.
- **Search that copes with typos**, missing spaces and one-letter titles, plus search
  by a line of lyrics.
- **Up Next**: Play Next, Add to Up Next and Add to Queue, swipe to remove and drag to
  reorder. **Autoplay** carries on when the queue runs out, and there are stations and
  daily mixes built from what you play.
- **Playback**: gapless albums, crossfades (beat-matched when the tracks' beats are
  known), an equalizer, playback speed, a sleep timer, synced lyrics with translation
  and romanization, and the Plexamp visualizers.
- **Offline**: download albums and playlists. A downloaded playlist follows the server
  when it changes, and a song two downloads share stays until neither needs it. A
  download keeps its lyrics, word timing and translations, so they work with no server
  too, and with the server out of reach Home starts with what is on the phone.
- **Getting music into the library**: Search has a Soulseek side for songs and albums the
  library does not have, an artist's page lists the albums and EPs it is missing, and a
  song's menu offers its full album or a lossless copy of a lossy file. Add takes the best
  lossless copy; Choose the Copy lists every one found. Requests shows each one as it
  downloads, is checked and lands, and a Soulseek page watches the client itself: whether
  it is signed in, what it shares and sends, its downloads folder by folder and the imports
  into the library. Only lossless copies are ever taken. The request service sits beside
  the server and is reached through `server/sonic`; it is not part of this repository.
- **Guest DJs** that slip picks into the queue as it plays, and **listening stats**, all
  time, from the server's own log of every play: minutes listened, when you listen, charts
  of top songs, albums and artists that step back by week, month, season, year or decade,
  a page for any one artist, album or song (plays over time, first heard, rank, its own top
  songs) and for any single day, each year's top five side by side, what is on repeat,
  rising, cooling off or new to you, the decades your music comes from, how much of the
  library you have heard, and a Wrapped-style story of the year with a card to share. History from Spotify (its
  data export), YouTube and YouTube Music (Google Takeout) or Apple Music (Apple's data
  export) can be imported into the same log through `server/sonic`, and counts everywhere.
- **Siri and Shortcuts** on the phone ("... in Navidrome", since "in Music" is heard as
  Apple Music): play a playlist, artist or album, the mixes, favourites; act on the song
  playing (love, rate, skip, pause, radio, add to a playlist); ask what's playing, your top
  artists and songs and how much you've listened; and in Shortcuts, play on any of your
  devices, control one, and get an album or song from Soulseek.
- **Your devices together** (see below): press play on any of them to carry on from the
  other, play on another from any of them, with or without the home server.
- **Music videos**, YouTube Music's way: a Song | Video switch in the player plays the
  song's official video in place of its track -- with the video's own sound, which is
  lossy, while the Song side stays the library's file -- and stays on from song to song.
  Change Video picks another when the automatic one is wrong, and the pick is kept for
  every device. Search has a YouTube side: play a video, or add the song (and its album)
  to the library the same way as above. A video shrinks into the mini player and plays on
  while the app is browsed, and floats as Picture in Picture when the app is left. No ads:
  the video plays in the app's own player, through `server/sonic`.
- **Sonic features**, with `server/sonic` running: sonically similar tracks, albums and
  artists, Sonic Adventure, sonic radio, the loudness-shaped seekbar, and instant lyric
  search. Without it, the app falls back to what Navidrome offers.

The iPhone app is native SwiftUI with no web view, so scrolling, gestures and the tab bar
are the system's, and playback is `AVQueuePlayer`, so background audio and the lock screen
work as they do in any iOS app. It is built with Xcode 27, so on the iPhone Duo it fills the
unfolded inner screen and follows the fold, with album grids that take as many columns as fit.
The Linux app is GTK 4 and libadwaita over the same core.

## Parts

| | |
|---|---|
| `App/` | The iPhone app. `App/Core` is shared with Linux. |
| `Linux/` | The Linux app: GTK screens, the audio engine and the desktop services |
| `rust/` | Both apps rewritten in Rust, in progress: one core and one player for the phone, the desktop and the terminal (see [Rust](#rust)) |
| `server/sonic/` | The companion service and music API: sonic analysis, lyric search, keys, devices, history, events, MCP ([README](server/sonic/README.md)) |
| `server/homeassistant/` | The Home Assistant integration ([README](server/homeassistant/README.md)) |
| `Tests/` | Logic tests, which run with `swift test` on Linux and macOS |
| `tools/` | The iPhone install-on-plug-in helper, and a one-off Plex to Navidrome import |
| `docs/` | How Plexamp's features work, and how they are matched here |

## Building the iPhone app

GitHub Actions builds it (`.github/workflows/ios.yml`). The logic and app tests run on
a self-hosted macOS runner; the phone build runs on GitHub's `xcode-27` image with
Xcode 27.2, which is Apple silicon only and is what lets the app fill the iPhone Duo's
inner screen. Each push to `main` publishes an ad-hoc signed `.ipa`, which is re-signed on
the phone: through a Feather source, or with [xtool](https://github.com/xtool-org/xtool):

```sh
gh release download latest -p Music.ipa -D dist --clobber
xtool install dist/Music.ipa
```

Every push to `main` replaces the `latest` prerelease, so that command never
needs a run id. The build is also uploaded as a workflow artifact, but the
artifact API has returned 503 for hours at a time, which is why the release is
the documented path.

A free Apple developer certificate expires after 7 days, so re-running
`xtool install` is the weekly refresh.

`.github/workflows/duo-look.yml` runs the app on the iPhone Duo simulator and photographs
it folded, unfolded, on its side and half open. `simctl` cannot fold the simulator, so it
uses [hinge](https://github.com/artemnovichkov/hinge), pinned to a release.

## Linux

The same app runs on the Linux desktop: every screen of the phone, built with
GTK 4 and libadwaita over the phone's own `App/Core`. Playback is FFmpeg into
PulseAudio or PipeWire, with Rubber Band for tempo, so gapless, crossfades,
beat-matched transitions and the equalizer behave as they do on the phone.
Plexamp's visualisers are its shaders in OpenGL. The desktop's media keys and
panel controls work through MPRIS. The sign-in is kept in the app's own folder,
in a file only you can read, not in KWallet or GNOME Keyring.

Its look is its own. The colours of the song playing, or of the album or artist
open, drift slowly behind the whole window, under a frosted sidebar and player
bar, in Inter, which ships with the app (SIL Open Font License,
`Linux/Resources/fonts`). Back and Forward go through every page opened, across
the sections, from the header bar, the mouse's side buttons or Alt+Left and Right.

It needs Swift 6, GTK 4 with libadwaita 1.6 or newer, and the development
files for libepoxy, FFmpeg, PulseAudio, Rubber Band and libcurl. Then:

```sh
Linux/install.sh
```

That builds in release and installs `~/.local/bin/music`, a launcher entry
and the icon; `PREFIX` installs elsewhere, and `--uninstall` takes it out
again. `music-update` (or `Linux/install.sh --update`) pulls the latest,
rebuilds, and restarts the app if it is open; it quits it gracefully first, so
the queue, settings and downloads carry over, and it backs the settings up to
`~/.config/music.plist.bak` before it starts. If a package is missing, the script names it and prints the install
command for Fedora, Debian and Ubuntu, and Arch. With Fedora's `swift-lang`
the Swift runtime stays shared, so the machine running it needs
`swift-lang-runtime`; a Swift.org toolchain links the runtime in.

Settings live in `~/.config/music.plist`, and the library cache, downloads
and queue in `~/.local/share/com.milescoviello.Music`.

For development, `swift build` and `swift run music` work as usual. Linux
only adds the `#if os(Linux)` targets in `Package.swift`; the iOS logic tests
still build and run the same way on macOS.

## Rust

Both apps are being rewritten in Rust, in `rust/`, so that the phone, the desktop and
the terminal (`mcli`) share one core and one player instead of two. Everything is to
look and act as it does now; the Swift code is the specification, and each screen is
checked side by side against the Swift app. The Rust app reads the Swift app's own
settings (`~/.config/music.plist`), downloads, lyrics, history and caches as they are,
so the two can be swapped either way. It is also meant to be lighter: no frame clocks
left running, the queue never hashed or copied on every engine turn, and nothing redrawn
that did not change.

| Crate | |
|---|---|
| `rust/crates/music-core` | Models, the Subsonic and Navidrome clients, the sonic service client, settings, caches, downloads catalog, search vocabulary, lyrics (cleanup, language, romanization, word timing) |
| `rust/crates/music-player` | The one player: decoding, resampling, the mixer with gapless, Sweet Fades and beat-matched fades, leveling, the equaliser, the visualisers' data |
| `rust/crates/music-engine` | The app's hub: the playback controller and its engine thread, the queue, history, charts, daily mixes, stations, Autoplay, Guest DJs, opinions, playlists, downloads, lyrics and translations, audio settings, queue sync, remote control |
| `rust/apps/music-linux` | The Linux app in GTK 4 and libadwaita: every page, the full player with its three layouts, the queue, lyrics and Plexamp's visualisers in GL |

On Linux, so far: Home, Library, albums, artists, playlists, Search, Downloads, Stats and
listening, ranking, the daily mixes and stations, Sonic Adventure, and the whole player
(queue, Autoplay, Guest DJ, lyrics, visualiser, sleep timer). Still to come there:
Settings, remote control and Play On, the desktop's media controls, Recap, Requests and
music video. The iPhone app follows, with its SwiftUI screens over the Rust core.

```sh
cd rust
cargo build --release -p music-linux
target/release/music
```

It needs Rust, and GTK 4 with libadwaita 1.8 or newer. `cargo test` runs the logic tests.
Started with `MUSIC_TEST_COPY=1`, a copy of the app never writes to the server: no plays,
favourites, playlist edits or queue uploads.

## Your devices, together

The iPhone and the computers signed in to the same account work as one system
(the design is [docs/CONNECT.md](docs/CONNECT.md)):

- **Nothing to pair.** Every app signed in to the same Navidrome account is one
  of its owner's devices and can reach the others, using a token each one works
  out from the account's sign-in (`App/Core/AccountTrust.swift`). A computer
  signed in as someone else still pairs with a six-digit code, as before.
- **Press play anywhere** and it carries on from the device that was playing, at
  the same second. If another device is still playing, it asks first: **Move It
  Here**, or **Play Here Separately**. Paused everywhere, it carries on from the
  newest of the devices, the home server's shared queue and Navidrome's saved one.
- **Play On**, in the player, plays on any of your devices and shows it here:
  albums and playlists started here play there, and the player, queue, lyrics
  and mini player show what it plays.
- **Found every way at once**: on the local network (mDNS), over Tailscale, and
  through the home server, which relays to a device on any network that can
  reach home. The fastest working path is used.
- **No server needed.** All of the above works device to device with the home
  server down or out of reach. With the music server itself out of reach, a song
  one device lacks streams from another that has it downloaded.

Each device listens on TCP 47823 (any free port if taken) for its own devices,
answering only loopback, private, link-local and Tailscale addresses. The
protocol is written down at the top of `App/Core/RemoteControl.swift`, and the
home server presents every linked device at `/v2/devices/<id>/` with the same
paths.

## The music API

`server/sonic` is the server's front door: one address (port 8650) for the apps,
integrations, Claude and Home Assistant, on the home network and Tailscale only.
Everything takes a key with only the powers it needs (read, play, library, get,
admin), made in **Settings → Server API** in either app or on the server's
`/admin` page. It covers the library (every Subsonic call passed through, and
plain endpoints for search, playlists, likes, streams and covers), playback on
any device, the whole listening history and its stats, Soulseek requests, and
events (playback, likes, playlists, new albums, requests, recaps, milestones) as
a live stream and as signed webhooks. The reference is the server's `/docs`
page; [server/sonic/README.md](server/sonic/README.md) has the details.

**Claude and other agents** use it as an MCP server at `/mcp`, with a key:

```sh
claude mcp add --scope user --transport http music http://192.168.1.148:8650/mcp \
    --header "Authorization: Bearer smk_..."
```

Anything that deletes refuses until it is called again with `confirm=true`, and
says to ask first.

**Home Assistant** gets a media player per device, the events on its bus and
listening-time sensors from `server/homeassistant`
([README](server/homeassistant/README.md)).

## Layout

```
App/Core        Subsonic client, models, playback, queue, downloads, search, stores
App/Features    One directory per screen
Linux/Sources   The Linux app: GTK bindings, audio engine, desktop services, screens,
                and the remote-player server (Linux/Sources/MusicLogic/Remote)
Linux/Modules   C module maps for GTK, epoxy, FFmpeg, PulseAudio, Rubber Band
rust            The Rust rewrite: crates/ (core, player, engine) and apps/music-linux
server/sonic    The companion service and music API (Python: Essentia, FastAPI, MCP), Docker Compose
server/homeassistant  The Home Assistant integration (custom_components/music_server)
Tests           Logic tests for the Foundation-only parts of App/Core
tools           phone-refresh (installs on plug-in), plex-to-navidrome (import)
```

`Linux/Sources/MusicLogic/Core` is a link to `App/Core`: the Linux build
compiles the phone's core as it is, apart from the few Apple-only files that
`Linux/Sources/MusicLogic/Platform` replaces with same-named Linux versions.

`Music.xcodeproj` uses a file-system synchronized group, so new Swift files
under `App/` are picked up without editing the project file.
