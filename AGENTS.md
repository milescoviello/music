# AGENTS.md

**This repository is public.** Every file, commit, issue, label, pull request and comment can be read by anyone, so
all of it is written as project text: neutral and about the code. No names of songs, artists, albums or playlists from
a real library; no device names, host names, addresses, keys or tokens; nothing addressed to a person. Fixtures use
invented names ("Song A", "Test Artist"). **Reread this file at the start of every task and again before every push.**

Sonic is an iPhone app (SwiftUI screens over a Rust core), a Linux desktop app (GTK 4, Rust) and a web player, with
the servers they play from. Both apps run the same Rust core and player. `cli/` is the terminal client (mcli).

## Layout

- `rust/crates/music-core`: models, server clients, library, downloads, lyrics, search, stores.
- `rust/crates/music-engine`: playback control, Autoplay, mixes, history and stats, remote control and handoff, the
  local pages API.
- `rust/crates/music-player`: decoding, gapless, crossfade, equalizer, outputs.
- `rust/crates/music-pictures`: pictures both apps draw the same, as pixels.
- `rust/crates/music-analysis`: one pass of audio analysis (loudness, spectrogram, rhythm, key, chords, sections,
  fingerprint, voice, MusiCNN); `rust/apps/music-analyse` runs it on the server.
- `rust/crates/music-ffi`: the UniFFI bridge the iPhone app calls; `tools/ios-core/build.sh` builds it.
- `rust/apps/music-linux`: the desktop app. `App/`: the iPhone app.
- `rust/apps/music-library`: the library server (the Subsonic and web APIs, from its own library database).
- `rust/apps/music-server`: the companion service and music API (`/v1`, `/v2`, MCP); `server/sonic` holds its image, compose
  file and documentation.
- `rust/apps/music-web`: the web player (WebAssembly, the desktop app's look), served by the library server at `/app/`.

## Before every push

`tools/check.sh` passes: formatting, clippy with warnings as errors and the tests, and on macOS the iPhone app's
tests. CI runs the same check on every pull request.

## Code

- A function does what it says or fails with a clear error: no made-up success, no silent fallback, no special case
  for one input.
- rustfmt (`rustfmt.toml`); clippy warnings are errors (lint settings in `rust/Cargo.toml` and `rust/clippy.toml`).
  Swift warnings are fixed, not left.
- Short functions and files: a file past 800 lines is split when it is next changed. Clear names.
- Comments only where they say what the code cannot.
- No dead or commented-out code, no TODOs: a known gap is an issue.
- `unsafe` only at a C boundary with no safe form: the FFI bridge (`music-ffi`), the desktop app's system calls
  (`rust/apps/music-linux/src/sys.rs`), and its GL, GObject and fontconfig calls; a one-line reason each.
- Few dependencies; third-party code is a dependency or a submodule, never copied in.

## Tests

- Every bug fixed gets a test that would have caught it.
- Tests are fast and use invented data only.
- A change to something speed-critical shows its numbers before and after, from the same machine.

## Behaviour that must hold

- The apps read what earlier versions wrote: the same paths, JSON shapes and plist keys, so an update loses nothing.
- No UI types in core, engine or player; platform services are traits with one implementation per platform.
- Core, engine and player cross-compile to iOS: rustls, no Linux-only crates outside the desktop app and the player's
  Linux output.
- A test copy never writes to the server: with `MUSIC_TEST_COPY=1` every server write is refused (scrobbles, ratings,
  playlists, the play queue, taste, opinions, requests).
- The engine file and remote port: `engine.json` at `MUSIC_APP_ENGINE`, else
  `$XDG_RUNTIME_DIR/com.milescoviello.Music/`; remote control on `MUSIC_REMOTE_PORT`, else 47823.
- mcli drives the engine through `/v1/local/page|menu|do|art|spectrum` and `event: changed` on `/v1/events`; its tests
  pass against the engine.

## Workflow

- An issue for every task or bug, with a type, an area and a priority label, and its milestone.
- One branch per issue (`fix/...`, `feat/...`, `chore/...`) and one pull request into `main` that says `Fixes #N`.
- Conventional Commits for commits and pull request titles. A commit says what changed and the measured result.
- The pull request follows `.github/pull_request_template.md`.
- Docs change in the same commit as the code. Notes and investigations go in the issue or pull request, not in new
  files.
- Review the diff before pushing.
