import Foundation
import Observation

/// The engine is the only source of truth, and its dedup the only dedup. Snapshots arrive on its
/// thread and hop to the main actor before touching an observable.
@MainActor
@Observable
final class RustPlaybackController {
    private(set) var queue = PlaybackQueue()
    @ObservationIgnored private var mirroredList: UUID?
    private(set) var isPlaying = false
    private(set) var isBuffering = false
    private(set) var isTimeMoving = false
    private(set) var elapsed: Double = 0 {
        didSet { elapsedChangedAt = .now }
    }
    @ObservationIgnored private var elapsedChangedAt = Date.distantPast
    private(set) var speed: Float = 1
    private(set) var duration: Double = 0

    /// At this moment, not at the last tick: a line of lyrics timed by a tap was up to a quarter second early.
    var elapsedNow: Double {
        guard isPlaying && !isBuffering else { return elapsed }
        let since = min(max(0, Date.now.timeIntervalSince(elapsedChangedAt)), 0.5)
        return elapsed + since * Double(speed)
    }

    private(set) var currentSong: Song?
    private(set) var hasQueue = false
    private(set) var canAddToUpNext = false
    private(set) var canGoNext = false
    private(set) var unreachableSongID: String?

    var resumeNotice: ResumeNotice?

    struct ResumeNotice: Equatable, Sendable {
        let songID: String
        let seconds: Double
    }

    private(set) var playTrouble: PlayTrouble? {
        didSet { if let playTrouble { Task { await Diagnostics.shared.record("playback", "shown: wouldn't play \(playTrouble.songID), \(playTrouble.step)") } } }
    }

    struct PlayTrouble: Equatable, Sendable {
        enum Step: Equatable, Sendable {
            case retrying
            case skipped
            case stopped
        }
        let songID: String
        let title: String
        let step: Step

        func line(current: String?) -> String? {
            switch step {
            case .retrying: songID == current ? "Couldn't play this song, trying again…" : nil
            case .skipped: "Skipped “\(title)”: it wouldn't play"
            case .stopped: "Couldn't play the last \(RustPlaybackController.unplayableLimit) songs"
            }
        }
    }

    nonisolated static let unplayableLimit = 3

    private let nowPlaying = NowPlayingCenter()

    private(set) var playGeneration = 0
    private(set) var isSelfExtending = false
    private(set) var isStreaming = false
    private(set) var isOpening = false
    private(set) var isMixing = false
    private(set) var lastSavedAt: Date?

    private(set) var remote: (any RemotePlayerLink)? {
        didSet { tellSessionWhatPlaysHere() }
    }

    @ObservationIgnored private(set) var video: (any VideoStandIn)?

    /// Moving between two songs being compared is not a verdict on either.
    @ObservationIgnored var isComparing = false {
        didSet { setComparing(playing: isComparing) }
    }

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var lastQueueVersion: UInt64 = 0
    @ObservationIgnored private var toldVideoMode: Bool?
    @ObservationIgnored private var attached = false

    @ObservationIgnored let session = AudioSessionCoordinator()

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
        let isMixing: Bool
        let lastSavedAt: Double?
    }

    private struct TroubleJSON: Decodable {
        let songID: String
        let title: String
        let step: String
    }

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

    func attach(appState: AppState) {
        guard !attached else { return }
        attached = true
        self.appState = appState
        session.configure()
        // A computer being played to is not affected: pausing it from here never resumed it.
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
        nowPlaying.onPlay = { [weak self] in self?.play() }
        nowPlaying.onPause = { [weak self] in self?.pause() }
        nowPlaying.onToggle = { [weak self] in self?.togglePlayPause() }
        nowPlaying.onNext = { [weak self] in self?.next() }
        nowPlaying.onPrevious = { [weak self] in self?.previous() }
        nowPlaying.onSeek = { [weak self] time in self?.seek(to: time) }
        // Before the engine starts: its log lines go to this app's log, and its plays to this app's history.
        registerPhoneHooksEngine(PhoneHooksBridge(appState))
        // The engine saves the queue under this name, and without it called the phone "Desktop".
        if UserDefaults.standard.string(forKey: "remote.name")?.isEmpty ?? true {
            UserDefaults.standard.set(RemoteControlServer.shared.name, forKey: "remote.name")
        }
        appState.sleepTimer.onModeChange = { mode in
            switch mode {
            case .endOfTrack: setSleepAtTrackEndEngine("track", albumID: nil)
            case let .endOfAlbum(albumID): setSleepAtTrackEndEngine("album", albumID: albumID)
            case .off, .at: setSleepAtTrackEndEngine("off", albumID: nil)
            }
        }
        // First: the queue restored as the engine starts needs it for its stream address.
        useCredentials(appState.credentials ?? Keychain.loadCredentials())
        startEngine(
            dataDir: Paths.root.path,
            cacheDir: Paths.caches.path,
            settings: UserDefaultsSettingsBridge(.standard)
        )
        ServerRoute.shared.onChange { serverAddressChanged() }
        let pump = SnapshotPump { [weak self] json in
            Task { @MainActor in self?.apply(json) }
        }
        registerPlaybackListener(listener: pump)
        registerVideoFollowerEngine(VideoFollowerBridge(appState))
        videoModeChanged()
        networkChanged()
    }

    func useCredentials(_ credentials: SubsonicClient.Credentials?) {
        useEngineCredentials(
            baseUrl: credentials?.baseURL.absoluteString,
            username: credentials?.username ?? "",
            password: credentials?.password ?? ""
        )
    }

    func videoModeChanged() {
        guard let video = appState?.video else { return }
        let mode = video.isVideoMode
        guard mode != toldVideoMode else { return }
        toldVideoMode = mode
        setVideoModeEngine(mode)
    }

    func appBecameActive() {
        session.resumeIfInterruptionWentUnreported()
    }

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
        if isMixing != snapshot.isMixing { isMixing = snapshot.isMixing }
        lastSavedAt = snapshot.lastSavedAt.map { Date(timeIntervalSince1970: $0) }
        if snapshot.queueVersion != lastQueueVersion {
            lastQueueVersion = snapshot.queueVersion
            refreshQueue()
        }
        videoModeChanged()
        // A position that jumps back is a restart, which the system's extrapolation would miss.
        if currentSong?.id != wasSongID || isPlaying != wasPlaying || (wasPlaying && elapsed + 2 < wasElapsed) {
            publishNowPlaying()
        }
        if currentSong?.id != wasSongID, currentSong != nil {
            appState?.mostPlayed.advance()
        }
        appState?.video.followElsewhere()
    }

    /// The position only at these moments: the system extrapolates between them, and a publish on every
    /// tick makes its scrubber stutter.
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
        // A fetch that started for the previous track must not land on this one.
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
        guard let read = readQueue(known: queue.listID.uuidString) else { return }
        if let list = read.listJson, let json = try? JSONDecoder().decode(QueueJSON.self, from: Data(list.utf8)) {
            queue = rebuilt(from: json, listID: UUID(uuidString: read.listId))
        } else {
            queue.position = Int(read.position)
            queue.repeatMode = RepeatMode(rawValue: read.repeatMode) ?? .off
        }
        // Stations are not told: the engine fills a station itself.
        appState?.autoplay.queueChanged()
        appState?.guestDJ.queueChanged()
    }

    private func rebuilt(from json: QueueJSON, listID: UUID?) -> PlaybackQueue {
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
        // The engine's id, which is the same whenever the songs are: other devices tell by it whether they
        // have this queue already.
        if let listID { rebuilt.listID = listID }
        return rebuilt
    }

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

    func play(handingOff: Bool = true) {
        if handingOff, !isPlaying, remote == nil, appState?.handoff?.claimPlay() == true {
            return
        }
        transportResume()
    }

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

    func append(_ songs: [Song]) {
        guard !songs.isEmpty else { return }
        appendSongs(songsJson: jsonString(songs))
    }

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

    func skip(by seconds: Double) {
        skipEngine(seconds: seconds)
    }

    func jump(toOrderIndex index: Int) {
        jumpEngine(index: Int64(index))
    }

    func removeFromQueue(orderIndex index: Int) {
        removeFromQueueEngine(index: Int64(index))
    }

    func moveInQueue(from source: Int, to destination: Int) {
        moveInQueueEngine(source: Int64(source), destination: Int64(destination))
    }

    func moveToEnd(fromOrderIndex index: Int) {
        moveToEndEngine(index: Int64(index))
    }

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

    func sourceChanged(_ songID: String) {
        sourceChangedEngine(songId: songID)
    }

    func serverWentSilent() {
        serverWentSilentEngine()
    }

    func serverMayBeBack() {
        serverMayBeBackEngine()
    }

    func fadeOutAndPause(over duration: Double = 6) {
        fadeOutAndPauseEngine(seconds: duration)
    }

    func restore() async {}

    func notePressStep(_ step: String) {
        notePressStepEngine(step: step)
    }

    func release(to device: String?) {
        releaseEngine(device: device)
    }

    func follow(to index: Int, at seconds: Double) {
        followEngine(index: Int64(index), seconds: seconds)
    }

    func showFollowed(elapsed seconds: Double, playing: Bool) {
        showFollowedEngine(seconds: seconds, playing: playing)
    }

    func endFollowing() {
        endFollowingEngine()
    }

    func persistNow(uploading: Bool = true) {
        persistNowEngine(uploading: uploading)
    }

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

    /// Not `uploading` when the queue came from another device or the server, which have it already.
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

    func insertPicks(_ songs: [Song], afterOrderIndex index: Int) {
        guard !songs.isEmpty else { return }
        insertPicksEngine(songsJson: jsonString(songs), afterOrderIndex: Int64(index))
    }

    func removeUpcoming(ids: Set<String>) {
        guard !ids.isEmpty else { return }
        removeUpcomingEngine(ids: Array(ids))
    }

    /// The engine takes a queue over on its own thread: until it has, `queue` is the one from before.
    func waitUntilHolding(count: Int, songID: String, atMost seconds: Double) async {
        let deadline = Date.now.addingTimeInterval(seconds)
        while queue.order.count != count || queue.current?.id != songID, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    func waitUntilOpened(atMost seconds: Double) async {
        let deadline = Date.now.addingTimeInterval(seconds)
        while isOpening, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    func waitUntilSounding(atMost seconds: Double) async {
        let start = elapsed
        let deadline = Date.now.addingTimeInterval(seconds)
        while isPlaying, elapsed <= start + 0.05, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    func control(_ link: any RemotePlayerLink) {
        guard let session = link as? RemoteSession else { return }
        if remote == nil {
            appState?.streamCache.pause()
        }
        remote = session
        mirroredList = nil
        resumeNotice = nil
        controlEngine(link: RemoteLinkBridge(session))
    }

    func controlLocally() async {
        guard remote != nil else { return }
        remote = nil
        controlLocallyEngine()
    }

    func mirror(_ incoming: RemoteMirror, at time: Date = .now) {
        guard remote != nil else { return }
        let state = incoming.state
        let isNew = incoming.queue.listID != mirroredList
        mirroredList = incoming.queue.listID
        mirrorEngine(
            newListJson: isNew ? jsonString(incoming.queue) : nil,
            state: MirroredState(
                position: Int64(incoming.queue.position),
                repeatMode: incoming.queue.repeatMode.rawValue,
                isPlaying: state.isPlaying,
                isBuffering: state.isBuffering,
                canAddToUpNext: state.canAddToUpNext,
                duration: state.duration,
                speed: Float(state.speed),
                elapsed: incoming.elapsed(at: time)
            )
        )
    }

    func beginVideo(_ standIn: any VideoStandIn, showing other: Song? = nil) {
        video = standIn
        beginVideoEngine(standIn: VideoStandInBridge(standIn), showingJson: other.map(jsonString))
    }

    func endVideo(resumingAt position: Double?, play: Bool) {
        video = nil
        endVideoEngine(resumingAt: position, play: play)
    }

    func videoFinished() {
        video = nil
        videoFinishedEngine()
    }

    private func setPlaying(_ playing: Bool) {
        guard playing != isPlaying else { return }
        isPlaying = playing
        tellSessionWhatPlaysHere()
    }

    /// The audio session resumes after an interruption only what it was told was playing.
    private func tellSessionWhatPlaysHere() {
        let playsHere = isPlaying && remote == nil
        if playsHere != session.toldPlaying { session.noteIsPlaying(playsHere) }
    }

    /// Assigned only when it differs: this runs four times a second, and a property assigned its own value
    /// still redraws whatever reads it.
    func mirrorVideo(elapsed newElapsed: Double, duration length: Double, isPlaying playing: Bool, isBuffering buffering: Bool) {
        elapsed = newElapsed
        setPlaying(playing)
        isBuffering = buffering
        mirrorVideoEngine(elapsed: newElapsed, duration: length, playing: playing, buffering: buffering)
    }

    static var onOrigin: (@MainActor (PlayOrigin) -> Void)?

    private func recordStart(of songs: [Song], source: String, station: Station?) {
        guard let appState else { return }
        let origin = PlayOrigin.infer(
            songs: songs, source: source, station: station, playlists: appState.playlistStore.playlists
        )
        appState.recentPlays.record(origin)
        if let origin { Self.onOrigin?(origin) }
    }

    private func jsonString<T: Encodable>(_ value: T) -> String {
        guard let data = try? JSONEncoder().encode(value) else { return "[]" }
        return String(data: data, encoding: .utf8) ?? "[]"
    }
}
