# Sonic

A self-hosted music player, from the files to the speakers: an iPhone app, a Linux desktop
app, a web player and a terminal client, with the library server they play from and a
service that analyses every song. The iPhone and Linux apps share one core and one player,
in Rust. It aims at what Plexamp does for a Plex library, with no Plex and no Navidrome.

Play counts, ratings, favourites, playlists and the play queue all live on the
[library server](#the-library-server) and go through the Subsonic API, so any other
Subsonic client on the same server -- desktop Feishin, say -- stays in step. No app keeps
that state to itself.

## What it does

- **Browse and play the library**: artists, albums, playlists, genres, decades,
  favourites and folders, with a Home of recently played, recently added and
  forgotten favourites.
- **Sort a playlist's songs** by date added, title, artist, album, year, plays or length, either
  way round, remembered for each playlist. Its own order stays as it is; *Date Added* is the order
  the songs came in, however they have been moved since.
- **Search over the whole library, on the device**: a letter or two wrong, the start of a
  word, words run together, a name in another script typed as it sounds or by what it means
  in English (from Wiktionary's dictionaries, every common language alike); ranked by how
  much each was played. Plus search by a line of lyrics.
- **Up Next**: Play Next, Add to Up Next and Add to Queue, swipe to remove and drag to
  reorder. **Autoplay** carries on when the queue runs out, and there are stations and
  daily mixes built from what you play.
- **Playback**: gapless albums, crossfades (beat-matched when the tracks' beats are
  known), an equalizer, playback speed, a sleep timer, synced lyrics with translation
  and romanization, and the Plexamp visualizers.
- **Each song's analysis**, beside the lyrics: its spectrogram with the sections, beats,
  bars and chords, tempo, key, loudness, voice and tags, all estimated from the audio by
  the server. The seek bar shows the sections. An instrumental filter keeps Autoplay,
  stations, mixes, search and the track lists to instrumental tracks or to sung ones.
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
- **Siri and Shortcuts** on the phone, without opening the app: play a song, playlist,
  artist or album (now, next or later in the queue, here or on another device), the mixes,
  favourites; act on the song playing (love, a score out of 10, skip, pause, radio, add to
  a playlist); a sleep timer; ask what's playing, your top artists and songs and how much
  you've listened; the most played songs between two dates, and a new playlist of them; get
  an album or song from Soulseek. On iOS 27.3 they are Siri AI tools, asked for in any words
  (during Apple's preview, in a build signed with a development profile); otherwise App
  Shortcuts ("... in Sonic"). The whole library is in Spotlight, where Siri finds music by
  name or by description. Playing, shuffling and queueing music, loving it, adding it to a
  playlist and starting a radio are also Siri's own music actions (iOS 27), which work in any
  build, and `App/Skills.skillsbundle` tells Siri how to make a playlist from your listening,
  what ratings and loves mean in Sonic, what to do about music that isn't in the library, and
  how to play on your devices.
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
- **In a browser**: the web player has the desktop app's look and pages, with search, the
  queue, timed lyrics and media keys. The library server serves it, and every file plays as
  it is, or as lossless FLAC where the browser cannot decode it.
- **In a terminal**: `mcli` has every screen of the desktop app and drives the same engine,
  so both can be open on one queue ([README](cli/README.md)).
- **Sonic features**, with `server/sonic` running: sonically similar tracks, albums and
  artists, Sonic Adventure, sonic radio, the loudness-shaped seekbar, and instant lyric
  search. Without it, the apps fall back to what the library server offers.

Both apps run on one core and one player written in Rust (`rust/`): the queue, the
playback controller, history, mixes, Autoplay, downloads, lyrics, remote control and the
decoder, mixer and equalizer are the same code on the phone and the desktop. The iPhone
app's screens are native SwiftUI with no web view, so scrolling, gestures and the tab bar
are the system's; the Rust player sounds through the phone's audio session, so background
audio and the lock screen work as in any iOS app. It is built with Xcode 27, so on the
iPhone Duo it fills the unfolded inner screen and follows the fold, with album grids that
take as many columns as fit. The Linux app is GTK 4 and libadwaita, in Rust.

## Parts

| | |
|---|---|
| `App/` | The iPhone app: SwiftUI screens over the Rust core (`App/Generated/MusicFFI` is its generated bridge) |
| `rust/` | The core, the player, the Linux app, the library server, the web player and the song analysis, in Rust (see [Rust](#rust)) |
| `cli/` | `mcli`, the terminal client ([README](cli/README.md)) |
| `Linux/` | The Linux installer, launcher entry, icons and typeface |
| `server/sonic/` | The companion service and music API: sonic analysis, lyric search, keys, devices, history, events, MCP ([README](server/sonic/README.md)) |
| `server/homeassistant/` | The Home Assistant integration ([README](server/homeassistant/README.md)) |
| `Tests/` | The Swift logic tests (`swift test`); the Rust ones run with `cargo test` in `rust/` |
| `tools/` | The iPhone's Rust core build (`ios-core`), the Linux release packing (`linux-release`), the install-on-plug-in helper, and a one-off Plex to Navidrome import |
| `docs/` | How Plexamp's features work, and how they are matched here |

## Building the iPhone app

GitHub Actions builds it (`.github/workflows/ios.yml`) on a self-hosted macOS runner with
Xcode 27.3, which is what lets the app fill the iPhone Duo's inner screen and gives Siri the
app's actions as tools. Each build compiles the Rust core for the phone
(`tools/ios-core/build.sh`, which also regenerates the Swift bridge, writing only what
changed) and builds the app; at the same time GitHub's hosted Xcode 27 runners build the
core for the simulator and run the logic and app tests. Every branch pushed here
is built and tested; a branch merged into `main` as it was is the same code, so its build
is not made again. Each push to `main` publishes an ad-hoc signed `.ipa` as soon as it is
built, before the tests finish (a failure marks the release), and it is re-signed on the
phone: through a Feather source, or with [xtool](https://github.com/xtool-org/xtool):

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

The same app runs on the Linux desktop: every screen of the phone, in GTK 4 and
libadwaita, over the same Rust core and player. Playback is FFmpeg into PulseAudio or
PipeWire, so gapless, crossfades, beat-matched transitions, tempo and the equalizer
behave as they do on the phone. Plexamp's visualisers are its shaders in OpenGL. The
desktop's media keys and panel controls work through MPRIS. The sign-in is kept in the
app's own folder, in a file only you can read, not in KWallet or GNOME Keyring.

Its look is its own. The colours of the song playing, or of the album or artist
open, drift slowly behind the whole window, under a frosted sidebar and player
bar, in Inter, which ships with the app (SIL Open Font License,
`Linux/Resources/fonts`); the skins' typefaces and their licences are in
`rust/crates/music-pictures/fonts`. One compact sidebar is the way around, as in Plexamp:
the library picker on top, then Search, Home, Downloads and Settings, the library
(artists, albums, compilations, soundtracks, tracks, favourites), playlists with the
pinned ones under them, browsing (genres, moods, record labels, live, singles and EPs,
stations, folders) and listening (top tracks, albums and artists, stats, ratings,
ranking). Back and Forward go through every page opened, across the sections, from
the header bar, the mouse's side buttons or Alt+Left and Right.

The ready-made build needs GTK 4.20 or newer, libadwaita, FFmpeg 8, PulseAudio and ALSA:

```sh
curl -fsSL https://raw.githubusercontent.com/milescoviello/music/main/Linux/get.sh | sh
```

Building it yourself needs Rust, libclang, and the development files for GTK 4,
libadwaita 1.8 or newer, FFmpeg, PulseAudio and ALSA. Then:

```sh
Linux/install.sh
```

That builds in release and installs `~/.local/bin/sonic`, a launcher entry
and the icon; `PREFIX` installs elsewhere, and `--uninstall` takes it out
again. `sonic-update` (or `Linux/install.sh --update`) pulls the latest,
rebuilds, and restarts the app if it is open; it quits it gracefully first, so
the queue, settings and downloads carry over, and it backs the settings up to
`~/.config/music.plist.bak` before it starts. If a package is missing, the script
names it and prints the install command for Fedora, Debian and Ubuntu, and Arch.
Settings > Updates installs a newer ready-made build with one press.
Every change to the app on `main` makes one (`.github/workflows/linux.yml`).

Settings live in `~/.config/music.plist`, and the library cache, downloads
and queue in `~/.local/share/com.milescoviello.Music`. The launcher entry's
right-click menu (and `sonic --action=play-heavy-rotation`, `--play-playlist=NAME`,
`--love` and the rest in `sonic --help`) starts music without opening anything first.
`music` and `music-update`, the app's names before it was Sonic, stay as links.

## Rust

The core, the player and the desktop app are Rust, in `rust/`, so the phone, the desktop
and the terminal (`mcli`) share one core and one player instead of two. They were written
from the Swift apps, which stayed the specification: every screen was checked side by side
against the Swift app, and the Rust code reads the Swift app's own settings, downloads,
lyrics, history and caches as they are. It is lighter than the Swift desktop app: no frame
clocks left running, the queue never hashed or copied on every engine turn, and nothing
redrawn that did not change.

| Crate | |
|---|---|
| `rust/crates/music-core` | Models, the clients for the library server's two APIs, the sonic service client, settings, caches, downloads catalog, the library search and its vocabulary, lyrics (cleanup, language, romanization, word timing) |
| `rust/crates/music-player` | The one player: decoding, resampling, the mixer with gapless, Sweet Fades and beat-matched fades, leveling, the equaliser, the visualisers' data, and the music videos' decoder on the desktop |
| `rust/crates/music-engine` | The app's hub: the playback controller and its engine thread, the queue, history, charts, daily mixes, stations, Autoplay, Guest DJs, opinions, playlists, downloads, lyrics and translations, audio settings, queue sync, music videos, remote control, the local API `mcli` drives |
| `rust/crates/music-ffi` | The iPhone's bridge (UniFFI): the engine and the player behind Swift functions |
| `rust/apps/music-linux` | The Linux app in GTK 4 and libadwaita: every page, Settings, the full player with its three layouts, the queue, lyrics, each song's analysis, Plexamp's visualisers in GL, music video, Play On and the desktop's media controls |
| `rust/crates/music-analysis` | A song's analysis in one pass: loudness, spectrogram, rhythm, key, chords, sections, fingerprint, voice and tags; `rust/apps/music-analyse` runs it on the server |
| `rust/apps/music-library` | The library server: the Subsonic API and the web API the apps use, from its own library database (see [The library server](#the-library-server)) |
| `rust/apps/music-server` | The music server: sonic analysis and everything served from it, the plays, scores and imported histories, lyrics (search, saving, LRCLIB, word timing, Japanese readings, translations), what songs, albums and artists are about, the release radar, shows, what names mean in English, music videos, the catalog and requests, and the music API (`/v2`, MCP, the admin page); run by [server/sonic](server/sonic) |
| `rust/apps/music-web` | The web player, as WebAssembly, served by the library server at `/app/` |

```sh
cd rust
cargo build --release -p music-linux
target/release/sonic
```

`cargo test` runs the logic tests. Started with `MUSIC_TEST_COPY=1`, a copy of the app never
writes to the server: no plays, favourites, playlist edits or queue uploads.

## The library server

`rust/apps/music-library` is the music server: it took Navidrome's place, and the apps need no
other. It answers the Subsonic calls the apps and other Subsonic clients make
(browsing, search, lists, lyrics, stars, ratings, plays, playlists including smart ones, the
play queue, bookmarks, streams with ranges and ffmpeg conversions, cover art) and the web API's
sign-in, songs, albums and playlist moves, in JSON and XML. Its library database keeps
Navidrome's schema and starts as a copy of Navidrome's (`music-library copy`), used only when
every row of every table that matters is the same, so ids, plays, stars, ratings, playlists
and the play queue carry over. Every change is committed to disk before the answer goes back;
a play the client sends again is counted once; a dated backup is kept every day.

The server scans its music folders every 15 minutes, and on `startScan`: new and changed files
are read (FLAC and MP3 from their headers, MP4 from its atoms, other formats with symphonia;
tags named by the same tag mapping Navidrome uses, so ids, artists, albums, dates and search text
come out as the copied rows have them), a moved file keeps its id and plays, and a file that is gone is marked missing,
never deleted. `music-library scan` runs one scan
(`scan full` reads every file again); `music-library tags FILE` lists a file's tags and the
names they are kept under.

Artist information comes from Deezer (no key needed): an artist's biography, pictures and related
artists are fetched the first time a client asks and again in the background once they are a day
old, artists without a picture get Deezer's, and `getTopSongs` gives the artist's Deezer top
tracks that are in the library. `LIBRARY_DEEZER_LANGUAGE` (default `en`) picks the biography's
language.

```sh
LIBRARY_DATA=data LIBRARY_NAVIDROME_DB=/path/to/navidrome.db music-library copy
LIBRARY_DATA=data LIBRARY_PORT=4533 LIBRARY_PATH_MAP=/music=/mnt/music music-library serve
LIBRARY_DATA=data LIBRARY_PATH_MAP=/music=/mnt/music music-library scan
```

For now a library starts from a Navidrome database, through `copy`; nothing needs Navidrome
after that. [server/sonic/README.md](server/sonic/README.md#moving-from-navidrome) has the steps.

## Your devices, together

The iPhone and the computers signed in to the same account work as one system
(the design is [docs/CONNECT.md](docs/CONNECT.md)):

- **Nothing to pair.** Every app signed in to the same library account is one
  of its owner's devices and can reach the others, using a token each one works
  out from the account's sign-in (`App/Core/AccountTrust.swift`). A computer
  signed in as someone else still pairs with a six-digit code, as before.
- **Press play anywhere** and it carries on from the device that was playing, at
  the same second. If another device is still playing, it asks first: **Move It
  Here**, or **Play Here Separately**. Paused everywhere, it carries on from the
  newest of the devices, the home server's shared queue and the library server's saved one.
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
claude mcp add --scope user --transport http music http://<server>:8650/mcp \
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
rust            The core, player, engine, analysis and iPhone bridge (crates/); the Linux app, music server, library server and web player (apps/)
cli             mcli, the terminal client
Linux           install.sh, get.sh and the launcher entry, icons and fonts (Resources/)
server/sonic    The music server's image, Docker Compose file and documentation (its code is rust/apps/music-server)
server/homeassistant  The Home Assistant integration (custom_components/music_server)
Tests           Logic tests for the Foundation-only parts of App/Core
tools           ios-core (the phone's Rust core), linux-release (packing), phone-refresh, plex-to-navidrome
```

`Music.xcodeproj` uses a file-system synchronized group, so new Swift files
under `App/` are picked up without editing the project file.

More projects: [milescoviello.com](https://milescoviello.com)
