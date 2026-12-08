# Claude's progress (took over from the Qwen agents 2026-12-07 ~17:20)

## Done
- Tree green after the handover (b2ce673): Subsonic writes finished, fetch() refuses writes in a
  test copy, remote HTTP tests fixed, broken UI drafts parked in apps/music-linux/wip/.
- music-player, end to end (ae5a7d6, c2d8d9b):
  - decode.rs (symphonia + rubato, gapless, exact seeks), http.rs (stream downloaded straight
    through to a temp file while read), flac_skip.rs (covers never read)
  - source.rs, stretch.rs (Signalsmith), mixer.rs, backend/{pulse,apple,null,mod}.rs,
    queue_output.rs (the AudioOutput), log.rs
  - tests: tests/decode.rs (7, ffmpeg fixtures), tests/player.rs (7, frame by frame)
  - examples: stream_probe (real-server timing), play (real PulseAudio; use PULSE_SINK=rustport)
  - builds for aarch64-apple-ios and x86_64-apple-ios (VM, ~/rust-port-check/sv-rust)
- music-core paths.rs: free space via libc::statvfs.
- music-engine controller (35ae908): PlaybackController + PlaybackPolicy + AppContext trait,
  PlayTracker, ResumeStore; tests/controller.rs = AppTests/PlaybackControllerTests (16) + restore.
  Engine-thread model: Job = FnOnce(&mut PlaybackController); timers via schedule(); worker
  answers via ask().
- music-engine runtime.rs (650bdc6): the engine thread; tests/runtime.rs = real-time chain.
- music-core: settings.rs (music.plist), keychain.rs (.server-credentials.json etc.),
  download_catalog.rs (real 457-entry catalog round-trips with no difference),
  stream_cache.rs, outbox.rs, Subsonic reads completed (checked live).
- needs_transcode: only opus/wma/ape/wv now, both platforms (symphonia decodes Vorbis).

## Measured (12-07, dorm -> home over the tailnet, 78 ms RTT)
- Swift phone: skip to a downloaded song 0.1-0.2 s normally, 0.5-2.2 s on the Rank page; streams 1.0-1.3 s.
- Rust: skip to the waiting next song < 20 ms press-to-sound (test); stream start 0.38-0.56 s,
  seek 0.4-0.95 s over the tailnet (was 0.53-0.67 / 1.0-1.25 s with per-seek requests).

## Next, in order
1. music-engine: the engine runtime (one thread: jobs, player events, timers, snapshots) and
   AppState implementing AppContext over music-core; then Autoplay, QueueExtenders, history.
2. music-core: the stores the controller needs (settings, downloads catalog -> locate, stream
   cache, server outbox/scrobbles, user state), then the rest of the core file list.
3. apps/music-linux: the GTK app, page by page against the Swift one in nested KWin (Mesa EGL).
4. music-ffi + iPhone Swift layer on the VM, Duo sim.
5. Parity pass, release pipeline, main, Feather, install.

## Open checks
- rs-engine made the queue's listID a content hash instead of a UUID: check QueueSync with the
  Swift phone during the transition (both apps switch together, so only mixed-version sync).
- HTTP keep-alive between requests was not proven by the test server (it closes); real-server
  probes worked.

## The Linux UI port (started 12-07 ~20:30)
- Look: rust/apps/music-linux/resources/style.css + lighter.css = Style.swift's CSS verbatim.
  Fonts/icons still in Linux/Resources (move into the Rust app at the switch).
- Baseline screenshots: `~/.cache/rust-port/claude/nested.sh start|run|shot|click|stop NAME`
  (hidden KWin, Mesa EGL, test copy data in ~/.cache/rust-port/claude/swift/{data,config};
  Swift binary copy at ~/.cache/rust-port/claude/swift/bin/music). Swift Home baseline:
  sidebar (Home/Search/Library/Downloads, Pinned, Settings), header (back/forward, shuffle,
  folder, settings), Jump Back In tiles, Made for You shelf, bottom player bar with waveform.
- Plan: ui/reactive.rs (Observable stores on the GTK thread, fed by EngineHandle snapshots
  and App fetches) -> main.rs (adw::Application: startup/activate/shutdown, --headless,
  single instance, quick-play options) -> style.rs -> shell.rs (split view, sidebar,
  pinned, header, toasts, backdrop) -> navigation.rs/routes -> player bar + seek bar ->
  pages: Home, Library hub/lists, Album, Artist, Playlist, Search, Downloads, Now Playing
  (queue/lyrics/visualizer), Settings, Requests, Video, Stats/Recap, Setup.
  Each Swift UI file is ported with the same widget tree and CSS classes.

### UI progress
- dfc0360/061a433: app runs in nested KWin; shell + sidebar + pinned + player bar + seek bar +
  backdrop/accent match the Swift screenshot. Rust test copy: ~/.cache/rust-port/claude/rust
  (data reflinked from the swift copy); run: nested.sh start rust; nested.sh run rust
  ~/.cache/rust-port/claude/rust/bin/music (copy target/debug/music there first; kill the
  old one by rust/app.pid). Missing on the frame: seek bar waveform (needs SeekbarLevels via
  sonic), Home header buttons (gear menu, scope menu, shuffle library), page covers -> backdrop.
- Next: Home (HomeModel, HomeLayout, RecentPlaysStore/PlayOrigin in music-engine; UI:
  Builders (Shelf, Cards), HomeTiles (Jump Back In, Stations), MixPages.shelf, Rows/SongList).

### 12-07 evening: services and pages done (all verified against the Swift app side by side)
- Engine: history (60,593 plays round-trip identical), charts, recent plays, Home model, library
  index, Navidrome native client, cache/scope/silence in the hub, sonic service, stations,
  radio builder, Guest DJ rules, daily mixes (first page 10 s vs Swift 20 s, same picks),
  skips, user state, playlist store/arrangement, download center (live album download ok),
  opinions (ledger, ranking, sync; real opinions.json reads), opinion store.
- Linux UI: Home (all shelves but New Releases/Shows/On This Device), Library hub + every
  list, Album, Artist, Playlist, Rank Songs, rating sheet, menus, playlist picker, selection,
  download ring, backdrop following page covers.
- Fixed on the way: Station encoding (Swift writes {"library":{}}, _0, labels), scope store
  read strings (lost library choice), sonic default address placeholder, per-frame tick
  callbacks (constant CPU), ICU-style name order (emoji/accents), SwiftDate whole seconds.
- Still to port (Linux): ListeningInsights + ListeningPanel + Stats/History/Listening/Recap
  pages, Search, Downloads page (+ DownloadFolders, On This Device), Now Playing (lyrics,
  queue, visualizer, similar, about), Settings pages, Requests/grab, Video, Radar (New
  Releases), Shows, PlayOn/remote, MPRIS/media keys/Platform, TasteSync, PlaylistSync,
  DownloadExtras, seek bar waveform (SeekbarLevels), sonic About (SongAbout), local API
  (/v1/local for mcli), --headless engine.json. Then iOS (UniFFI + facades), release.
