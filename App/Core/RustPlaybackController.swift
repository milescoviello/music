import Foundation
import Observation

/// The player as the Rust engine drives it: every observable the screens read is
/// republished from the engine's snapshot -- the engine's dedup is the only dedup --
/// and every action crosses the bridge as JSON. The engine is the only source of truth,
/// and this is its view.
///
/// The snapshot arrives on the engine thread (the sink the bridge sets); each one hops
/// to the main actor before touching an observable.
@MainActor
@Observable
final class RustPlaybackController {
    // MARK: - Observable state, republished from the engine's snapshot

    private(set) var queue = PlaybackQueue()
    private(set) var isPlaying = false
    private(set) var isBuffering = false
    /// The playhead is moving: playing, or showing a followed place. The engine says.
    private(set) var isTimeMoving = false
    /// Seconds. Read by the in-app scrubber at 4 Hz.
    private(set) var elapsed: Double = 0 {
        didSet { elapsedChangedAt = .now }
    }
    /// When `elapsed` last moved, for `elapsedNow`.
    @ObservationIgnored private var elapsedChangedAt = Date.distantPast
    private(set) var speed: Float = 1
    /// The track's length, as the engine reports it.
    private(set) var duration: Double = 0

    /// Seconds into the track at this moment, not at the last tick: the engine's snapshot
    /// moves a few times a second, and a line of lyrics timed by a tap from it was up to
    /// a quarter of a second early. Carried on from the last tick at the playing speed.
    var elapsedNow: Double {
        guard isPlaying && !isBuffering else { return elapsed }
        let since = min(max(0, Date.now.timeIntervalSince(elapsedChangedAt)), 0.5)
        return elapsed + since * Double(speed)
    }

    /// The track playing.
    private(set) var currentSong: Song?
    private(set) var hasQueue = false
    /// Whether Add to Up Next is on offer: something added is still to come.
    private(set) var canAddToUpNext = false
    private(set) var canGoNext = false
    /// The track that could not be fetched because the server did not answer, until it
    /// plays. Drives the "Can't reach the server · Try Again" strip.
    private(set) var unreachableSongID: String?

    /// Set when playback started somewhere other than the beginning because a resume
    /// position was known. Drives the "Resumed from 42:10 · Start over" strip.
    var resumeNotice: ResumeNotice?

    struct ResumeNotice: Equatable, Sendable {
        let songID: String
        let seconds: Double
    }

    /// A song that would not play though the server answered, and what was done about it.
    /// Drives the player's "Couldn't play" strip. The engine's copy is the source; this
    /// is decoded from its snapshot.
    private(set) var playTrouble: PlayTrouble? {
        didSet { if let playTrouble { Task { await Diagnostics.shared.record("playback", "shown: wouldn't play \(playTrouble.songID), \(playTrouble.step)") } } }
    }

    struct PlayTrouble: Equatable, Sendable {
        enum Step: Equatable, Sendable {
            /// Asked for once more.
            case retrying
            /// Gone past, on to the next song.
            case skipped
            /// Too many in a row: stopped, rather than working through the queue.
            case stopped
        }
        let songID: String
        let title: String
        let step: Step

        /// What the player's strip says; nil when it is not for the song playing now.
        func line(current: String?) -> String? {
            switch step {
            case .retrying: songID == current ? "Couldn't play this song, trying again…" : nil
            case .skipped: "Skipped “\(title)”: it wouldn't play"
            case .stopped: "Couldn't play the last \(RustPlaybackController.unplayableLimit) songs"
            }
        }
    }

    nonisolated static let unplayableLimit = 3

    /// The lock screen, Control Centre and the headphones' own commands. The engine is
    /// the only source; this publishes what it says, at the moments it says it.
    private let nowPlaying = NowPlayingCenter()

    /// Counts every time something new is put on to play: what a station's batch reads
    /// before and after, to stand down if something else was put on in the wait.
    private(set) var playGeneration = 0
    /// Whether the queue tops itself up (a station, or a mix that extends): the Autoplay
    /// carousel asks before offering to extend it.
    private(set) var isSelfExtending = false
    /// Whether what plays now comes over the network right now.
    private(set) var isStreaming = false
    /// The current track while it has still not opened: what a handoff waits on before
    /// moving to the other device's place.
    private(set) var isOpening = false
    /// When the local queue was last written to disk: what QueueSync and Handoff compare
    /// a remote queue against.
    private(set) var lastSavedAt: Date?

    /// Another device this one is playing to. The engine carries the followed queue;
    /// while one is followed, this stays nil and the engine's snapshot shows the place.
    private(set) var remote: (any RemotePlayerLink)?

    /// A video standing in for the track. The engine carries its own copy for the guards;
    /// this is the phone's, for the screens' "is a video up" checks.
    @ObservationIgnored private(set) var video: (any VideoStandIn)?

    /// Set while two songs are being compared: moving between them is listening, not a
    /// verdict on either. The engine's copy guards its skip counting.
    @ObservationIgnored var isComparing = false {
        didSet { setComparing(playing: isComparing) }
    }

    // MARK: - The bridge

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var lastQueueVersion: UInt64 = 0
    /// What the engine was last told of video mode (`videoModeChanged`).
    @ObservationIgnored private var toldVideoMode: Bool?
    @ObservationIgnored private var attached = false

    /// This device's own sound: headphones pulled out, a call. The engine's pause and
    /// play are the same ones the screens make.
    @ObservationIgnored let session = AudioSessionCoordinator()

    /// The snapshot's shape, as the engine writes it (camelCase; the engine's dedup is
    /// the only dedup, so every snapshot is a changed one).
    private struct Snapshot: Decodable {
        let current: Song?
        let isPlaying: Bool
        let isBuffering: Bool
        let isTimeMoving: Bool
        let elapsed: Double
        let duration: Double
        let speed: Float
        let position: Int
        let count: Int
        let queueVersion: UInt64
        let source: String
        let canGoNext: Bool
        let canAddToUpNext: Bool
        let unreachable: String?
        let trouble: TroubleJSON?
        let resumedFrom: Double?
        let upNextCount: Int
        let playGeneration: Int
        let isSelfExtending: Bool
        let isStreaming: Bool
        let isOpening: Bool
        let lastSavedAt: Double?
    }

    private struct TroubleJSON: Decodable {
        let songID: String
        let title: String
        let step: String
    }

    /// The queue's JSON, read when its version changes: what `queue` is rebuilt from.
    private struct QueueJSON: Decodable {
        let tracks: [Song]
        let order: [Int]
        let position: Int
        let isShuffled: Bool
        let repeatMode: RepeatMode
        let sourceDescription: String
        let lastAddedTrackIndex: Int?
        let station: Station?
        let baseCount: Int?
    }

    /// Starts the engine (once) and listens to it. Called by `AppState` at launch, in
    /// place of building a local player.
    func attach(appState: AppState) {
        guard !attached else { return }
        attached = true
        self.appState = appState
        session.configure()
        // About this device's own sound: headphones pulled out, a call. A computer being
        // played to is not affected, and pausing it from here also never resumed it.
        session.onPause = { [weak self] in
            guard let self, remote == nil else { return }
            self.pause()
        }
        session.onResume = { [weak self] in
            guard let self, remote == nil else { return }
            self.play(handingOff: false)
        }
        session.onOutputChange = { [weak appState] device in
            appState?.audio.outputChanged(to: device)
        }
        session.reportOutput()
        // The headphones', car's and lock screen's own presses: the engine's, as any
        // screen's are. No guard on a followed device -- these are this device's presses.
        nowPlaying.onPlay = { [weak self] in self?.play() }
        nowPlaying.onPause = { [weak self] in self?.pause() }
        nowPlaying.onToggle = { [weak self] in self?.togglePlayPause() }
        nowPlaying.onNext = { [weak self] in self?.next() }
        nowPlaying.onPrevious = { [weak self] in self?.previous() }
        nowPlaying.onSeek = { [weak self] time in self?.seek(to: time) }
        // The engine's roots are Swift's roots, exactly: the data root where downloads and
        // the queue file live, the caches root where the stream cache and covers live. The
        // engine creates what is missing; Swift's bootstrap has already made and marked them.
        // The settings ride along: the engine's reads and writes are the phone's defaults.
        // Before the engine starts: its log lines go to this app's log (which it shows and
        // sends), and the plays and skips it counts to this app's history and skip log.
        registerPhoneHooksEngine(PhoneHooksBridge(appState))
        // The name other devices know this phone by, where the engine reads it: it saves the
        // queue under it, and without it called the phone "Desktop".
        if UserDefaults.standard.string(forKey: "remote.name")?.isEmpty ?? true {
            UserDefaults.standard.set(RemoteControlServer.shared.name, forKey: "remote.name")
        }
        // End of track and end of album: the engine knows when a track ends, and stops there.
        appState.sleepTimer.onModeChange = { mode in
            switch mode {
            case .endOfTrack: setSleepAtTrackEndEngine("track", albumID: nil)
            case let .endOfAlbum(albumID): setSleepAtTrackEndEngine("album", albumID: albumID)
            case .off, .at: setSleepAtTrackEndEngine("off", albumID: nil)
            }
        }
        // The saved sign-in first: the queue the engine restores as it starts needs it
        // for its stream address.
        useCredentials(appState.credentials ?? Keychain.loadCredentials())
        startEngine(
            dataDir: Paths.root.path,
            cacheDir: Paths.caches.path,
            settings: UserDefaultsSettingsBridge(.standard)
        )
        let pump = SnapshotPump { [weak self] json in
            Task { @MainActor in self?.apply(json) }
        }
        registerPlaybackListener(listener: pump)
        // The song's video follows the engine's songs: it says when one changes, or when
        // play is pressed with Video chosen.
        registerVideoFollowerEngine(VideoFollowerBridge(appState))
        videoModeChanged()
        networkChanged()
    }

    /// The sign-in, to the engine: what its stream addresses and its own requests to the
    /// server are made with. The phone's Keychain keeps it; the engine does not save it.
    func useCredentials(_ credentials: SubsonicClient.Credentials?) {
        useEngineCredentials(
            baseUrl: credentials?.baseURL.absoluteString,
            username: credentials?.username ?? "",
            password: credentials?.password ?? ""
        )
    }

    /// Video chosen and the service answering, to the engine: while it is, a new song's track
    /// waits silent for its video rather than being heard first.
    func videoModeChanged() {
        guard let video = appState?.video else { return }
        let mode = video.isVideoMode
        guard mode != toldVideoMode else { return }
        toldVideoMode = mode
        setVideoModeEngine(mode)
    }

    /// The app came back to the foreground: resume music that an interruption paused and
    /// never said so about.
    func appBecameActive() {
        session.resumeIfInterruptionWentUnreported()
    }

    /// One snapshot: republish what changed, and read the queue when it moved.
    private func apply(_ json: String) {
        guard let data = json.data(using: .utf8),
              let snapshot = try? JSONDecoder().decode(Snapshot.self, from: data)
        else { return }
        let wasSongID = currentSong?.id
        let wasPlaying = isPlaying
        let wasElapsed = elapsed
        setPlaying(snapshot.isPlaying)
        isBuffering = snapshot.isBuffering
        isTimeMoving = snapshot.isTimeMoving
        elapsed = snapshot.elapsed
        duration = snapshot.duration
        speed = snapshot.speed
        currentSong = snapshot.current
        hasQueue = snapshot.count > 0
        canGoNext = snapshot.canGoNext
        canAddToUpNext = snapshot.canAddToUpNext
        unreachableSongID = snapshot.unreachable
        playTrouble = snapshot.trouble.flatMap { trouble in
            let step: PlayTrouble.Step
            switch trouble.step {
            case "retrying": step = .retrying
            case "skipped": step = .skipped
            case "stopped": step = .stopped
            default: return nil
            }
            return PlayTrouble(songID: trouble.songID, title: trouble.title, step: step)
        }
        if let from = snapshot.resumedFrom, let id = snapshot.current?.id {
            resumeNotice = ResumeNotice(songID: id, seconds: from)
        } else {
            resumeNotice = nil
        }
        playGeneration = snapshot.playGeneration
        isSelfExtending = snapshot.isSelfExtending
        isStreaming = snapshot.isStreaming
        isOpening = snapshot.isOpening
        lastSavedAt = snapshot.lastSavedAt.map { Date(timeIntervalSince1970: $0) }
        if snapshot.queueVersion != lastQueueVersion {
            lastQueueVersion = snapshot.queueVersion
            refreshQueue()
        }
        // The service's answering comes and goes without telling: read with every snapshot.
        videoModeChanged()
        // The lock screen at the moments it should change: a new song, a play, a pause,
        // or the position jumping back -- a restart, which the extrapolation would miss.
        if currentSong?.id != wasSongID || isPlaying != wasPlaying || (wasPlaying && elapsed + 2 < wasElapsed) {
            publishNowPlaying()
        }
        // A new track: the most-played downloads may go on (they wait for no stream).
        if currentSong?.id != wasSongID, currentSong != nil {
            appState?.mostPlayed.advance()
        }
    }

    /// What the lock screen and the widgets show now: the engine's song and status.
    /// The position goes with it only at these moments -- the system extrapolates
    /// between them, and a per-tick publish makes its scrubber stutter.
    private func publishNowPlaying(elapsed override: Double? = nil) {
        guard let song = currentSong else {
            nowPlaying.clear()
            return
        }
        nowPlaying.update(
            song: song,
            elapsed: override ?? elapsed,
            duration: duration > 0 ? duration : Double(song.duration ?? 0),
            isPlaying: isPlaying,
            speed: speed,
            queueIndex: queue.position,
            queueCount: queue.order.count,
            canGoNext: canGoNext
        )
        // The cover, and the next two tracks' too, so a skip lands on its artwork rather
        // than on a grey square that fills in. A fetch that started for the previous
        // track must not land on this one.
        if let artwork = appState?.artwork {
            let id = song.coverArt
            let songID = song.id
            Task { @MainActor in
                guard let image = await artwork.image(for: id, size: .full) else { return }
                guard currentSong?.id == songID else { return }
                nowPlaying.setArtwork(image, songID: songID)
            }
            let coming = queue.upcoming(2).map(\.coverArt)
            artwork.prefetch(coming, size: .full)
            artwork.prefetch(coming, size: .thumb)
        }
    }

    private func refreshQueue() {
        guard let data = queueJson().data(using: .utf8),
              let json = try? JSONDecoder().decode(QueueJSON.self, from: data)
        else { return }
        var rebuilt = PlaybackQueue()
        rebuilt.tracks = json.tracks
        rebuilt.order = json.order
        rebuilt.position = json.position
        rebuilt.isShuffled = json.isShuffled
        rebuilt.repeatMode = json.repeatMode
        rebuilt.sourceDescription = json.sourceDescription
        rebuilt.lastAddedTrackIndex = json.lastAddedTrackIndex
        rebuilt.station = json.station
        rebuilt.baseCount = json.baseCount
        queue = rebuilt
        // What the Swift player told on every change of the queue: Autoplay works out what
        // could come next (the suggestions under the queue), and a Guest DJ puts its picks
        // in. Stations are not told: the engine fills a station itself.
        appState?.autoplay.queueChanged()
        appState?.guestDJ.queueChanged()
    }

    // MARK: - Actions, across the bridge

    func play(
        songs: [Song],
        startingAt index: Int,
        source: String,
        shuffled: Bool = false,
        startAt seconds: Double = 0,
        station: Station? = nil
    ) {
        guard !songs.isEmpty else { return }
        let (songs, index) = PlaybackQueue.oneCopyEach(songs, startingAt: index)
        recordStart(of: songs, source: source, station: station)
        // A new queue: a Guest DJ's run ends with the one it was playing into.
        appState?.guestDJ.queueReplaced()
        playSongs(
            songsJson: jsonString(songs),
            index: Int64(index),
            source: source,
            shuffled: shuffled,
            startAt: seconds,
            stationJson: station.map(jsonString)
        )
    }

    func pause() {
        transportPause()
    }

    /// Resume: the engine's play carries on from where the queue was left. A press made
    /// here (`handingOff`) with nothing playing first asks the handoff whether the music is
    /// playing on another of the account's devices, to carry on from it, as the Swift
    /// player did; the handoff then plays here itself, from the right place.
    func play(handingOff: Bool = true) {
        if handingOff, !isPlaying, remote == nil, appState?.handoff?.claimPlay() == true {
            return
        }
        transportResume()
    }

    /// Through `play()`, so a press that starts the music asks the handoff first.
    func togglePlayPause() {
        if isPlaying || remote != nil {
            togglePlayPauseEngine()
        } else {
            play()
        }
    }

    func playNext(_ songs: [Song]) {
        guard !songs.isEmpty else { return }
        playNextSongs(songsJson: jsonString(songs))
    }

    /// Plexamp's Add to Queue: the very end.
    func append(_ songs: [Song]) {
        guard !songs.isEmpty else { return }
        appendSongs(songsJson: jsonString(songs))
    }

    /// Plexamp's Add to Up Next: after whatever was added last.
    func addToUpNext(_ songs: [Song]) {
        guard !songs.isEmpty else { return }
        addToUpNextSongs(songsJson: jsonString(songs))
    }

    func startOver() {
        startOverEngine()
    }

    func clearQueue() {
        clearQueueEngine()
    }

    /// Plexamp's quick skip: a relative seek within the track, clamped to it.
    func skip(by seconds: Double) {
        skipEngine(seconds: seconds)
    }

    /// To another track of the queue.
    func jump(toOrderIndex index: Int) {
        jumpEngine(index: Int64(index))
    }

    /// A track out of the queue.
    func removeFromQueue(orderIndex index: Int) {
        removeFromQueueEngine(index: Int64(index))
    }

    /// A track to another place in the queue.
    func moveInQueue(from source: Int, to destination: Int) {
        moveInQueueEngine(source: Int64(source), destination: Int64(destination))
    }

    /// A track to the very end of the queue.
    func moveToEnd(fromOrderIndex index: Int) {
        moveToEndEngine(index: Int64(index))
    }

    /// The "Couldn't play" strip cleared, for the trouble the engine is still showing.
    func dismissTrouble(_ trouble: PlayTrouble) {
        let step: String
        switch trouble.step {
        case .retrying: step = "retrying"
        case .skipped: step = "skipped"
        case .stopped: step = "stopped"
        }
        dismissTroubleEngine(songId: trouble.songID, title: trouble.title, step: step)
    }

    func seek(to seconds: Double) {
        seekEngine(seconds: seconds)
        // The position the lock screen shows is the place asked for; the engine's next
        // snapshot confirms it.
        publishNowPlaying(elapsed: seconds)
    }

    func setSpeed(_ value: Float) {
        setSpeedEngine(speed: value)
    }

    func toggleShuffle() {
        toggleShuffleEngine()
    }

    func cycleRepeat() {
        cycleRepeatEngine()
    }

    func next() {
        nextTrack()
    }

    func previous() {
        previousTrack()
    }

    /// The network as the phone sees it now, to the engine: its streaming settings, its
    /// cache plan and its retries follow it.
    func networkChanged() {
        let network: String
        switch appState?.reachability.network {
        case .cellular: network = "cellular"
        case .offline: network = "offline"
        default: network = "wifi"
        }
        setNetworkEngine(network)
    }

    func streamingSettingsChanged() {
        streamingSettingsChangedEngine()
    }

    func transitionSettingsChanged() {
        transitionSettingsChangedEngine()
    }

    func sourceChanged(_ songID: String) {
        sourceChangedEngine(songId: songID)
    }

    func serverWentSilent() {
        serverWentSilentEngine()
    }

    func fadeOutAndPause(over duration: Double = 6) {
        fadeOutAndPauseEngine(seconds: duration)
    }

    /// The engine restores its queue at launch; nothing to do here.
    func restore() async {}

    /// Something the press waited on, by whoever did the waiting: the handoff asking the
    /// paired devices, say.
    func notePressStep(_ step: String) {
        notePressStepEngine(step: step)
    }

    /// Let go of the music to another device.
    func release(to device: String?) {
        releaseEngine(device: device)
    }

    /// Following another device on to another place in the queue both hold: shown there,
    /// paused, at `seconds`.
    func follow(to index: Int, at seconds: Double) {
        followEngine(index: Int64(index), seconds: seconds)
    }

    /// The followed device's time, shown as this one's while it waits.
    func showFollowed(elapsed seconds: Double, playing: Bool) {
        showFollowedEngine(seconds: seconds, playing: playing)
    }

    /// No longer following: the time stands still again unless this device plays.
    func endFollowing() {
        endFollowingEngine()
    }

    /// The local queue written to disk now, not at the debounce.
    func persistNow(uploading: Bool = true) {
        persistNowEngine(uploading: uploading)
    }

    // MARK: - Adopting another device's queue

    /// Replaces the queue with one from another device, paused at its position.
    func adopt(songs: [Song], currentID: String?, positionSeconds: Double, source: String) {
        let index = currentID.flatMap { id in songs.firstIndex { $0.id == id } } ?? 0
        appState?.guestDJ.queueReplaced()
        adoptEngine(
            songsJson: jsonString(songs),
            currentId: nil,
            index: Int64(index),
            positionSeconds: positionSeconds,
            source: source,
            stationJson: nil,
            uploading: true
        )
    }

    /// Another device's queue, loaded here paused at `positionSeconds` into the track at
    /// `index`. Not `uploading` when it came from that device or the server, which have
    /// it already: this device's copy goes up once it plays.
    func adopt(
        songs: [Song],
        index: Int,
        positionSeconds: Double,
        source: String,
        station: Station? = nil,
        uploading: Bool = true
    ) {
        guard !songs.isEmpty else { return }
        appState?.guestDJ.queueReplaced()
        adoptEngine(
            songsJson: jsonString(songs),
            currentId: nil,
            index: Int64(index),
            positionSeconds: positionSeconds,
            source: source,
            stationJson: station.map(jsonString),
            uploading: uploading
        )
    }

    /// The picks a carousel offers, put in after one track.
    func insertPicks(_ songs: [Song], afterOrderIndex index: Int) {
        guard !songs.isEmpty else { return }
        insertPicksEngine(songsJson: jsonString(songs), afterOrderIndex: Int64(index))
    }

    /// The upcoming tracks a carousel's picks replaced, out of the queue.
    func removeUpcoming(ids: Set<String>) {
        guard !ids.isEmpty else { return }
        removeUpcomingEngine(ids: Array(ids))
    }

    /// Until the current track has opened, or `seconds` have gone: a handoff starts it
    /// at the other device's place only once it can start at once.
    func waitUntilOpened(atMost seconds: Double) async {
        let deadline = Date.now.addingTimeInterval(seconds)
        while isOpening, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    /// Until the track is actually sounding, or `seconds` have gone.
    func waitUntilSounding(atMost seconds: Double) async {
        let start = elapsed
        let deadline = Date.now.addingTimeInterval(seconds)
        while isPlaying, elapsed <= start + 0.05, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    // MARK: - Remote player

    /// Plays to `link` from now on. Whatever was playing here is paused and saved, to
    /// come back to with `controlLocally`.
    func control(_ link: any RemotePlayerLink) {
        guard let session = link as? RemoteSession else { return }
        if remote == nil {
            appState?.streamCache.pause()
        }
        remote = session
        resumeNotice = nil
        controlEngine(link: RemoteLinkBridge(session))
    }

    /// Plays here again, from this device's own queue as it was saved, paused.
    func controlLocally() async {
        guard remote != nil else { return }
        remote = nil
        controlLocallyEngine()
    }

    /// Shows what the remote player reports as if it were playing here. The engine keeps
    /// its copy and republishes it; this crosses the session's latest reading across.
    func mirror(_ incoming: RemoteMirror, at time: Date = .now) {
        guard remote != nil else { return }
        let state = incoming.state
        mirrorEngine(
            queueJson: jsonString(incoming.queue),
            isPlaying: state.isPlaying,
            isBuffering: state.isBuffering,
            canAddToUpNext: state.canAddToUpNext,
            duration: state.duration,
            speed: Float(state.speed),
            elapsed: incoming.elapsed(at: time)
        )
    }

    // MARK: - A video in the track's place

    /// The video takes over: the track pauses where it is, and the transport goes to
    /// `standIn` until `endVideo`. `other` is for a video that is not the song's own.
    func beginVideo(_ standIn: any VideoStandIn, showing other: Song? = nil) {
        video = standIn
        beginVideoEngine(standIn: VideoStandInBridge(standIn), showingJson: other.map(jsonString))
    }

    /// The video closed, and the track carries on where it was.
    func endVideo(resumingAt position: Double?, play: Bool) {
        video = nil
        endVideoEngine(resumingAt: position, play: play)
    }

    /// The video played to its end: the track carries on.
    func videoFinished() {
        video = nil
        videoFinishedEngine()
    }

    /// The play state, and the audio session told of every change: it latches it when an
    /// interruption begins and resumes afterwards only if it was playing. Untold, every
    /// interruption looked like one of paused music and nothing ever resumed.
    private func setPlaying(_ playing: Bool) {
        guard playing != isPlaying else { return }
        isPlaying = playing
        session.noteIsPlaying(playing)
    }

    /// A video's place mirrored in from the video engine. Each value is assigned only
    /// when it differs: this runs four times a second, and a property assigned its own
    /// value still redraws whatever reads it. The engine carries the followed place.
    func mirrorVideo(elapsed newElapsed: Double, duration length: Double, isPlaying playing: Bool, isBuffering buffering: Bool) {
        elapsed = newElapsed
        setPlaying(playing)
        isBuffering = buffering
        mirrorVideoEngine(elapsed: newElapsed, duration: length, playing: playing, buffering: buffering)
    }

    /// Each album, playlist or artist put on, for Siri to learn from: on the phone,
    /// `SiriPlayMedia.donate`, which tells Siri this app plays it.
    static var onOrigin: (@MainActor (PlayOrigin) -> Void)?

    private func recordStart(of songs: [Song], source: String, station: Station?) {
        guard let appState else { return }
        let origin = PlayOrigin.infer(
            songs: songs, source: source, station: station, playlists: appState.playlistStore.playlists
        )
        appState.recentPlays.record(origin)
        if let origin { Self.onOrigin?(origin) }
    }

    // MARK: - JSON

    /// The songs (or the station) as the engine reads them: camelCase, only `id` and
    /// `title` required on a song -- Swift's own `Codable` shapes are the same ones.
    private func jsonString<T: Encodable>(_ value: T) -> String {
        guard let data = try? JSONEncoder().encode(value) else { return "[]" }
        return String(data: data, encoding: .utf8) ?? "[]"
    }
}

/// The generated functions whose names the controller's methods also carry. From a
/// file-scope function the unqualified name resolves to the generated global, not the
/// method -- calling them from inside the class would recurse (or, with different
/// argument labels, resolve to the method and fail).
/// Module-qualified: POSIX `pause()` (unistd.h, via Foundation's Darwin module) is
/// otherwise an equally good match for the bare name.
fileprivate func transportPause() { Music.pause() }
fileprivate func setVideoModeEngine(_ on: Bool) { setVideoMode(on: on) }
fileprivate func registerPhoneHooksEngine(_ hooks: PhoneHooksBridge) { registerPhoneHooks(hooks: hooks) }
fileprivate func setSleepAtTrackEndEngine(_ mode: String, albumID: String?) { setSleepAtTrackEnd(mode: mode, albumId: albumID) }
fileprivate func registerVideoFollowerEngine(_ follower: VideoFollowerBridge) { registerVideoFollower(follower: follower) }
fileprivate func useEngineCredentials(baseUrl: String?, username: String, password: String) {
    Music.useCredentials(baseUrl: baseUrl, username: username, password: password)
}
fileprivate func transportResume() { play() }
fileprivate func togglePlayPauseEngine() { togglePlayPause() }
fileprivate func startOverEngine() { startOver() }
fileprivate func clearQueueEngine() { clearQueue() }
fileprivate func toggleShuffleEngine() { toggleShuffle() }
fileprivate func cycleRepeatEngine() { cycleRepeat() }
fileprivate func setNetworkEngine(_ network: String) { setNetwork(network: network) }
fileprivate func streamingSettingsChangedEngine() { streamingSettingsChanged() }
fileprivate func transitionSettingsChangedEngine() { transitionSettingsChanged() }
fileprivate func serverWentSilentEngine() { serverWentSilent() }
fileprivate func endFollowingEngine() { endFollowing() }
fileprivate func persistNowEngine(uploading: Bool) { persistNow(uploading: uploading) }
fileprivate func controlLocallyEngine() { controlLocally() }
fileprivate func endVideoEngine(resumingAt: Double?, play: Bool) { endVideo(resumingAt: resumingAt, play: play) }
fileprivate func videoFinishedEngine() { videoFinished() }
fileprivate func mirrorVideoEngine(elapsed: Double, duration: Double, playing: Bool, buffering: Bool) {
    mirrorVideo(elapsed: elapsed, duration: duration, playing: playing, buffering: buffering)
}
fileprivate func skipEngine(seconds: Double) { skip(seconds: seconds) }
fileprivate func jumpEngine(index: Int64) { jump(index: index) }
fileprivate func removeFromQueueEngine(index: Int64) { removeFromQueue(index: index) }
fileprivate func moveInQueueEngine(source: Int64, destination: Int64) { moveInQueue(source: source, destination: destination) }
fileprivate func moveToEndEngine(index: Int64) { moveToEnd(index: index) }
fileprivate func dismissTroubleEngine(songId: String, title: String, step: String) {
    dismissTrouble(songId: songId, title: title, step: step)
}
fileprivate func seekEngine(seconds: Double) { seek(seconds: seconds) }
fileprivate func setSpeedEngine(speed: Float) { setSpeed(speed: speed) }
fileprivate func sourceChangedEngine(songId: String) { sourceChanged(songId: songId) }
fileprivate func fadeOutAndPauseEngine(seconds: Double) { fadeOutAndPause(seconds: seconds) }
fileprivate func notePressStepEngine(step: String) { notePressStep(step: step) }
fileprivate func releaseEngine(device: String?) { release(device: device) }
fileprivate func followEngine(index: Int64, seconds: Double) { follow(index: index, seconds: seconds) }
fileprivate func showFollowedEngine(seconds: Double, playing: Bool) { showFollowed(seconds: seconds, playing: playing) }
fileprivate func adoptEngine(songsJson: String, currentId: String?, index: Int64, positionSeconds: Double, source: String, stationJson: String?, uploading: Bool) {
    adopt(songsJson: songsJson, currentId: currentId, index: index, positionSeconds: positionSeconds, source: source, stationJson: stationJson, uploading: uploading)
}
fileprivate func controlEngine(link: RemoteLinkBridge) { control(link: link) }
fileprivate func mirrorEngine(queueJson: String, isPlaying: Bool, isBuffering: Bool, canAddToUpNext: Bool, duration: Double, speed: Float, elapsed: Double) {
    mirror(queueJson: queueJson, isPlaying: isPlaying, isBuffering: isBuffering, canAddToUpNext: canAddToUpNext, duration: duration, speed: speed, elapsed: elapsed)
}
fileprivate func beginVideoEngine(standIn: VideoStandInBridge, showingJson: String?) {
    beginVideo(standIn: standIn, showingJson: showingJson)
}
fileprivate func insertPicksEngine(songsJson: String, afterOrderIndex: Int64) {
    insertPicks(songsJson: songsJson, afterOrderIndex: afterOrderIndex)
}
fileprivate func removeUpcomingEngine(ids: [String]) { removeUpcoming(ids: ids) }

/// The listener the engine calls, on its own thread: it only carries the JSON to the
/// controller's main-actor hop. `AnyObject, Sendable` is the generated protocol's shape;
/// the handler itself is not `@Sendable` -- it captures the controller weakly, and the
/// hop inside it is what crosses the threads.
/// What the engine hands this app to keep: its log lines, and the plays and skips it
/// counts. History, skips and the log stay this app's, as they were with the Swift player.
private final class PhoneHooksBridge: PhoneHooks, @unchecked Sendable {
    private weak var appState: AppState?

    init(_ appState: AppState) {
        self.appState = appState
    }

    func log(area: String, message: String) {
        Task { await Diagnostics.shared.record(area, message) }
    }

    func played(songJson: String, atUnix: Double) {
        guard let song = Self.song(songJson) else { return }
        Task { @MainActor [weak appState] in
            guard let appState else { return }
            // As the Swift player did on a counted play: today's mixes grow, then the play.
            appState.mixes.topUpWhileListening(appState: appState, scope: appState.scope.mixScope)
            appState.history.record(song, at: Date(timeIntervalSince1970: atUnix))
        }
    }

    func skipped(songJson: String, position: Double) {
        guard let song = Self.song(songJson) else { return }
        Task { @MainActor [weak appState] in appState?.skips.record(song, at: position) }
    }

    func sleepStopped() {
        Task { @MainActor [weak appState] in appState?.sleepTimer.trackModeDone() }
    }

    /// The end of the queue, coming or come: Autoplay's songs, the ones Up Next shows, for
    /// the engine to add. Asked on one of the engine's worker threads and waited for there.
    func autoplaySongs() -> String {
        // The songs are worked out on the main thread: waiting on it would never end.
        guard !Thread.isMainThread else { return "[]" }
        let answer = AutoplayAnswer()
        let done = DispatchSemaphore(value: 0)
        Task { @MainActor [weak appState] in
            defer { done.signal() }
            guard let appState else { return }
            let songs = await appState.autoplay.songsForEnd()
            answer.json = (try? JSONEncoder().encode(songs)).flatMap { String(data: $0, encoding: .utf8) } ?? "[]"
        }
        // Its options ask the server: one that never answers does not hold the end for ever.
        guard done.wait(timeout: .now() + 30) == .success else {
            Task { await Diagnostics.shared.record("autoplay", "no answer from Autoplay in 30 s: nothing added") }
            return "[]"
        }
        return answer.json
    }

    private static func song(_ json: String) -> Song? {
        json.data(using: .utf8).flatMap { try? JSONDecoder().decode(Song.self, from: $0) }
    }
}

/// Autoplay's answer, written on the main actor and read once the wait for it is over.
private final class AutoplayAnswer: @unchecked Sendable {
    var json = "[]"
}

/// The engine's word that the song changed, or that play was pressed with Video chosen,
/// handed to the video service on the main actor.
private final class VideoFollowerBridge: VideoFollower, @unchecked Sendable {
    private weak var appState: AppState?

    init(_ appState: AppState) {
        self.appState = appState
    }

    func follow(songJson: String?, at: Double, playing: Bool, changed: Bool) {
        let song = songJson.flatMap { $0.data(using: .utf8) }.flatMap { try? JSONDecoder().decode(Song.self, from: $0) }
        Task { @MainActor [weak appState] in
            guard let video = appState?.video else { return }
            if changed {
                video.followTrack(song, playing: playing)
            } else if let song {
                video.takeOverPlay(song, at: at)
            }
        }
    }

    func wentRemote() {
        Task { @MainActor [weak appState] in appState?.video.playerWentRemote() }
    }
}

private final class SnapshotPump: PlaybackListener, @unchecked Sendable {
    private let handler: (String) -> Void

    init(_ handler: @escaping (String) -> Void) {
        self.handler = handler
    }

    func onPlayback(snapshotJson: String) {
        handler(snapshotJson)
    }
}

/// The engine's video stand-in, across the bridge: the engine calls these on its own
/// thread, and the video service lives on the main actor -- each one hops there.
private final class VideoStandInBridge: VideoStandInLink, @unchecked Sendable {
    private weak var standIn: (any VideoStandIn)?

    init(_ standIn: any VideoStandIn) {
        self.standIn = standIn
    }

    func play() {
        Task { @MainActor in standIn?.play() }
    }

    func pause() {
        Task { @MainActor in standIn?.pause() }
    }

    func seek(seconds: Double) {
        Task { @MainActor in standIn?.seek(to: seconds) }
    }
}

/// The engine's link to this device's session: the engine sends on its own thread, and
/// the session lives on the main actor -- each command hops there as the wire JSON.
private final class RemoteLinkBridge: RemoteLink, @unchecked Sendable {
    private weak var session: RemoteSession?

    init(_ session: RemoteSession) {
        self.session = session
    }

    func send(commandJson: String) {
        Task { @MainActor in
            guard let data = commandJson.data(using: .utf8),
                  let command = try? JSONDecoder().decode(RemoteCommand.self, from: data)
            else { return }
            session?.send(command)
        }
    }
}

/// The engine's typed view of the phone's defaults: each value crosses as JSON,
/// `{"v": <value>}`. A Codable `Data` -- how the Swift apps kept structs in defaults --
/// crosses as its UTF-8 text inside a JSON string, so the engine's reads still see the
/// bytes it expects; a value the engine cannot represent removes the key.
private final class UserDefaultsSettingsBridge: SettingsBridge, @unchecked Sendable {
    private let defaults: UserDefaults

    init(_ defaults: UserDefaults) {
        self.defaults = defaults
    }

    func get(key: String) -> String? {
        guard let object = defaults.object(forKey: key) else { return nil }
        let wrapped: Any
        if let data = object as? Data, let text = String(data: data, encoding: .utf8) {
            wrapped = ["v": text]
        } else if JSONSerialization.isValidJSONObject([object]) {
            wrapped = ["v": object]
        } else {
            return nil
        }
        guard let json = try? JSONSerialization.data(withJSONObject: wrapped),
              let text = String(data: json, encoding: .utf8)
        else { return nil }
        return text
    }

    func set(key: String, value: String?) {
        guard let value, let data = value.data(using: .utf8),
              let wrapped = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let inner = wrapped["v"]
        else {
            defaults.removeObject(forKey: key)
            return
        }
        defaults.set(inner, forKey: key)
    }

    func keys() -> [String] {
        Array(defaults.dictionaryRepresentation().keys)
    }
}
