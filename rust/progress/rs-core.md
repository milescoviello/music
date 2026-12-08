# rs-core progress

Branch `qwen/rs-core`. Crate: `rust/crates/music-core`. Tests: `cd rust && cargo test -p music-core` (89 green).

## Done (commit: what)

- **91da10e** Models: every `App/Core` model with serde matching Swift Codable (optional
  = missing key, no nulls written), envelope `PayloadKeyed` + `decode_payload`,
  ReleaseKind precedence, ServerDate's hand-rolled RFC 3339 reader, ServerText,
  duration/size formatting, TestCopy. Tests: OpenSubsonicModel/ReleaseKind/ServerDate/
  CodableMigration ports.
- **d61d556** HTTP layer: FetchRetry (delay ladder, waiting, network_returned),
  RequestLane (tokio semaphore), ServerRoute over a `SettingsStore` trait (+MemoryStore),
  SubsonicAuth (salted MD5, %-encoding keeping a + a +), SubsonicClient with envelope
  decoding, error kinds (NotConfigured/Server/Rejected/Transport/Unanswered) and the
  MUSIC_TEST_COPY write block on every write endpoint. Fake-server tests + live
  read-only check through sonic's `/v2/subsonic` passthrough (the proxy answers with the
  payload, no envelope — verified live).
- **b1508f9** Paths (same layout, `.dat.nosync` cut-off, statvfs free bytes) and
  Diagnostics (JSON Lines, 2001-epoch dates, cut-back, legacy carry-over, redaction,
  duration) — all DiagnosticsTests ported.
- **342b85e** StreamingPolicy + StreamVariant (Swift's Codable JSON shape by hand),
  StreamQuality/PreferDownloads, SettingsLog debounce, Usage counts — tests ported.
- **205edf1** SonicClient: URL contract (sorted query, + kept, spaces in path encoded),
  SonicError::is_service_wide, Levels/Rhythm/Neighbour/LyricHit incl. NaN-is-not-JSON,
  SeekbarShape + interpolation — tests ported.
- **168bbd2/3e0731a/f6a9a0a** NameOrder + MainGenre; SearchRanking (top result,
  one-of-each, more-by, ranked songs), AlbumEdition, RecordingMatch, RecentSearches;
  rule 7 scrub (invented names, TEST-NET addresses, test user).
- **6b8aaeb** LibraryFacets (discography split, popular, named, appears-on, labels,
  moods, on-this-day, best-of, not-played-in) + StreamCacheIndex (satisfies rule,
  stalest-first eviction, protected entries).

## Next

- LibraryCache/LibraryIndex/LibraryScope store, SearchVocabulary, playlists
  (store/sync/arrangement/membership), ServerOutbox, UserStateStore, downloads, lyrics,
  opinions, the Linux plist settings store.
- Rule 8 (mcli contract) is engine-side; core only feeds it.
- "Faster and better": core stores are Mutex+JSON now; when a store grows hot (search
  indexing, 25k songs) move it behind a lane and keep the JSON small. Baseline numbers
  go here when measured.

## Rules I keep

- Same JSON on disk as Swift Codable; fixtures synthetic, invented names (rule 7).
- MUSIC_TEST_COPY=1 blocks every server write (rule 5) — tested in tests/subsonic.rs.
- No OpenSSL (rustls); cross-compiles to iOS (check on the Mac VM periodically).

## How to test

`cd rust && cargo test -p music-core`