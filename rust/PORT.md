# Music in Rust: the port

The iPhone app and the Linux desktop app were ported to Rust with one aim: **everything looks and acts the same as
in the Swift apps.** The Swift code in this repo is the specification: when in doubt, read the Swift file and do what
it does, including its edge cases, its wording and its numbers.

## What moved to Rust and what stayed

| Part | Became |
|---|---|
| `App/Core` logic (queue, playback control, autoplay, mixes, downloads, sync, server clients, stores, lyrics, search, stats, remote control, handoff) | Rust: `crates/music-core` + `crates/music-engine`, shared by both apps |
| The two players (iPhone: AVFoundation in `App/Core/QueuePlayerOutput.swift`; Linux: `Linux/Sources/MusicLogic/Audio/*`, FFmpeg + Rubber Band + PulseAudio) | One Rust player: `crates/music-player`, used by both apps. Gapless, crossfade and the equalizer are written once, and the phone gains Ogg playback. |
| Linux desktop UI (`Linux/Sources/MusicLogic/UI`, `GTK`, most of `Platform`) | Rust: `apps/music-linux` (gtk4-rs + libadwaita), binary `music`, the same look |
| iPhone SwiftUI screens (`App/Features`), widgets, Siri and App Intents, the lock screen, the audio session, Bonjour | Stay Swift (Apple-only frameworks), calling Rust through `crates/music-ffi` (UniFFI). The screens are not redrawn. |
| Apple Watch app | Removed |
| The sonic server (`server/`), the terminal client mcli (`cli/`) | Their own projects |

## Crates

- `crates/music-core`: models, HTTP with retry, the Subsonic, Navidrome, sonic, request and video clients, the library
  cache, index, facets and scope, search, playlists and their sync, downloads (catalog, planner, folders, extras,
  lyrics, most played, overnight), the stream cache, lyrics (store, timing, word timing, translations, language,
  romanizer, cleanup, match), opinions, user state, the server outbox, paths, diagnostics, the settings store.
- `crates/music-engine` (on core and player): the playback controller and queue, Autoplay and the queue extenders,
  radio, stations, the daily mixes and Guest DJs, skips, play tracking, recents, resume, the sleep timer, taste sync,
  similar lists, listening history and insights, Recap, the Home model, remote control (server, players, sessions,
  handoff), the server link, the engine file (`engine.json`), music videos, and the local pages API for mcli (rule 8),
  built from the models with no GTK so a headless engine serves it.
- `crates/music-player`: track sources (local file, cached file, HTTP range stream), decoding (FLAC, MP3, AAC and ALAC
  in M4A, Ogg Vorbis, WAV), gapless, crossfade, the equalizer and its profiles, leveling, time stretch, the analysis
  taps for the visualizers and the seekbar, outputs (PulseAudio on Linux, so `PULSE_SINK` routes it; CoreAudio on
  iOS; a null output for tests), and the desktop's music-video decoder.
- `crates/music-ffi`: the UniFFI exports of core, engine and player for Swift, built for `aarch64-apple-ios` (the
  phone) and the simulators (`tools/ios-core/build.sh`).
- `apps/music-linux`: the GTK app and its platform pieces (MPRIS, the secret store, reachability, screen inhibit,
  artwork, the updater, video, Avahi discovery, single instance, `--headless`), and the visualizers in GL.

## Rules every crate follows

1. **Same behaviour.** Each Swift file's logic is ported faithfully, with its tests: every test in
   `Tests/MusicLogicTests` and `AppTests` that covers a ported file is ported to Rust and passes. Tests are added where
   Swift had none.
2. **Same data on disk.** The Rust apps open what the Swift apps left behind, so switching loses nothing: the same
   paths (`Paths.swift`; on Linux the data in `~/.local/share/com.milescoviello.Music` and the settings in
   `<XDG_CONFIG_HOME>/music.plist`), the same JSON shapes as Swift's `Codable` (key names, dates, optionals), the same
   plist keys. Tested with synthetic fixtures.
3. **No UI types in core, engine or player.** State is observable: each service has a snapshot getter and a change
   subscription the UIs listen to (the GTK main loop on Linux, Swift on iOS through UniFFI callbacks). Platform
   services (secret store, settings on iOS, reachability, now playing, artwork decoding, discovery, the audio session)
   are traits with one implementation per platform.
4. **Cross-compiles to iOS.** No OpenSSL (rustls instead), no Linux-only crates outside `apps/music-linux` and the
   player's Linux output. HTTP is reqwest with rustls; async is tokio.
5. **Test copies never write to the real server.** `MUSIC_TEST_COPY=1` blocks every server write in the Rust core:
   scrobbles, now-playing reports, stars, ratings, playlist edits, the play queue, bookmarks, taste sync, opinions,
   requests. Swift's switch, widened to all writes, and tested.
6. **The engine file and remote port.** The engine writes `engine.json` (port, token, pid, headless; see
   `Linux/Sources/MusicLogic/Platform/EngineFile.swift`) to `MUSIC_APP_ENGINE` when that is set, else
   `$XDG_RUNTIME_DIR/com.milescoviello.Music/engine.json`. The remote control server listens on `MUSIC_REMOTE_PORT`
   when set, else 47823 (`RemoteControl.swift`).
7. **The repo is public: nothing of a real library in it.** No song, artist, album or playlist names or ids from a
   real library, and no device names, keys, tokens or addresses, in code, tests, fixtures, docs or commit messages.
   Fixtures use invented names ("Song A", "Test Artist").
8. **mcli's contract.** mcli (`cli/`) drives the engine through rule 6 and `/v1/local/page|menu|do|art|spectrum` (every
   desktop page as data, loopback and the engine file's token only), `event: changed` with topics on `/v1/events` for
   local clients (at most every 200 ms), and `MUSIC_AUDIO=null` (no sound server: the mixer runs at real-time pace and
   drops the samples). The reference is `Linux/Sources/MusicLogic/Local/*.swift`. mcli's own tests pass against the
   Rust engine.

## Faster and lighter

The same look and behaviour, but quicker and lighter than the Swift apps:

- **Starting a song.** The Swift players threw the loaded player away on every skip or tap and built a new one. The
  Rust player keeps the next tracks opened and decoded ahead, so next, a tap, or "hear this one" starts from memory,
  and streams start on their first decodable frames over a kept-alive connection.
- **Nothing heavy on the UI thread.** Ranking, stats, mixes, history, search indexing and the JSON stores run off it;
  the player never waits for the UI.
- **Lighter at rest.** No frame clocks left running, the queue never hashed or copied on every engine turn, nothing
  redrawn that did not change.

## Building

- Linux: `cd rust && cargo build --release -p music-linux` and `cargo test`. GTK 4.20 and libadwaita 1.8 or newer,
  FFmpeg 8, PulseAudio, libclang.
- iOS: `tools/ios-core/build.sh` on a Mac with Xcode and rustup's iOS targets builds the core for the phone and the
  simulators and regenerates `App/Generated/MusicFFI`; then build `Music.xcodeproj` as usual. CI
  (`.github/workflows/ios.yml`) does both.
