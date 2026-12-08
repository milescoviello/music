TASK: You are rs-core. Port the shared data/network/storage layer of `App/Core` to `rust/crates/music-core`.
Your Swift files (App/Core/<name>.swift): Models, HTTPFetch, FetchRetry, ServerRoute, StreamingPolicy,
StreamingSettings, Paths, Diagnostics, LogReport, SendLogs, SettingsLog, UnsentLogs, AutoLogs, Usage, SigningInfo,
SubsonicClient, NavidromeClient, SonicClient, SonicService, GrabClient, GrabItems, GrabService, SlskdMonitor,
VideoClient, VideoService, OpinionClient, Opinions, OpinionStore, LibraryCache, LibraryIndex, LibraryFacets,
LibraryScope, SearchService, SearchRanking, SearchVocabulary, RecentSearches, NameOrder, MainGenre, AlbumEdition,
RecordingMatch, PlaylistStore, PlaylistSync, PlaylistArrangement, PlaylistMembership, OfflinePlaylists,
DownloadCatalog, DownloadCenter, DownloadExtras, DownloadFolders, DownloadFolderStore, DownloadLyrics,
MostPlayedDownloads, OvernightSync, OvernightWindow, StreamCache, StreamCacheIndex, LyricsStore, LyricsTiming,
LyricsLanguage, LyricTranslationStore, LyricsCleanup, LyricMatch, WordTiming, Romanizer, SongAbout, UserStateStore,
ServerOutbox, CoverColours, CoverPlaceholder, QRCode, Charts, NearbyShows, ReleaseRadar, plus the Linux
platform pieces that are really core: Linux/Sources/MusicLogic/Platform/{CurlDownload,Crypto}.swift (downloads and
hashing in plain Rust) and the settings store (Linux reads/writes `<XDG_CONFIG_HOME>/music.plist` like Foundation's
UserDefaults there; on iOS a trait the Swift side implements over UserDefaults).
Where Swift uses an Apple-only type (URLSession background downloads, Keychain, CryptoKit) define a trait or use a
portable crate; the iOS side plugs in its own implementation later.
WHY: both apps will share this crate. The engine (rs-engine), the Linux UI (rs-linux) and later the iPhone bridge
build on your models and clients.
FIRST (within your first hour): port Models.swift (+ the small types it needs) with serde matching Swift Codable,
commit, and tell rs-engine, rs-player and rs-linux the commit:
  wsx agent send --workspace music/rs-engine primary "models are in qwen/rs-core <sha>: git merge qwen/rs-core"
(same for rs-player and rs-linux). Then the HTTP layer and SubsonicClient, then the rest in any order that suits you.
TESTING: port the matching tests from Tests/MusicLogicTests. Use a local fake Subsonic/sonic HTTP server for client
tests. For live READ-ONLY checks your shell has MUSIC_SERVER (sonic at the server:8650) and MUSIC_KEY (a read-only key):
sonic's API is in `server/sonic` (FastAPI app.py, v2.py; GET $MUSIC_SERVER/openapi.json). Prove the MUSIC_TEST_COPY
write block with tests (PORT.md rule 5). Periodically check that the crate builds for iOS: rsync `rust/` to the Mac
VM (`milescoviello@192.168.0.17:~/rust-port-check/rs-core/`) and run `~/.cargo/bin/cargo build -p music-core
--target aarch64-apple-ios` there.
START: read App/Core/Models.swift, Paths.swift, HTTPFetch.swift, SubsonicClient.swift and the tests that use them.
