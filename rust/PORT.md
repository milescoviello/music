# Music in Rust: the port

The owner's order (2026-12-07): port the iPhone app and the Linux desktop app to Rust. **Everything must end up looking and
acting the same as today.** The Swift code in this repo is the specification: when in doubt, read the Swift file and
do what it does, including its edge cases, its wording and its numbers.

## What moves to Rust and what stays

| Part | Becomes |
|---|---|
| `App/Core` logic (queue, playback control, autoplay, mixes, downloads, sync, server clients, stores, lyrics, search, stats, remote control, handoff) | Rust: `crates/music-core` + `crates/music-engine`, shared by both apps |
| The two players (iPhone: AVFoundation in `App/Core/QueuePlayerOutput.swift` + `AudioOutput`/`AudioTap`/`DSP`; Linux: `Linux/Sources/MusicLogic/Audio/*` FFmpeg + Rubber Band + PulseAudio) | ONE Rust player: `crates/music-player`, used by both apps. Gapless, crossfade, EQ written once. The phone gains .ogg playback. |
| Linux desktop UI (`Linux/Sources/MusicLogic/UI`, `GTK`, most of `Platform`) | Rust: `apps/music-linux` (gtk4-rs + libadwaita), binary `music`, pixel-for-pixel the same look |
| iPhone SwiftUI screens (`App/Features`), widgets (`Widgets/`, `Shared/`), Siri/App Intents, lock screen (MPNowPlayingInfoCenter), AVAudioSession, Bonjour | STAY SWIFT (Apple-only frameworks), rewired to call Rust through `crates/music-ffi` (UniFFI). The screens are not redrawn. |
| Apple Watch app (`Watch/`, `Link/`, `App/Features/Watch`) | DELETED (the owner: "unusable and shouldnt even exist anymore") |
| sonic server (`server/`), terminal client mcli (`cli/`) | Out of scope: stay Python. mcli is another session's work. |

## Crates

- `crates/music-core`: models (`Models.swift`), HTTP + retry, Subsonic/Navidrome/sonic/Hermes/grab/slskd/video clients,
  library cache/index/facets/scope, search, playlists + sync, downloads (catalog, planner, folders, extras, lyrics,
  most-played, overnight), stream cache, lyrics (store, timing, word timing, translations, language, romanizer,
  cleanup, match), opinions, user state, server outbox, paths, diagnostics/logs, settings store.
- `crates/music-engine` (depends on core + player): playback controller + queue, autoplay, queue extenders, radio,
  stations, mixes/daily mixes/smart shuffle/guest DJ, skips, play tracking + merge, recents, resume, sleep timer, taste
  sync, track shape, similar lists, listening history/calendar/insights/numbers/shape/repair, recap + stories, stats
  insights, home model/layout, rediscovery, release radar hookup, trip mode, remote control (server, HTTP server,
  players, session, lines, car), handoff, server link, account trust, peer media, the engine file (engine.json), and the
  local pages API for mcli (`Linux/Sources/MusicLogic/Local/*`, rule 8), built from core/engine models with no GTK so a
  headless engine serves it.
- `crates/music-player`: track sources (local file, cached file, HTTP range stream), decoding (symphonia or better;
  must cover FLAC, MP3, AAC/ALAC in M4A, Ogg Vorbis, WAV), gapless, crossfade, EQ/DSP + equalizer profiles, audio
  settings, ReplayGain/volume, time stretch (today: Rubber Band on Linux, `BeatMatch`), analysis taps for visualizers
  and seek-bar levels (`AudioTap`, `AudioSampleBuffer`, `SeekbarLevels`, `TrackAnalyzer`), rhythm store, outputs:
  PulseAudio on Linux (as `PulseOutput.swift` does, so `PULSE_SINK` routes it), CoreAudio on iOS, and a null/WAV
  output for tests.
- `crates/music-ffi`: UniFFI exports of core/engine/player for Swift. Built on the Mac VM for `aarch64-apple-ios`
  (phone) and `x86_64-apple-ios` (the Intel VM's simulator).
- `apps/music-linux`: the GTK app, its platform pieces (MPRIS now-playing, secret/keychain, reachability, screen
  inhibit, textures/artwork, updater, video, Avahi discovery, single instance, `--headless`), visualizers (GL).

## Rules every crate follows

1. **Same behaviour.** Port each Swift file's logic faithfully, with its tests: every test in `Tests/MusicLogicTests`
   and `AppTests` that covers a file you port is ported to Rust and passes. Add tests where Swift had none.
2. **Same data on disk.** The Rust apps open what the Swift apps left behind, so switching loses nothing: same paths
   (`Paths.swift`; Linux data dir `~/.local/share/com.milescoviello.Music`, settings `<XDG_CONFIG_HOME>/music.plist`,
   i.e. the binary's name), same JSON shapes as Swift's `Codable` (key names, dates, optionals), same plist keys.
   Test this with fixtures. **The repo is PUBLIC: fixtures are synthetic, never copies of The owner's real data.** You may
   READ his real data (`~/.local/share/com.milescoviello.Music`, `~/.config/music.plist`) to learn formats; never
   write to it.
3. **No UI types in core/engine/player.** State is observable: each service has a snapshot getter and a change
   subscription the UIs listen to (GTK main loop on Linux, Swift on iOS via UniFFI callbacks). Platform services
   (secret store, settings on iOS, reachability, now-playing, artwork decoding, discovery, audio session) are traits
   in core/engine with one implementation per platform.
4. **Cross-compiles to iOS.** No OpenSSL (use rustls), no Linux-only crates outside `apps/music-linux` and the
   player's Linux output. HTTP: reqwest with rustls (or equivalent). Async: tokio.
5. **Test copies never write to the real server.** `MUSIC_TEST_COPY=1` (set in every agent shell) must block EVERY
   server write in the Rust core: scrobbles, now-playing reports, stars, ratings, playlist edits, play queue,
   bookmarks, taste sync, opinions, requests. Port the Swift switch and widen it to all writes. Tested.
6. **The engine file and remote port.** The engine writes `engine.json` (contract: `music --headless`, port, token,
   pid, headless; see `Linux/Sources/MusicLogic/Platform/EngineFile.swift`) to `MUSIC_APP_ENGINE` when that is set,
   else `$XDG_RUNTIME_DIR/com.milescoviello.Music/engine.json`. The remote control server listens on
   `MUSIC_REMOTE_PORT` when set, else 47823 as today (`RemoteControl.swift`). mcli (Python, `cli/`) must keep working
   against the Rust engine unchanged.

7. **The repo is PUBLIC: nothing of The owner's library in it.** No song, artist, album or playlist names or ids from
   his library, no device names, keys, tokens or addresses of his machines in code, tests, fixtures, docs or commit
   messages. Invent names ("Song A", "Test Artist"). (Main refused 39 commits for exactly this on 12-07.)
8. **mcli's contract (main f576cc2, 12-07).** mcli is now Rust (`cli/`, its own Cargo.toml, `cd cli && cargo test`)
   and needs, on top of rule 6, everything the Swift engine serves since 0759ae4: `/v1/local/page|menu|do|art|spectrum`
   (every desktop page as data, loopback + engine.json token only), `event: changed` with topics on /v1/events for
   local clients (at most every 200 ms), and `MUSIC_AUDIO=null` (no sound server: the mixer runs at real-time pace and
   drops the samples, so tracks play through silently). Reference: `Linux/Sources/MusicLogic/Local/*.swift` (LocalModel
   = the JSON shapes, LocalPages/Menus/Actions/Settings/History/Lyrics/Rank/Requests/More = what each page holds),
   `Linux/Sources/MusicLogic/Audio/PulseOutput.swift`. mcli's own tests and its 38 workflows must pass against the
   Rust engine.

## Faster and better (the owner, 12-07: "this should also be speeding up the app and making it run better")

Same look and behaviour, but quicker and lighter. Measure the Swift app first, then beat it, and keep the numbers in
your progress file:
- **Starting a song.** Today every skip, tap or "hear this one" throws the loaded player away and builds a new one
  (`PlaybackController.next()` -> `rebuildOutput` -> new AVPlayerItem + EQ tap). That costs 0.1-0.2 s on a good
  day and 0.5-2.2 s when the screen is busy (the phone's logs 12-07: comparing songs on the Rank page, each hear =
  Play Next + Next, median 0.57 s, up to 2.1 s; streams ~1.0-1.3 s every time). The Rust player keeps the next
  tracks (and anything just put next) opened and pre-decoded, so next/tap/hear starts from memory, and streams
  fetch the next track's first seconds ahead and start on the first decodable frames over a kept-alive
  connection. Targets: download or cached file < 100 ms from the press to sound, LAN stream < 400 ms.
- **Nothing heavy on the UI thread.** Ranking/opinions, stats, mixes, history, search indexing, JSON stores run off
  it; the player never waits for the UI.
- **Lighter.** The desktop Swift app sits at ~580 MB resident and wakes often; aim far lower (measure RSS and idle
  wakeups/CPU with the window open and closed, playing and paused). Fast cold start (window with content), smooth
  scrolling of long lists (25k songs, 400-song queues).

## Building

- Linux (the laptop): `cd rust && cargo build` / `cargo test`. `CARGO_BUILD_JOBS` is set for you; keep it. GTK 4.20,
  libadwaita 1.8, libpulse 17, epoxy and Rubber Band are installed.
- iOS: on the Mac VM `ssh milescoviello@192.168.0.17` (Xcode 26.5, rustup with `aarch64-apple-ios`,
  `aarch64-apple-ios-sim`, `x86_64-apple-ios`; cargo at `~/.cargo/bin/cargo`). The iPhone Duo simulator scripts are in
  `the server:~/duo-sim/MUSIC-DEV.md`. CI (`.github/workflows/ios.yml`) runs on that VM.

## Seeing the apps (Linux)

GUI test copies run in a nested KWin, never on The owner's screen: kit in `~/.local/share/music-dev/nested-test/`
(README). `session.sh` starts a hidden KWin with its own D-Bus; `nest.py click|scroll|type` drives it; `shot.sh`
screenshots it. The reference Swift app is `~/.local/bin/music`: COPY it to your own folder (keep the name `music`) and
run the copy there with test-copy data. **While the local model fills the NVIDIA GPU, the nested KWin must
render with Mesa (the Intel iGPU):** start it with
`__EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json` in its environment, otherwise it logs
"Failed to find a working output layer configuration" and draws nothing (checked 12-07; `KWIN_COMPOSE=Q` avoids the
error but spectacle then gets no picture). When you stop a nested session, also stop the portal/a11y daemons its bus
started (they outlive `dbus-run-session`): kill by PID the processes whose DBUS_SESSION_BUS_ADDRESS is that bus. Compare both apps side by side screen by screen; the Rust one must match.

## Safety (The owner's real system)

- The owner's real Music app is running (his D-Bus session, port 47823, his music playing). Never send it anything,
  never stop or restart it, never install over `~/.local/bin/music`, never write his data dirs or
  `$XDG_RUNTIME_DIR/com.milescoviello.Music/`.
- Your shell has `MUSIC_TEST_COPY=1`, `MUSIC_APP_ENGINE`, test `XDG_DATA_HOME`/`XDG_CONFIG_HOME`, no `WAYLAND_DISPLAY`
  and no session D-Bus, and sound goes to the null sink `rustport`. Keep it that way: nothing you start may open a
  window on his screen, talk to his session bus, or play sound out loud.
- Never stop, restart or reconfigure the local model server (`qq`, `qwen4`, `fn`, Strata, llama-server): you are
  running on it. Never run `perf-mode`/`pm`.
- No sudo, no system packages (emerge), no edits outside your worktree except `~/.cache/rust-port/` and cargo's own
  caches. Kill only processes you started, by PID (`pgrep -f` matches its own shell).
- Commit on your own branch only. Never push, never touch remotes or GitHub. Claude (the supervisor) merges.

## Working together

- Branches: `qwen/<slug>` per agent. The integration branch is `rust-port`; Claude merges your work into it.
  Pull others' work with `git merge rust-port` (or `git merge qwen/<their-slug>`) whenever you need it.
- Ask another agent: `wsx agent send --workspace music/<slug> primary "..."`. Workspaces: `rs-core`, `rs-engine`,
  `rs-player`, `rs-linux` (later `rs-ios`, `rs-parity`).
- **Keep `rust/progress/<slug>.md` current** (what is done, what is next, open questions, how to run your tests).
  After a context compaction, re-read this file, your brief in `rust/briefs/`, and your progress file first.
- Report with `wsx status set working|blocked|done --message "..."`. When blocked on another agent, message it and
  carry on with something else.

## Phases

1. Now: rs-core, rs-engine, rs-player, rs-linux in parallel.
2. Then: rs-ios (music-ffi + the Swift layer over it in the iPhone app, built and run on the VM's Duo simulator,
   watch app removed), rs-parity (side-by-side checks of every screen and behaviour on both platforms, bugs routed).
3. Claude: release pipeline (iOS CI on the VM, Linux release tarball, install scripts), merge to `main`, publish to
   Feather, install on the laptop. Both apps switch over at the same time.
