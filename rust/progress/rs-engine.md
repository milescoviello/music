# rs-engine progress

## Done

- **models** (`src/models.rs`): `Song` re-exported from music-core (rs-core 91da10e, merged);
  `recording_key` / `is_same_recording` helpers (rs-core owns the real PlaylistMembership once
  ported — keep in sync); `RepeatMode` with Swift's `off/all/one` + cycle + symbol.
- **stations** (`src/stations.rs`): the `Station` enum with Swift's exact Codable shape for
  associated-value cases (`{"decade":{"value0":1990}}`), id/title/subtitle/symbol/is_endless,
  mood names, mix titles; `StationRules` (refill, fresh, deep cuts, time travel, interleave).
- **queue** (`src/queue.rs`): full `PlaybackQueue` port — permutation shuffle, keeping-current
  shuffles, Up Next semantics (Play Next / Add to Up Next / Add to Queue / DJ picks), smooth-shuffle
  reorder, remove/move/clear with position tracking, `one_copy_each`. All of
  PlaybackQueueTests + UpNextTests ported (46 tests).
  - `list_id` is a SHA-256 content hash formatted like a UUID (Swift regenerates a random UUID on
    change; the hash changes exactly when the list does and survives save/load — better for tests).
    **Perf note (PORT.md "Faster and better"): never call `list_id()` on a tick** — it encodes the
    whole queue. Hot paths (remote server's window dedup, queue sync) must cache the string and
    recompute only on an explicit change signal.
- **queue store** (`src/queue_store.rs`): two-file persistence (list written only when its hash
  changes, position always), legacy single-file read + migration, position recovered by song id
  after a crash between writes. All PlaybackQueueStoreTests ported.
- **sleep timer** (`src/sleep_timer.rs`): wall-clock deadline modes + End of track / End of album;
  `check(now)` fires once at the deadline (the controller's tick replaces Swift's task);
  `track_did_finish` for the track-bound modes. All SleepTimerTests ported + a fire-once test.
- **mix** (`src/mix.rs`): identity, artist key, half-life daily-capped scores (local midnight via
  chrono), heavy rotation with skip penalties, pick_played / pick_radio / choose with the day's
  splitmix64 `DayRandom` (deterministic per day+salt), affinity, covers, `repaired_date`
  (StoredDate). TasteRadioTests + the heavy-rotation skip test ported.
- **skip** (`src/skip.rs`): `Skip` (id defaults on decode, as Swift), is_early / passing-through /
  penalties / avoided; `SkipLog` (load with date repair, record, merge, 20k cap, atomic save);
  `SkipStats::most_skipped` with a provisional normalised() (deunicode + strip "the"; swap for
  rs-core's SearchRanking when it lands). All SkipMemoryTests ported.

Tests: `cd rust && cargo test -p music-engine` — 72 green.

## In progress / next

1. **Remote wire types** (`src/remote/`): RemoteCommand (flat JSON, camelCase actions), RemoteState
   (+ `differs`), RemoteQueue window (`range`), RemoteInfo/Peer/Now/HandoffQueue/SharedSession,
   EventStream parser + frame, HandoffChoice, PairingLink, RemoteMirror. Port RemoteControlTests.
2. **HTTP server**: tokio + hyper (request/response one-per-connection, 64 MB body cap, LAN-only
   peers, SSE framing, status reasons as Swift's), pairing (code, 2 min, 5 tries, QR key), device
   store (token per device + peerID), engine.json (MUSIC_APP_ENGINE or XDG_RUNTIME_DIR, 0600).
   Test against mcli's `cli/tests/fake_engine.py` expectations and a real HTTP client.
3. **PlaybackController** (2293 lines) + AppState + Autoplay + QueueExtenders + QueueSync +
   QuickPlay + RadioBuilder + StationService + handoff + ServerLink + AccountTrust + PeerMedia.
   Agreed with rs-player: AudioOutput trait in music-player/src/output.rs; Policy::transition
   returns Option<Fade{overlap, beats}>; make_chain -> Option<DspChain>; PlayerEvent enum pushed
   into a Sender the controller drains each tick.
4. Listening history/calendar/insights/numbers/shape/repair, recap, stats insights, home model,
   rediscovery, trip mode, track shape, taste sync, recent plays, play tracker/merge.

## Agreements with other agents

- rs-player (msg #320): AudioOutput boundary agreed — trait in music-player/src/output.rs;
  `Policy::transition(from,to) -> Option<Fade>` (beat match folded in); `make_chain(&Song) ->
  Option<DspChain>` (owned struct); events as one `PlayerEvent` enum into a Sender drained per
  tick: Advanced(Option<String>), Unreachable(String), FailedMidTrack(String,f64),
  CouldNotOpen(String,bool), Tick(f64,bool), MediaServicesReset. Song = music_core::models::Song
  (duration Option<i64> seconds; output getter stays f64).
- rs-core: models merged (91da10e). Asked for `Default` on Song (fixtures) — pending.
- rs-linux: engine.json + discovery trait are mine; mDNS/Avahi implementation to agree with them.
- Discovery: `RemoteAdvertising` trait (publish/withdraw) in engine; Avahi impl may be rs-linux's —
  agree before writing one.

## Perf baseline (PORT.md "Faster and better")

- Swift baseline for my part: queue ops are O(1)-ish except `list_id` (hash) — keep it off ticks;
  the 4 Hz publish path dedups by cached string, not by re-hashing. Measure the desktop app's RSS
  (~580 MB) and idle wakeups before/after the engine lands; record numbers here.
- No measurements taken yet (engine not running end-to-end yet).

## How to run

- `cd rust && cargo test -p music-engine` (72 tests).
- mcli fake-engine contract: `cli/tests/fake_engine.py` is what mcli tests against; my server must
  answer the same surface (POST /v1/command bearer 204; GET /v1/events SSE hello/queue/state;
  GET /v1/info; engine.json {port,token,pid,headless} 0600).