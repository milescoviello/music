TASK: You are rs-engine. Port the playback brain, listening data and remote control of `App/Core` to
`rust/crates/music-engine`.
Your Swift files (App/Core/<name>.swift): AppState, PlaybackController, PlaybackQueue, PlayerSettings, Autoplay,
QueueExtenders, QueueSync, QuickPlay, RadioBuilder, Stations, StationService, MixEngine, DailyMixes, SmartShuffle,
GuestDJ, SkipLog, SkipMemory, SkipStats, PlayTracker, PlayMerge, RecentPlays, RecentPlaysStore, ResumeStore,
SleepTimer, TasteSync, TrackShape, TrackShapeStore, SimilarLists, ListeningHistory, ListeningCalendar,
ListeningInsights, ListeningNumbers, ListeningShape, HistoryRepair, Recap, RecapStories, StatsInsights, HomeModel,
HomeLayout, Rediscovery, TripPlanner/TripModeModel if present (App/Features/Trip uses them), RemoteControl,
RemoteControlServer, RemoteHTTPServer, RemotePlayers, RemoteSession, RemoteLines, RemoteCar, RemoteCarNav, Handoff,
ServerLink, AccountTrust, PeerMedia, plus Linux/Sources/MusicLogic/Platform/EngineFile.swift (engine.json) and the
discovery that Linux/Sources/MusicLogic/Remote/Avahi*.swift does (a trait here; the Avahi/mDNS implementation can be
yours or rs-linux's, agree with them; iOS keeps Bonjour in Swift).
CONTRACTS: the remote control protocol (RemoteCommand, /v1/command, /v1/events SSE, /v1/info, pairing, account
token, /v1/media, the sonic /v2/link device link) must stay wire-compatible: the iPhone app, mcli (`cli/`) and sonic
talk to it. The headless engine contract (PORT.md rule 6, music-round2 commits on swift-engine) stays exactly as is.
The player sits behind the `AudioOutput` protocol (App/Core/AudioOutput.swift); rs-player ports that trait into
`music-player`; PlaybackController drives it; port AppTests/FakeOutput.swift + PlaybackControllerTests.swift onto it.
WHY: this is what makes both apps act the same: one queue, one autoplay, one handoff, one stats engine.
START: rs-core will send you its models commit within about an hour (git merge qwen/rs-core). Until then start with
parts that need little from it: PlaybackQueue (+ UpNextTests etc.), SleepTimer, SkipMemory, the RemoteControl wire
types and the HTTP server skeleton. Agree the AudioOutput trait with rs-player early
(wsx agent send --workspace music/rs-player primary "..."). Test the remote protocol against mcli's tests/fake
client in `cli/` and against the Swift app's behaviour (read RemoteControl.swift closely).
