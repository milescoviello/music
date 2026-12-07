import Foundation
import Observation
#if canImport(UIKit)
import AVFoundation
import MediaPlayer
import UIKit
#endif

/// Everything the UI talks to for playback.
///
/// Owns the queue, the play tracker, the lock screen and persistence, and makes the
/// decisions about sound — which chain a track gets, whether a transition fades. It does
/// **not** produce the sound: that is `QueuePlayerOutput`, which executes those decisions.
///
/// `@MainActor` rather than an actor: `AVQueuePlayer`, `MPNowPlayingInfoCenter` and
/// `UIImage` are all main-thread-affine and
/// non-`Sendable`, so actor isolation would mean an unsafe opt-out plus a hop on every
/// remote command and time tick.
@MainActor
@Observable
final class PlaybackController {
    // MARK: - Observable state

    private(set) var queue = PlaybackQueue() {
        didSet { queueDidChange() }
    }
    private(set) var isPlaying = false
    private(set) var isBuffering = false
    /// Seconds. Read by the in-app scrubber at 4 Hz.
    private(set) var elapsed: Double = 0 {
        didSet { elapsedChangedAt = .now }
    }
    /// When `elapsed` last moved, for `elapsedNow`.
    @ObservationIgnored private var elapsedChangedAt = Date.distantPast

    /// Seconds into the track at this moment, not at the last tick: `elapsed` moves four
    /// times a second, and a line of lyrics timed by a tap from it was up to a quarter of
    /// a second early. Carried on from the last tick at the playing speed, never further
    /// than one tick could have been missed by.
    var elapsedNow: Double {
        // Following another device as it plays, the time moves on between its updates too,
        // so lyrics sung word by word do not step.
        guard (isPlaying && !isBuffering) || showsFollowedPlaying else { return elapsed }
        let since = min(max(0, Date.now.timeIntervalSince(elapsedChangedAt)), 0.5)
        return elapsed + since * Double(speed)
    }
    /// Set when playback started somewhere other than the beginning because a resume
    /// position was known. Drives the "Resumed from 42:10 · Start over" strip, which is
    /// the whole difference between a helpful resume and a baffling one.
    var resumeNotice: ResumeNotice?

    struct ResumeNotice: Equatable, Sendable {
        let songID: String
        let seconds: Double
    }
    /// The track that could not be fetched because the server did not answer, until it
    /// plays. Drives the "Can't reach the server · Try Again" strip.
    private(set) var unreachableSongID: String?
    /// A song that would not play though the server answered, and what was done about it
    /// (`handleCouldNotOpen`). Drives the player's "Couldn't play" strip.
    private(set) var playTrouble: PlayTrouble? {
        // What was shown, in the log.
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

        /// What the player's strip says, both apps' alike; nil when it is not for the song
        /// playing now.
        func line(current: String?) -> String? {
            switch step {
            case .retrying: songID == current ? "Couldn't play this song, trying again…" : nil
            case .skipped: "Skipped “\(title)”: it wouldn't play"
            case .stopped: "Couldn't play the last \(PlaybackController.unplayableLimit) songs"
            }
        }
    }

    /// The strip has been read: a skip's notice goes after a few seconds.
    /// Every command in the log (`[controls]`), from the screen, the lock screen, a remote,
    /// Siri or a shortcut alike: "log everything" (12-04). What comes of it (a track
    /// starting, a skip, a seek) has its own lines.
    private func logCommand(_ what: String) {
        let remote = remote == nil ? "" : " (to the device being controlled)"
        Task { await Diagnostics.shared.record("controls", what + remote) }
    }

    func dismissTrouble(_ trouble: PlayTrouble) {
        if playTrouble == trouble { playTrouble = nil }
    }
    private(set) var duration: Double = 0

    // What most views want from the queue, each kept apart from it and assigned only
    // when it changes. Read through `queue`, every Guest DJ pick, Autoplay or station
    // top-up and Play Next redrew everything that only wanted to know what is playing:
    // every song row on screen (to tint the current one), every album card's menu, the
    // mini player, the player itself, and every list's bottom clearance.

    /// The track playing.
    private(set) var currentSong: Song?
    private(set) var hasQueue = false
    /// Whether Add to Up Next is on offer: something added is still to come.
    private(set) var canAddToUpNext = false

    /// Another device this one is playing to: Plexamp's remote player. While there is one,
    /// the commands below go to it rather than to this device's output, and the state above
    /// is what it reports (`mirror`), so every screen that shows or drives playback shows
    /// and drives it unchanged. This device's own queue waits on disk meanwhile.
    private(set) var remote: (any RemotePlayerLink)?

    /// A music video playing in the track's place: the player's Song | Video switch (see
    /// `VideoService`). While there is one, play, pause and seek go to it -- from the
    /// player, the lock screen and headphones alike -- and `elapsed`, `duration` and
    /// `isPlaying` are its, so every screen shows and drives the video unchanged. The track
    /// waits paused underneath; next, previous and the queue work as they always do, and
    /// the video service follows them to the next song's video.
    private(set) var video: (any VideoStandIn)?
    /// What the lock screen shows while a video that is not the song's own is watched (a
    /// search result). Its time is not the song's: it is neither counted nor saved.
    private(set) var videoSong: Song?

    private func queueDidChange() {
        let current = queue.current
        let songChanged = current?.id != currentSong?.id
        if let current, songChanged, !isFollowingMove { announce(current) }
        if current != currentSong { currentSong = current }
        // Before the output is rebuilt for it, so a video standing in is still in place
        // and the new track is never heard before its own video takes over.
        if songChanged, remote == nil, !isFollowingMove { appState?.video.trackChanged() }
        if hasQueue == queue.isEmpty { hasQueue = !queue.isEmpty }
        let canAdd = queue.canAddToUpNext
        if canAdd != canAddToUpNext { canAddToUpNext = canAdd }
    }

    // MARK: - Dependencies

    /// The platform's player in the app; a recording stand-in in the tests, which is the
    /// only reason this is a protocol here rather than `QueuePlayerOutput` itself.
    private let output: any AudioOutput

    private let session = AudioSessionCoordinator()
    private let nowPlaying = NowPlayingCenter()
    /// Where the queue is kept between launches: the app's own folder, or a throwaway one
    /// for the tests, which run inside the app and were writing their made-up queues over
    /// the one it restores at launch.
    private let store: PlaybackQueueStore
    private let tracker = PlayTracker()
    private weak var appState: AppState?

    private var saveTask: Task<Void, Never>?
    /// The visualiser's PCM ring, handed to the output before anything plays.
    private var spectrumSink: AudioSampleBuffer?
    /// When the local queue was last written to disk, so `QueueSync` can tell whether a
    /// remote queue is genuinely newer.
    private(set) var lastSavedAt: Date?

    /// Set once Autoplay has been asked to extend the queue for the track ending now, so
    /// the 4 Hz tick asks once rather than every quarter second.
    private var autoplayRequested = false
    /// The song just put on, while it is coming over the network and has yet to make a
    /// sound. Until it does, the cache fetches nothing: see `planCache`.
    private var openingSongID: String?

    /// Current + 2 upcoming. Preloading the next item is what makes the boundary
    /// gapless; inserting a 292-track playlist would be a connection stampede.
    private let windowSize = 3

    /// The next try at a track the server did not answer for, and how many have been made.
    private var retryTask: Task<Void, Never>?
    private var retryAttempt = 0

    /// When a track was last moved to by hand -- a skip, a step back, a jump, a list
    /// started -- so a skip that follows within moments counts as passing it, not as a
    /// verdict on it.
    @ObservationIgnored private var lastMoveByHand: Date?

    /// How long a track may take to open before it is asked for again, and how often it
    /// has been for the track now playing.
    private static let openPatience: TimeInterval = 12
    @ObservationIgnored private var openWatch: Task<Void, Never>?
    @ObservationIgnored private var reopened: (songID: String, count: Int)?

    /// The song asked for again after it would not open, so a second failure goes past it.
    @ObservationIgnored private var retriedOpen: String?
    /// Songs in a row that would not play; at `unplayableLimit` it stops.
    @ObservationIgnored private var unplayableInARow = 0
    nonisolated static let unplayableLimit = 3
    /// Songs that would not open while they waited their turn: the phone's player loads the
    /// next ones ahead.
    @ObservationIgnored private var failedAhead: Set<String> = []

    // MARK: - The log

    /// Where each track was found when the output asked, for the log: a stream that
    /// stalls and a cached file that won't play are different bugs.
    @ObservationIgnored private var sources: [String: String] = [:]
    /// A track that has started but whose source the output has not asked for yet.
    @ObservationIgnored private var unannouncedSongID: String?
    @ObservationIgnored private var bufferingSince: Date?
    /// The track that started waiting, and where: the wait is its, even if it ends
    /// because another track was picked.
    @ObservationIgnored private var bufferingSong: (id: String, title: String, at: Double)?
    /// The output's reason, the latest it gave while the wait lasted.
    @ObservationIgnored private var bufferingReason: String?

    // MARK: - How long a press takes

    /// A press of a playback control, until what it asked for is heard: how long, and what
    /// it went through. Logged for every one -- "play takes a second or two" could not be
    /// looked into from a log that named only waits of three seconds and more.
    private struct Press {
        let what: String
        let at: Date
        var steps: [String] = []
        /// When the output was told to play: what came before it was this app's own work
        /// and waits, what came after the player's.
        var toldToPlay: TimeInterval?
    }
    @ObservationIgnored private var press: Press?

    /// A newer press replaces one still waiting: it is the one that is heard.
    private func pressed(_ what: String) {
        press = Press(what: what, at: .now)
    }

    /// Something the press waited on, by whoever did the waiting: the handoff asking the
    /// paired devices, say.
    func notePressStep(_ step: String) {
        press?.steps.append(step)
    }

    /// The music moving after a press: the line for it, and the press done with.
    private func pressHeard() {
        guard let press else { return }
        self.press = nil
        let took = Date.now.timeIntervalSince(press.at)
        var parts: [String] = []
        if let song = currentSong {
            parts.append("“\(song.title)” (\(song.id))")
            if let source = sources[song.id] { parts.append(source) }
        }
        parts.append(output.reusedWaiting ? "already loaded" : "loaded anew")
        if let told = press.toldToPlay { parts.append("told to play at \(String(format: "%.2f", told))s") }
        parts += press.steps
        // Where a slow one's time went, inside the player: 9 of 13 slow starts in a week came
        // in bursts of skips, which this line could not see into.
        if took >= 1, let report = output.startReport { parts.append(report) }
        let line = "\(press.what) → sound in \(String(format: "%.2f", took))s: \(parts.joined(separator: ", "))"
        Task { await Diagnostics.shared.record("latency", line) }
    }

    /// The log's line for a track starting: which, and from where. The source is known
    /// once the output has asked where the track is, which can be just after.
    private func announce(_ song: Song) {
        guard remote == nil else { return }
        if let source = sources[song.id] {
            logStart(song, from: source)
        } else {
            unannouncedSongID = song.id
        }
    }

    /// Whether what is playing is coming over the network right now, rather than from a
    /// file here. The most-played downloads wait for it, so as never to compete with it.
    var isStreaming: Bool {
        guard isPlaying, let song = currentSong, let source = sources[song.id] else { return false }
        return source.hasPrefix("a stream")
    }

    private func logStart(_ song: Song, from source: String) {
        unannouncedSongID = nil
        appState?.mostPlayed.advance()
        let line = "“\(song.title)” (\(song.id)) from \(source)"
        Task { await Diagnostics.shared.record("playback", line) }
    }

    private func located(_ song: Song, from source: String, _ location: MediaLocation) -> MediaLocation {
        if sources.count > 100 { sources.removeAll() }
        sources[song.id] = source
        if unannouncedSongID == song.id { logStart(song, from: source) }
        return location
    }

    /// A wait for data that lasted: the start of a track buffers briefly as a matter of
    /// course, so only one of more than two seconds is worth a line.
    ///
    /// The line names the track that started waiting, not whichever is current when the
    /// wait ends: a track that never played and was skipped used to hand its wait to the
    /// next one, so a track that played at once was logged as having waited 30 s.
    private func bufferingChanged() {
        if isBuffering {
            bufferingSince = .now
            bufferingSong = currentSong.map { (id: $0.id, title: $0.title, at: elapsed) }
            bufferingReason = output.waitingReason
            return
        }
        guard let since = bufferingSince else { return }
        bufferingSince = nil
        let waited = Date.now.timeIntervalSince(since)
        let reason = bufferingReason
        bufferingReason = nil
        guard waited > 2, let song = bufferingSong else { return }
        bufferingSong = nil
        var line = "“\(song.title)” (\(song.id)) waited \(Diagnostics.duration(waited)) for data at \(LogReport.clock(song.at))"
        if let reason { line += ", \(reason)" }
        if currentSong?.id != song.id { line += ", until another track was picked" }
        Task { await Diagnostics.shared.record("playback", line) }
    }
    /// Seconds before each try: a blip — a server restarting, Wi-Fi rejoining — is ridden
    /// out in a few minutes; an outage is left paused rather than resumed an hour later.
    private static let retryDelays: [Double] = [5, 15, 30, 60, 120]

    init(
        output: any AudioOutput = QueuePlayerOutput(),
        store: PlaybackQueueStore = PlaybackQueueStore(directory: Paths.root, legacyURL: Paths.queue)
    ) {
        self.output = output
        self.store = store
        session.configure()

        // About this device's own sound: headphones pulled out, a call. A computer being
        // played to is not affected, and pausing it from here also never resumed it.
        session.onPause = { [weak self] in
            guard let self, remote == nil else { return }
            pause()
        }
        session.onResume = { [weak self] in
            guard let self, remote == nil else { return }
            play(handingOff: false)
        }

        nowPlaying.onPlay = { [weak self] in self?.play() }
        nowPlaying.onPause = { [weak self] in self?.pause() }
        nowPlaying.onToggle = { [weak self] in self?.togglePlayPause() }
        nowPlaying.onNext = { [weak self] in self?.next() }
        nowPlaying.onPrevious = { [weak self] in self?.previous() }
        nowPlaying.onSeek = { [weak self] time in self?.seek(to: time) }

        // Fire-and-forget both ways. A lost "now playing" is cosmetic, and a lost
        // play count is what the durable outbox exists to prevent later; neither is
        // worth blocking or failing playback over.
        tracker.onNowPlaying = { [weak self] event in
            self?.report(event, submission: false)
        }
        tracker.onPlayCounted = { [weak self] event in
            self?.report(event, submission: true)
        }

        output.onAdvanced = { [weak self] songID in
            self?.handleAdvanced(to: songID)
        }
        output.onUnreachable = { [weak self] songID in
            self?.handleUnreachable(songID: songID)
        }
        output.onFailedMidTrack = { [weak self] songID, position in
            self?.handleFailedMidTrack(songID: songID, at: position)
        }
        output.onCouldNotOpen = { [weak self] songID, movedOn in
            self?.handleCouldNotOpen(songID: songID, movedOn: movedOn)
        }
        // Either can come first, and the output's once for each track in the window.
        session.onMediaServicesReset = { [weak self] in
            self?.mediaServicesWereReset(bySystem: true)
        }
        output.onMediaServicesReset = { [weak self] in
            self?.session.setUpAgain()
            self?.mediaServicesWereReset(bySystem: false)
        }
        output.onTick = { [weak self] elapsed, isMoving in
            self?.tick(elapsed: elapsed, isMoving: isMoving)
        }
    }

    func attach(appState: AppState) {
        self.appState = appState
        // Each pair of headphones its own equaliser, from the output in use at launch on.
        session.onOutputChange = { [weak appState] device in
            appState?.audio.outputChanged(to: device)
        }
        session.reportOutput()

        output.locate = { [weak self] song in self?.locate(song) }
        // A chain per track: its own ReplayGain, the shared EQ and limiter.
        let dsp = appState.audio.dsp
        output.makeChain = { song in DSPChain(replayGain: song.replayGain, settings: dsp) }
        output.transition = { [weak self] from, to in
            self?.transitionOverlap(from: from, to: to)
        }
        output.beatMatch = { [weak self] from, to, overlap in
            self?.beatMatch(from: from, to: to, overlap: overlap)
        }

        // A mix that is playing keeps growing, so the queue never runs out mid-listen.
        appState.mixes.onExtended = { [weak self] mix, added in
            guard let self, remote == nil, queue.sourceDescription == mix.title, !added.isEmpty else { return }
            append(added)
        }

        // The sample feed goes in **now**, before anything plays, rather than when the
        // visualiser first opens: every item's tap is built with it, so opening the
        // visualiser is never a change to a running audio graph, which is audible. The
        // cost of feeding it unseen is one `memcpy` per buffer; the FFT only runs while
        // a visualiser is on screen.
        spectrumSink = appState.spectrumBuffer
        output.setSpectrumSink(spectrumSink)

        // A cached file replaces the stream for any item that has not started, and is
        // measured so the fades either side of it stop being guesses -- if it is about to
        // play. Cache-ahead fetches up to fifteen tracks, and decoding every one of them in
        // full as it landed kept the CPU busy for minutes after a queue started; the rest
        // are measured when they reach the window.
        appState.streamCache.onCached = { [weak self] songID, _ in
            guard let self else { return }
            if let song = currentWindow.first(where: { $0.id == songID }) {
                measureLocal([song])
            }
            output.sourceChanged(for: songID)
        }
        appState.shapes.onMeasured = { [weak self] songID in
            guard let self, currentWindow.contains(where: { $0.id == songID }) else { return }
            output.refreshTransitions()
        }
        // A track skipped past while it waited to be decoded is not decoded.
        appState.shapes.isWanted = { [weak self] songID in
            self?.currentWindow.contains(where: { $0.id == songID }) ?? false
        }
    }

    /// Sweet Fades' rule for one transition: seconds of crossfade, or nil for gapless.
    ///
    /// Never within an album played in order — the gap between two album tracks is the
    /// artist's — and never with the setting off. Everything else fades.
    ///
    /// Measured when both tracks are on the phone, which with cache-ahead is nearly
    /// always; the fallback overlap only for a pair where one is still streaming.
    private func transitionOverlap(from current: Song, to next: Song) -> Double? {
        guard let appState else { return nil }
        return TransitionPlanner.overlap(
            from: current,
            to: next,
            sweetFades: appState.audio.sweetFades,
            // A file's own measurement first; for a track that is only streaming, the sonic
            // service's loudness readings of it.
            outgoing: appState.shapes.shape(for: current.id) ?? appState.sonic.shape(for: current.id),
            incoming: appState.shapes.shape(for: next.id) ?? appState.sonic.shape(for: next.id)
        )
    }

    /// A beat-matched start for a fade Sweet Fades has already decided on, when the setting
    /// is on and both tracks' beats are here and steady enough; nil leaves the fade as it is.
    ///
    /// Only for tracks playing from their stored files. The beats were measured on those,
    /// and a server conversion to MP3 can begin with tens of milliseconds of encoder delay
    /// that the stored file does not have — enough to put every beat audibly off.
    private func beatMatch(from current: Song, to next: Song, overlap: Double) -> BeatMatch.Plan? {
        guard let appState, appState.audio.beatMatchedFades else { return nil }
        guard playsStoredFile(current), playsStoredFile(next) else {
            noteFade(current, next, "plain fade: one of them plays from a converted copy, whose beats can be off")
            return nil
        }
        guard let outgoing = appState.rhythms.rhythm(for: current.id),
              let incoming = appState.rhythms.rhythm(for: next.id)
        else {
            noteFade(current, next, "plain fade: no beats from sonic for one of them yet")
            return nil
        }
        switch BeatMatch.decide(outgoing: outgoing, incoming: incoming, overlap: overlap) {
        case let .success(plan):
            let bpm = 60 * Double(plan.beats) / max(plan.overlap, 0.001)
            noteFade(current, next, String(
                format: "beat-matched: %d beats (%.1f s, about %.0f BPM), the incoming one at %.1f%% speed",
                plan.beats, plan.overlap, bpm, plan.rate * 100
            ))
            return plan
        case let .failure(refusal):
            noteFade(current, next, "plain fade: \(refusal)")
            return nil
        }
    }

    /// The last pair whose fade was logged, and what was said: the player asks again
    /// whenever it re-plans the window, and once a pair is enough unless the answer changes.
    private var lastFadeNote = ""

    private func noteFade(_ from: Song, _ to: Song, _ what: String) {
        let note = "\(from.id)>\(to.id): \(what)"
        guard note != lastFadeNote else { return }
        lastFadeNote = note
        Task { await Diagnostics.shared.record("fades", "“\(from.title)” into “\(to.title)”: \(what)") }
    }

    /// Whether `locate` plays a song from its stored file — downloaded, cached or streamed as
    /// the original — rather than from a server conversion. The same order `locate` takes.
    private func playsStoredFile(_ song: Song) -> Bool {
        guard let appState, !Self.needsTranscode(song.suffix) else { return false }
        let network = appState.reachability.network
        let policy = appState.streaming.policy
        let cache = appState.streamCache

        if appState.downloads.localURL(for: song) != nil, policy.usesDownload(on: network) {
            return appState.downloads.catalog.entries[song.id]?.quality == .original
        }
        let variant = policy.variant(for: song, on: network)
        if network == .offline || cache.file(for: song.id, satisfying: variant) != nil {
            return cache.file(for: song.id, satisfying: .original) != nil
        }
        return variant == .original
    }

    /// Fetches the beats of what is playing and what is next while Beat-Matched Fades is on,
    /// so a matched fade is planned well before it is due.
    private func requestRhythms(_ songs: [Song]) {
        guard let appState, appState.audio.sweetFades, appState.audio.beatMatchedFades,
              appState.reachability.network != .offline
        else { return }
        appState.rhythms.request(songs.map(\.id)) { [weak self] songID in
            guard let self, currentWindow.contains(where: { $0.id == songID }) else { return }
            output.refreshTransitions()
        }
    }

    /// Whether `locate` would stream this song: no download it may use, and no cached copy
    /// good enough for this network. Asked without touching the cache's bookkeeping.
    private func streams(_ song: Song) -> Bool {
        guard let appState else { return false }
        let network = appState.reachability.network
        let policy = appState.streaming.policy
        guard network != .offline else { return false }
        if appState.downloads.localURL(for: song) != nil, policy.usesDownload(on: network) { return false }
        let variant = policy.variant(for: song, on: network)
        return appState.streamCache.index.entry(for: song.id, satisfying: variant) == nil
    }

    /// Where a song's bytes are, in Plexamp's order: a download (if the setting prefers
    /// it on this network), then a cached copy at least as good as what this network
    /// asks for, then the stream itself.
    private func locate(_ song: Song) -> MediaLocation? {
        guard let appState else { return nil }
        let network = appState.reachability.network
        let policy = appState.streaming.policy
        let download = appState.downloads.localURL(for: song)

        if let download, policy.usesDownload(on: network) {
            return located(song, from: "the download", MediaLocation(url: download, mimeType: nil, isLocal: true))
        }

        let variant = policy.variant(for: song, on: network)
        if let cached = appState.streamCache.file(for: song.id, satisfying: variant) {
            return located(song, from: "the cache", MediaLocation(url: cached, mimeType: nil, isLocal: true))
        }

        // The music server out of reach: another of the account's devices may have it
        // downloaded (`PeerMedia`), on this network or Tailscale.
        if network != .offline, appState.isServerSilent, download == nil, let peer = PeerMedia.shared.url(for: song) {
            return located(song, from: "a download on another device",
                           MediaLocation(url: peer, mimeType: song.contentType ?? Self.mimeType(for: song.suffix), isLocal: false))
        }

        // No network: whatever copy is here, at whatever quality, beats silence.
        if network == .offline,
           let local = download ?? appState.streamCache.anyFile(for: song.id) {
            return located(song, from: "a copy kept for offline", MediaLocation(url: local, mimeType: nil, isLocal: true))
        }

        // AVFoundation has no Vorbis or Opus decoder, so those are always converted —
        // `variant` sees to it. Verified: `format=mp3` returns `audio/mpeg`, but
        // **chunked with no Content-Length**, so seeking a converted stream is unreliable
        // until the cache has the whole file.
        guard let signer = appState.signer,
              let url = signer.url("stream.view", StreamingPolicy.streamQuery(for: song, variant: variant))
        else { return nil }

        let mimeType = variant == .original
            ? song.contentType ?? Self.mimeType(for: song.suffix)
            : "audio/mpeg"
        return located(song, from: "a stream, \(variant.label), on \(network)", MediaLocation(url: url, mimeType: mimeType, isLocal: false))
    }

    /// Where the cache fetches a variant from. The original comes from `download.view`
    /// — the stored file, with a length — like a download does.
    private static func cacheURL(for song: Song, variant: StreamVariant, signer: SubsonicSigner) -> URL? {
        switch variant {
        case .original:
            return signer.url("download.view", ["id": song.id])
        case .mp3:
            return signer.url("stream.view", StreamingPolicy.streamQuery(for: song, variant: variant))
        }
    }

    // MARK: - Cache ahead

    /// Tells the stream cache what will be needed: the next tracks, as far ahead as this
    /// network's setting allows, at this network's quality.
    ///
    /// The current track is included on Wi-Fi only. It is already streaming, so caching
    /// it costs its bytes twice — nothing at home, real money on cellular — and buys a
    /// measured fade out of it and a copy for next time.
    private func planCache() {
        guard let appState, remote == nil else { return }
        let network = appState.reachability.network
        let policy = appState.streaming.policy
        let cache = appState.streamCache
        cache.maxBytes = policy.cacheBytes

        let window = currentWindow
        // The seekbar's shapes for what is playing and what is next, so a track's is
        // there when it starts. From the service, which has them whether or not the
        // track is cached.
        if network != .offline, appState.playerSettings.seekbarStyle != .line {
            appState.seekbarLevels.request(window.map(\.id))
        }
        requestRhythms(window)
        guard network != .offline, let signer = appState.signer, let current = window.first else {
            cache.pause()
            measureLocal(window)
            return
        }

        // The song just put on has the connection to itself until it is heard. From away,
        // the link home carried it beside the cache's whole copy of it and then of the
        // next songs: a stream that opens in a second sat unopened for twelve, and for
        // eleven more when it was asked for again (2026-11-08). What it holds back is
        // fetched the moment the song is playing.
        if openingSongID == current.id, video == nil {
            cache.pause()
            measureLocal(window)
            return
        }

        let tracksAhead = leftWiFiListID == queue.listID
            ? max(policy.tracksAhead(on: network), Self.leavingWiFiAhead)
            : policy.tracksAhead(on: network)
        let ahead = queue.repeatMode == .one ? [] : queue.upcoming(tracksAhead)
        // The song playing too, whole, on cellular as on Wi-Fi: should the signal go, the
        // rest of it is here.
        let wanted = [current] + ahead

        var requests: [StreamCache.Request] = []
        for song in wanted {
            if appState.downloads.localURL(for: song) != nil, policy.usesDownload(on: network) { continue }
            let variant = policy.variant(for: song, on: network)
            guard let url = Self.cacheURL(for: song, variant: variant, signer: signer) else { continue }
            requests.append(StreamCache.Request(song: song, variant: variant, url: url))
        }
        cache.prefetch(requests)
        measureLocal(window)
    }

    /// Gets the window's tracks measured, so their transitions can be planned. Cached
    /// arrivals in the window are measured as they land.
    ///
    /// The sonic service first, for every track, on the phone or not: it has the same
    /// readings for nearly the whole library, and one request is far cheaper than decoding
    /// a whole track here, which is seconds of CPU per track. A file on the phone is
    /// decoded only when the service cannot give its shape -- not analysed yet, or not
    /// reachable.
    private func measureLocal(_ songs: [Song]) {
        guard let appState else { return }
        // Measured here already, by an earlier decode.
        let unmeasured = songs.filter { appState.shapes.shape(for: $0.id)?.levels == nil }
        appState.sonic.prefetchShapes(for: unmeasured) { [weak self] songID in
            guard let self, currentWindow.contains(where: { $0.id == songID }) else { return }
            output.refreshTransitions()
        } onMissing: { [weak self] songID in
            guard let self, let appState = self.appState,
                  currentWindow.contains(where: { $0.id == songID }),
                  let file = appState.downloads.localURL(for: songID)
                      ?? appState.streamCache.anyFile(for: songID)
            else { return }
            appState.shapes.measure(songID: songID, at: file)
        }
    }

    /// The network changed, so does what to cache and at what quality. Items already
    /// built play on as they are.
    func networkChanged() {
        let network = appState?.reachability.network
        // Off Wi-Fi: the rest of what is playing, the album or playlist, is fetched while
        // the phone still has a network, up to `leavingWiFiAhead` songs. For this queue; a
        // new one goes back to the setting.
        if lastNetwork == .wifi, network == .cellular { leftWiFiListID = queue.listID }
        lastNetwork = network
        if network != .offline { appState?.streamCache.networkReturned() }
        planCache()
        // Back online with a try pending: now, not when its timer says.
        if retryTask != nil, appState?.reachability.network != .offline {
            play(handingOff: false)
        }
    }

    @ObservationIgnored private var lastNetwork: NetworkKind?
    @ObservationIgnored private var leftWiFiListID: UUID?
    static let leavingWiFiAhead = 40

    func streamingSettingsChanged() {
        planCache()
    }

    /// Replaces the queue with one from another device, paused at its position.
    /// Counts every time something new is put on to play: a list, a station, another
    /// device's queue. Whatever takes a while to get its songs ready -- a station -- reads
    /// it before and after, and stands down if it moved, rather than replacing what was
    /// started in the meantime.
    private(set) var playGeneration = 0

    func adopt(songs: [Song], currentID: String?, positionSeconds: Double, source: String) {
        let index = currentID.flatMap { id in songs.firstIndex { $0.id == id } } ?? 0
        adopt(songs: songs, index: index, positionSeconds: positionSeconds, source: source)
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
        playGeneration += 1
        let index = songs.indices.contains(index) ? index : 0
        if let remote {
            remote.send(.playSongs(songs, from: index, source: source, startAt: positionSeconds, station: station, paused: true))
            return
        }

        queue = .make(
            tracks: songs,
            startingAt: index,
            shuffled: false,
            source: source,
            repeatMode: queue.repeatMode,
            station: station
        )
        appState?.guestDJ.queueReplaced()
        rebuildOutput(startPlaying: false, seekTo: positionSeconds)
        persistNow(uploading: uploading)
    }

    // MARK: - Visualiser

    /// There is deliberately no `stopSpectrum`, and no work here on the common path: the
    /// feed is set in `attach(appState:)` before any audio exists. This only covers an
    /// output built before that ran, and is a no-op otherwise — a second sink is ignored.
    func startSpectrum() {
        guard let appState else { return }
        spectrumSink = appState.spectrumBuffer
        output.setSpectrumSink(spectrumSink)
    }

    /// Sweet Fades or Beat-Matched Fades was switched, so every planned transition is
    /// re-asked — and the beats it needs fetched, if it now needs them. The EQ and leveling
    /// need nothing here: the tap of whatever is playing reads them live.
    func transitionSettingsChanged() {
        guard remote == nil else { return }
        requestRhythms(currentWindow)
        output.refreshTransitions()
    }

    // MARK: - Starting playback

    /// `startAt` is seconds into the first track — for "play from this lyric", and for
    /// resuming a long track where it was left. Passed into the rebuild rather than
    /// seeking afterwards, which would race the output coming up.
    func play(
        songs: [Song],
        startingAt index: Int,
        source: String,
        shuffled: Bool = false,
        startAt seconds: Double = 0,
        station: Station? = nil
    ) {
        logCommand("play \(songs.count) songs from \(source), from number \(index + 1)\(shuffled ? ", shuffled" : "")\(seconds > 0 ? ", at \(LogReport.clock(seconds))" : "")\(station.map { ", station \(Usage.name(of: $0))" } ?? "")")
        guard !songs.isEmpty else { return }
        // One copy of each recording, whatever list this came from.
        let (songs, index) = PlaybackQueue.oneCopyEach(songs, startingAt: index)
        playGeneration += 1
        lastMoveByHand = .now
        if let remote {
            remote.send(.playSongs(songs, from: index, source: source, shuffled: shuffled, startAt: seconds, station: station))
            recordStart(of: songs, source: source, station: station)
            showPlayerIfAsked()
            return
        }

        pressed("tap")
        queue = .make(
            tracks: songs,
            startingAt: index,
            shuffled: shuffled,
            source: source,
            repeatMode: queue.repeatMode,
            station: station,
            ordering: shuffleOrdering()
        )
        if shuffled { smoothen() }
        appState?.guestDJ.queueReplaced()
        recordStart(of: songs, source: source, station: station)
        clearTrouble()

        // A saved position only applies when the caller did not ask for one, and only to
        // tracks long enough for it to matter -- `ResumeStore` decides both.
        var startSeconds = seconds
        if seconds == 0, let current = queue.current,
           let resume = appState?.resume.resumePoint(for: current) {
            startSeconds = resume
            resumeNotice = ResumeNotice(songID: current.id, seconds: resume)
        } else {
            resumeNotice = nil
        }

        rebuildOutput(startPlaying: true, seekTo: startSeconds)
        showPlayerIfAsked()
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

    private func showPlayerIfAsked() {
        if appState?.playerSettings.opensPlayerOnPlay == true {
            appState?.navigator.showsPlayer = true
        }
    }

    /// Discards the resume position and starts the current track again.
    func startOver() {
        logCommand("start over")
        if let remote { remote.send(RemoteCommand(.startOver)); return }
        if let song = queue.current { appState?.resume.clear(songID: song.id) }
        resumeNotice = nil
        seek(to: 0)
    }

    func playNext(_ songs: [Song]) {
        logCommand("play next: \(songs.count) songs")
        guard !songs.isEmpty else { return }
        if let remote { remote.send(.songs(.playNext, songs)); return }
        appState?.handoff?.forward(.songs(.playNext, songs))
        if queue.isEmpty {
            play(songs: songs, startingAt: 0, source: "Queue")
            return
        }
        queue.insertNext(songs)
        refillWindow()
        persist()
    }

    /// Plexamp's Add to Queue: the very end.
    func append(_ songs: [Song]) {
        logCommand("add to the queue: \(songs.count) songs")
        guard !songs.isEmpty else { return }
        if let remote { remote.send(.songs(.append, songs)); return }
        appState?.handoff?.forward(.songs(.append, songs))
        if queue.isEmpty {
            play(songs: songs, startingAt: 0, source: "Queue")
            return
        }
        queue.append(songs)
        refillWindow()
        persist()
    }

    /// Plexamp's Add to Up Next: after whatever was added last, so additions play in the
    /// order they were made. Offered only once something has been added.
    func addToUpNext(_ songs: [Song]) {
        logCommand("add to up next: \(songs.count) songs")
        guard !songs.isEmpty else { return }
        if let remote { remote.send(.songs(.addToUpNext, songs)); return }
        appState?.handoff?.forward(.songs(.addToUpNext, songs))
        if queue.isEmpty {
            play(songs: songs, startingAt: 0, source: "Queue")
            return
        }
        queue.addToUpNext(songs)
        refillWindow()
        persist()
    }

    /// Plexamp's Clear Play Queue: everything but the track playing, which plays on.
    func clearQueue() {
        logCommand("clear the queue")
        if let remote { remote.send(RemoteCommand(.clearQueue)); return }
        queue.clearAllButCurrent()
        refillWindow()
        persist()
    }

    // MARK: - Transport

    /// A press of play. `handingOff`, for one made here by a person, first asks the paired
    /// devices whether the music is playing on one of them, to carry on from it
    /// (`Handoff`); false for a resume this device makes itself -- an interruption over, a
    /// retry -- or another device's command.
    func play(handingOff: Bool = true) {
        logCommand("play\(handingOff ? "" : ", without handing off")")
        if let remote { remote.send(RemoteCommand(.play)); return }
        if let video { video.play(); return }
        // The handoff's own play goes on with the press that started it.
        if handingOff, !isPlaying { pressed("play") }
        if handingOff, !isPlaying, appState?.handoff?.claimPlay() == true {
            // The session now, inside the press, not once the handoff knows where the music
            // is: iOS lets a background app start its audio only while it handles one.
            session.activate()
            return
        }
        guard hasQueue else { return }
        // Video left on from last time: pressing play plays the song's video.
        if appState?.video.takesOverPlay() == true { return }
        retryTask?.cancel()
        retryTask = nil
        if playTrouble?.step == .stopped { clearTrouble() }
        // A track that failed to load leaves the output with nothing to resume while the
        // queue still says it is current, and resuming that played silence for as long as
        // it was left. Pressing play is asking for it, so it is loaded again.
        if !output.holdsCurrent {
            reloadOnNewPlayers()
        } else if let stuck = output.unopened, stuck.songID == queue.current?.id,
                  Date.now.timeIntervalSince(stuck.since) > Self.openPatience {
            // Asked for long ago and never opened: on 11-06 a stream started as the phone
            // went to sleep sat that way for twenty minutes, and play then waited on it
            // for twenty seconds more. A new request is made instead.
            noteReopen(queue.current, after: Date.now.timeIntervalSince(stuck.since))
            reloadOnNewPlayers()
        }
        startOutput()
    }

    /// Plays whatever the output holds. `play()` without the reload, for a rebuild that
    /// has just loaded the track: a second load of one that could not be found would
    /// report it run off the end twice, and skip two tracks.
    private func startOutput() {
        // A video stands in for the track: it is what plays. Marked playing here so the
        // video opened for a song just tapped starts rather than waits.
        if video != nil {
            if !isPlaying { isPlaying = true }
            publishNowPlaying(force: true)
            return
        }
        let activating = Date.now
        session.activate()
        let activation = Date.now.timeIntervalSince(activating)
        if activation > 0.05 { notePressStep("audio session \(String(format: "%.2f", activation))s") }
        output.play()
        if let at = press?.at, press?.toldToPlay == nil { press?.toldToPlay = Date.now.timeIntervalSince(at) }
        isPlaying = true
        session.noteIsPlaying(true)
        publishNowPlaying(force: true)
        persist()
        watchOpening()
    }

    /// A track that has not opened a while after it was asked for is asked for again,
    /// twice at most. Its request can die without the item ever failing -- the network
    /// dropping, the phone asleep -- and then it waits, silent, for as long as it is left.
    /// Timed on its own rather than by the output's ticks, which stop while nothing plays.
    private func watchOpening() {
        openWatch?.cancel()
        guard output.unopened != nil else { return }
        openWatch = Task { [weak self] in
            try? await Task.sleep(for: .seconds(Self.openPatience))
            guard let self, !Task.isCancelled, isPlaying, remote == nil,
                  let stuck = output.unopened, let current = queue.current, stuck.songID == current.id,
                  Date.now.timeIntervalSince(stuck.since) >= Self.openPatience
            else { return }
            let tries = reopened?.songID == current.id ? reopened?.count ?? 0 : 0
            guard tries < 2 else {
                // Asked for three times and never opened, as the server answers: on 11-22
                // one stuck reading its files answered every ping, and every stream sat.
                handleCouldNotOpen(songID: current.id, movedOn: false, retried: true)
                return
            }
            noteReopen(current, after: Date.now.timeIntervalSince(stuck.since))
            reloadOnNewPlayers()
            startOutput()
        }
    }

    private func noteReopen(_ song: Song?, after waited: TimeInterval) {
        guard let song else { return }
        let tries = reopened?.songID == song.id ? reopened?.count ?? 0 : 0
        reopened = (song.id, tries + 1)
        let line = "“\(song.title)” (\(song.id)) had not opened after \(Diagnostics.duration(waited)): asking for it again"
        Task { await Diagnostics.shared.record("playback", line) }
    }

    func pause() {
        logCommand("pause")
        if let remote { remote.send(RemoteCommand(.pause)); return }
        if let video { video.pause(); return }
        if let press {
            let waited = String(format: "%.2f", Date.now.timeIntervalSince(press.at))
            let line = "\(press.what): paused after \(waited)s, before it was heard"
            Task { await Diagnostics.shared.record("latency", line) }
            self.press = nil
        }
        retryTask?.cancel()
        retryTask = nil
        output.pause()
        isPlaying = false
        // Nothing is waiting to be heard now, so nothing to hold the cache back for.
        if openingSongID != nil {
            openingSongID = nil
            planCache()
        }
        tracker.interrupted(at: elapsed)
        // Pausing is when someone walks away, which is exactly what a resume position is
        // for. Track changes and finishing are handled where they happen.
        appState?.resume.note(song: queue.current, elapsed: elapsed)
        session.noteIsPlaying(false)
        publishNowPlaying(force: true)
        persist()
        // The place too, for a device that picks up from the server: walking away is when.
        appState?.queueSync.pushNow(queue: queue, elapsed: elapsed)
    }

    /// Another device has taken the music over (`Handoff`): pause here, and leave the
    /// server's queue to it.
    func release(to device: String?) {
        logCommand("let go of the music, to \(device ?? "nobody")")
        guard remote == nil else { return }
        appState?.queueSync.holdUploads(for: 30)
        if isPlaying { pause() }
        let line = "handed over to \(device ?? "another device") at \(LogReport.clock(elapsed))"
        Task { await Diagnostics.shared.record("handoff", line) }
    }

    /// Following another device on to another place in the queue both hold (`Handoff`):
    /// shown there, paused, at `seconds`. Only shown: the track is fetched if play is
    /// pressed, not for every track the other device plays.
    func follow(to index: Int, at seconds: Double) {
        guard remote == nil, video == nil, !isPlaying, queue.order.indices.contains(index) else { return }
        output.stop()
        // Not a track started here: no log of one, and no video fetched for it.
        isFollowingMove = true
        queue.position = index
        isFollowingMove = false
        duration = Double(queue.current?.duration ?? 0)
        elapsed = max(0, seconds)
        publishNowPlaying(force: true)
    }

    @ObservationIgnored private var isFollowingMove = false

    /// Whether the time shown moves on by itself: playing here, or following another
    /// device that is. What anything animated with the time should tick for.
    var isTimeMoving: Bool { (isPlaying && !isBuffering) || showsFollowedPlaying }
    /// The device followed is playing: see `elapsedNow`. Observed, so what ticks with the
    /// time starts and stops with it; set only when it changes.
    private var showsFollowedPlaying = false

    /// The followed device's time, shown as this one's while it waits -- the seek bar,
    /// the lyrics, the lock screen's -- and whether it is moving.
    func showFollowed(elapsed seconds: Double, playing: Bool) {
        guard remote == nil, video == nil, !isPlaying else {
            if showsFollowedPlaying { showsFollowedPlaying = false }
            return
        }
        if showsFollowedPlaying != playing { showsFollowedPlaying = playing }
        let place = duration > 0 ? min(max(0, seconds), duration) : max(0, seconds)
        if abs(elapsed - place) >= 0.05 { elapsed = place }
    }

    /// No longer following: the time stands still again unless this device plays.
    func endFollowing() {
        if showsFollowedPlaying { showsFollowedPlaying = false }
    }

    /// Until the current track has opened, or `seconds` have gone: a handoff starts it
    /// at the other device's place only once it can start at once.
    func waitUntilOpened(atMost seconds: Double) async {
        let deadline = Date.now.addingTimeInterval(seconds)
        while output.unopened != nil, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    /// Until the output has moved on from where it was started -- it is sounding -- or
    /// `seconds` have gone: only then does a handoff pause the other device.
    func waitUntilSounding(atMost seconds: Double) async {
        let start = elapsed
        let deadline = Date.now.addingTimeInterval(seconds)
        while isPlaying, elapsed <= start + 0.05, Date.now < deadline {
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    /// The app came back to the foreground.
    ///
    /// Only ever resumes music that an interruption paused, and only when nothing else is
    /// using the speaker — the coordinator holds both conditions.
    func appBecameActive() {
        session.resumeIfInterruptionWentUnreported()
    }

    func togglePlayPause() {
        isPlaying ? pause() : play()
    }

    /// Used by the sleep timer. Restores the volume afterwards, so the next manual
    /// play is not silent -- the single most likely bug in a fade implementation.
    func fadeOutAndPause(over duration: Double = 6) {
        logCommand("fade out and pause over \(Int(duration)) s")
        guard isPlaying else { return }
        // The other device's volume is its own; it simply pauses.
        if remote != nil {
            pause()
            return
        }

        Task { [weak self] in
            let steps = 30
            for step in 1...steps {
                guard let self else { return }
                guard isPlaying else {
                    // Paused by hand part way down. Without this the volume stayed
                    // where the fade had got to, and the next play was that quiet.
                    output.volume = 1
                    return
                }
                output.volume = Float(1 - Double(step) / Double(steps))
                try? await Task.sleep(for: .seconds(duration / Double(steps)))
            }
            guard let self else { return }
            pause()
            output.volume = 1
        }
    }

    func next() {
        if let remote { remote.send(RemoteCommand(.next)); return }
        // Next while a search result is watched: done with it, back to the music.
        if videoSong != nil { appState?.video.stopWatching(); return }
        if isPlaying { pressed("next") }
        logSkip("skipped")
        noteSkip()
        lastMoveByHand = .now
        guard queue.advance() else {
            continueIntoAutoplay()
            return
        }
        rebuildOutput(startPlaying: isPlaying, seekTo: 0)
    }

    /// Whether next goes anywhere: a track up next, or -- on the last one -- Autoplay's,
    /// which next now goes on into. Another device being played to decides for itself.
    var canGoNext: Bool {
        queue.hasUpNext || remote != nil || appState?.autoplay.isActive == true
    }

    /// Next on the last track goes on into what Autoplay has lined up -- what Up Next
    /// shows under the carousel -- as the end of the track would, rather than stopping
    /// there. Without Autoplay, or with Silence chosen, it pauses, as it always did.
    private func continueIntoAutoplay() {
        guard let autoplay = appState?.autoplay, autoplay.isActive else {
            pause()
            return
        }
        let generation = playGeneration
        let from = queue.current?.id
        let wasPlaying = isPlaying
        Task {
            let added = await autoplay.extend()
            // Not if the queue moved meanwhile: another list, a jump, a second press of
            // next that already went on.
            guard playGeneration == generation, remote == nil, queue.current?.id == from else { return }
            if added, queue.advance() {
                rebuildOutput(startPlaying: wasPlaying, seekTo: 0)
            } else {
                pause()
            }
        }
    }

    /// Rewinds first, the way every native player does, and only then goes back.
    func previous() {
        if let remote { remote.send(RemoteCommand(.previous)); return }
        if videoSong != nil { seek(to: 0); return }
        if elapsed > 3 {
            seek(to: 0)
            return
        }
        guard queue.rewind() else {
            seek(to: 0)
            return
        }
        if isPlaying { pressed("previous") }
        logSkip("went back from")
        lastMoveByHand = .now
        rebuildOutput(startPlaying: isPlaying, seekTo: 0)
    }

    /// A skip the mixes learn from: by hand, early, and of a track that was playing. One
    /// stuck waiting for data is skipped because of the network, not the song.
    /// Set while two songs are being compared (`Opinions`): moving from one to the other to
    /// hear them is listening, not a verdict on either, so no skip counts.
    @ObservationIgnored var isComparing = false

    private func noteSkip() {
        // Not past a track that would not play: that is the app failing, not a verdict on
        // the song (one counted as skipped after the media server restarted).
        guard !isComparing, let song = currentSong, isPlaying, !isBuffering, output.holdsCurrent,
              SkipMemory.isEarly(position: elapsed, duration: currentLength)
        else { return }
        // On the way past it: skipping to the end of a queue on 11-06 went through
        // fourteen songs in eight seconds, and each one counted against its song.
        let sinceMove = lastMoveByHand.map { Date.now.timeIntervalSince($0) }
        if SkipMemory.isPassingThrough(sinceLastMove: sinceMove, position: elapsed) {
            let line = "“\(song.title)” (\(song.id)) passed over at \(LogReport.clock(elapsed)): not counted"
            Task { await Diagnostics.shared.record("skips", line) }
            return
        }
        appState?.skips.record(song, at: elapsed)
    }

    /// The length of the track playing. Straight after a move the output can still be
    /// reporting the one before -- a skip logged "at 0:00 of 7:08" for a 2:37 song -- so
    /// in its first seconds the queue's own figure is taken.
    private var currentLength: Double {
        if elapsed < 3, let known = currentSong?.duration, known > 0 { return Double(known) }
        return duration
    }

    /// A skip, in the log: which track, how far into it, by hand. Five songs starting
    /// three seconds apart could otherwise be skips or five failures, and the log could
    /// not say which. Only these commands log one: the app moving on by itself, at a
    /// track's end or past one that would not play, goes through the output instead.
    private func logSkip(_ what: String, to target: String? = nil) {
        guard let song = currentSong else { return }
        var line = "\(what) “\(song.title)” (\(song.id)) at \(LogReport.clock(elapsed)) of \(LogReport.clock(currentLength))"
        if let target { line += ", to \(target)" }
        Task { await Diagnostics.shared.record("playback", line) }
    }

    /// Playback speed, pitch preserved. Plexamp's 0.5–2× in tenths; not remembered
    /// across launches, so a sped-up podcast never surprises the next album.
    private(set) var speed: Float = 1

    static let speedRange: ClosedRange<Float> = 0.5...2

    func setSpeed(_ value: Float) {
        logCommand("speed \(value)x")
        if let remote { remote.send(.speed(value)); return }
        let stepped = (min(max(value, Self.speedRange.lowerBound), Self.speedRange.upperBound) * 10).rounded() / 10
        speed = stepped
        output.rate = stepped
        publishNowPlaying(force: true)
    }

    /// Plexamp's quick skip: a relative seek within the track, clamped to it.
    func skip(by seconds: Double) {
        logCommand("skip \(Int(seconds)) s")
        if let remote { remote.send(.skip(by: seconds)); return }
        let target = elapsed + seconds
        if duration > 0, target >= duration - 1 {
            next()
            return
        }
        seek(to: max(0, target))
    }

    func seek(to seconds: Double) {
        if let remote { remote.send(.seek(to: seconds)); return }
        if let video {
            video.seek(to: seconds)
            elapsed = seconds
            tracker.interrupted(at: seconds)
            publishNowPlaying(force: true)
            return
        }
        // Logged, so a report of lyrics out of step says whether the song was moved in.
        if let song = queue.current {
            let line = "“\(song.title)” (\(song.id)) moved from \(LogReport.clock(elapsed)) to \(LogReport.clock(seconds))"
            Task { await Diagnostics.shared.record("playback", line) }
        }
        if isPlaying { pressed("seek") }
        output.seek(to: seconds)
        elapsed = seconds
        tracker.interrupted(at: seconds)
        publishNowPlaying(force: true)
    }

    func jump(toOrderIndex index: Int) {
        logCommand("jump to number \(index + 1) in the queue")
        if let remote { remote.send(.at(.jump, index)); return }
        pressed("jump")
        if index != queue.position {
            logSkip("jumped from", to: "#\(index + 1) of \(queue.order.count)")
            noteSkip()
        }
        lastMoveByHand = .now
        queue.jump(toOrderIndex: index)
        rebuildOutput(startPlaying: true, seekTo: 0)
    }

    func removeFromQueue(orderIndex index: Int) {
        logCommand("remove number \(index + 1) from the queue")
        if let remote { remote.send(.at(.remove, index)); return }
        appState?.handoff?.forward(.at(.remove, index))
        let wasCurrent = index == queue.position
        queue.remove(atOrderIndex: index)

        if wasCurrent {
            rebuildOutput(startPlaying: isPlaying, seekTo: 0)
        } else {
            refillWindow()
            persist()
        }
    }

    func moveInQueue(from source: Int, to destination: Int) {
        logCommand("move number \(source + 1) to \(destination + 1) in the queue")
        if let remote { remote.send(.at(.move, source, to: destination)); return }
        appState?.handoff?.forward(.at(.move, source, to: destination))
        queue.move(fromOrderIndex: source, toOrderIndex: destination)
        refillWindow()
        persist()
    }

    /// To the very end of the queue. Its own call rather than a move to `order.count`:
    /// played to a computer, the phone holds only a window of that computer's queue, and
    /// the end of the window is not the end of the queue. The computer clamps the far
    /// destination sent here to its own end.
    func moveToEnd(fromOrderIndex index: Int) {
        logCommand("move number \(index + 1) to the end of the queue")
        if let remote { remote.send(.at(.move, index, to: Int(Int32.max))); return }
        appState?.handoff?.forward(.at(.move, index, to: Int(Int32.max)))
        queue.move(fromOrderIndex: index, toOrderIndex: queue.order.count)
        refillWindow()
        persist()
    }

    func toggleShuffle() {
        logCommand(queue.isShuffled ? "shuffle off" : "shuffle on")
        if let remote { remote.send(.shuffle(!queue.isShuffled)); return }
        if queue.isShuffled {
            queue.unshuffle()
        } else {
            queue.shuffle(keepingCurrent: true, ordering: shuffleOrdering())
            smoothen()
        }
        refillWindow()
        persist()
    }

    /// Smooth Shuffle's order for what is still to come, from the sonic service, put in place
    /// of the order the shuffle began with once it arrives -- if the queue is still that
    /// shuffle. Offline, or from a service that does not know, the Smart order stays.
    private func smoothen() {
        guard let appState, appState.playerSettings.shuffleStyle == .smooth, remote == nil,
              let current = queue.current
        else { return }
        let upcoming = queue.upcomingShuffledIDs
        guard upcoming.count > 1 else { return }
        let list = queue.listID
        let client = SonicClient(configuration: appState.sonic.configuration)
        Task { [weak self] in
            let started = Date.now
            let answer = try? await client.smooth([current.id] + upcoming, start: current.id)
            guard let self else { return }
            guard let answer, answer.first == current.id else {
                await Diagnostics.shared.record("shuffle", "smooth shuffle: no answer from sonic, the Smart order stays")
                return
            }
            guard queue.listID == list, queue.current?.id == current.id, queue.reorderUpcoming(Array(answer.dropFirst())) else {
                await Diagnostics.shared.record("shuffle", "smooth shuffle: the queue changed before sonic answered")
                return
            }
            refillWindow()
            persist()
            let took = String(format: "%.1f", Date.now.timeIntervalSince(started))
            await Diagnostics.shared.record("shuffle", "smooth shuffle: \(upcoming.count) songs put in order by sonic in \(took) s")
        }
    }

    /// `SmartShuffle`'s order when that is the setting, read from the play log and the
    /// skips as they are now -- also Smooth Shuffle's first order, until the sonic service's
    /// arrives (`smoothen`). Nil, the plain shuffle, otherwise.
    private func shuffleOrdering() -> PlaybackQueue.Ordering? {
        guard let appState, appState.playerSettings.shuffleStyle != .random else { return nil }
        var lastPlayed: [String: Date] = [:]
        for play in appState.history.plays {
            let key = MixEngine.identity(title: play.title, artist: play.artist)
            if play.at > (lastPlayed[key] ?? .distantPast) { lastPlayed[key] = play.at }
        }
        let skipped = appState.skips.penalties()
        return { indices, tracks in
            var generator = SystemRandomNumberGenerator()
            return SmartShuffle.order(indices, of: tracks, lastPlayed: lastPlayed, skipped: skipped, using: &generator)
        }
    }

    func cycleRepeat() {
        logCommand("repeat, was \(queue.repeatMode.rawValue)")
        if let remote { remote.send(.repeat(queue.repeatMode.next)); return }
        queue.repeatMode = queue.repeatMode.next
        // Repeat-one changes the window itself -- see `currentWindow`.
        refillWindow()
        persist()
    }

    // MARK: - Remote player

    /// Plays to `link` from now on. Whatever was playing here is paused and saved, to come
    /// back to with `controlLocally`.
    func control(_ link: any RemotePlayerLink) {
        logCommand("control another device (\(type(of: link)))")
        if video != nil {
            video = nil
            appState?.video.playerWentRemote()
        }
        if remote == nil {
            if isPlaying { pause() }
            persistNow()
            output.stop()
            appState?.streamCache.pause()
            nowPlaying.clear()
        }
        remote = link
        resumeNotice = nil
        queue = PlaybackQueue()
        isPlaying = false
        isBuffering = false
        elapsed = 0
        duration = 0
    }

    /// Plays here again, from this device's own queue as it was saved, paused.
    func controlLocally() async {
        logCommand("control this device again")
        guard remote != nil else { return }
        remote = nil
        queue = PlaybackQueue()
        isPlaying = false
        isBuffering = false
        elapsed = 0
        duration = 0
        await restore()
    }

    /// Shows what the remote player reports as if it were playing here. Each value is
    /// assigned only when it differs: this runs four times a second for the elapsed time,
    /// and a property assigned its own value still redraws whatever reads it.
    func mirror(_ mirror: RemoteMirror, at time: Date = .now) {
        guard remote != nil else { return }
        let incoming = mirror.queue
        if queue.listID != incoming.listID || queue.position != incoming.position
            || queue.repeatMode != incoming.repeatMode {
            queue = incoming
        }
        let state = mirror.state
        if canAddToUpNext != state.canAddToUpNext { canAddToUpNext = state.canAddToUpNext }
        if isPlaying != state.isPlaying { isPlaying = state.isPlaying }
        if isBuffering != state.isBuffering { isBuffering = state.isBuffering }
        let length = state.duration > 0 ? state.duration : Double(state.song?.duration ?? 0)
        if duration != length { duration = length }
        if speed != Float(state.speed) { speed = Float(state.speed) }
        let position = mirror.elapsed(at: time)
        if elapsed != position { elapsed = position }
    }

    // MARK: - A music video in the track's place

    /// The video takes over: the track pauses where it is, and the transport goes to
    /// `standIn` until `endVideo`. `other` is for a video that is not the song's own.
    func beginVideo(_ standIn: any VideoStandIn, showing other: Song? = nil) {
        guard remote == nil else { return }
        if video == nil {
            retryTask?.cancel()
            retryTask = nil
            openWatch?.cancel()
            if isPlaying { output.pause() }
            tracker.interrupted(at: elapsed)
            session.activate()
        }
        video = standIn
        videoSong = other
        if other != nil { publishNowPlaying(force: true) }
    }

    /// The video's own time and state, shown as the player's. Each value is assigned only
    /// when it differs: this runs four times a second. Listening to the video counts toward
    /// the song's play like listening to its track.
    func mirrorVideo(elapsed newElapsed: Double, duration length: Double, isPlaying playing: Bool, isBuffering buffering: Bool) {
        guard video != nil else { return }
        let stateChanged = playing != isPlaying || (length > 0 && abs(length - duration) > 0.5)
        if isPlaying != playing {
            isPlaying = playing
            session.noteIsPlaying(playing)
        }
        if isBuffering != buffering { isBuffering = buffering }
        if length > 0, abs(length - duration) > 0.01 { duration = length }
        if elapsed != newElapsed { elapsed = newElapsed }
        guard videoSong == nil else {
            if stateChanged { publishNowPlaying(force: true) }
            return
        }
        if playing, !buffering {
            tracker.advanced(to: newElapsed)
        } else {
            tracker.interrupted(at: newElapsed)
        }
        if stateChanged {
            publishNowPlaying(force: true)
            persist()
        }
    }

    /// Back to the track, at `seconds` into it (where the video had got to), playing if
    /// `play`.
    func endVideo(resumingAt seconds: Double?, play: Bool) {
        guard video != nil else { return }
        video = nil
        videoSong = nil
        isPlaying = false
        isBuffering = false
        duration = output.duration > 0 ? output.duration : Double(queue.current?.duration ?? 0)
        if let seconds {
            let target = duration > 1 ? min(max(0, seconds), duration - 1) : max(0, seconds)
            output.seek(to: target)
            elapsed = target
        }
        tracker.interrupted(at: elapsed)
        if play {
            self.play(handingOff: false)
        } else {
            session.noteIsPlaying(false)
            publishNowPlaying(force: true)
            persist()
        }
    }

    /// The video played to its end: on to the next song, the way a track ending does --
    /// not a skip, so it is not logged as one.
    func videoFinished() {
        guard video != nil, videoSong == nil else { return }
        if let finished = queue.current { appState?.resume.clear(songID: finished.id) }
        resumeNotice = nil
        topUpMixQueue()
        if queue.advance() {
            let stops = appState?.sleepTimer.trackDidFinish(next: queue.current) == true
            rebuildOutput(startPlaying: !stops, seekTo: 0)
            if stops { pause() }
        } else {
            appState?.sleepTimer.trackDidFinish(next: nil)
            continueIntoAutoplay()
        }
    }

    // MARK: - Scrobbling

    private func report(_ event: PlayTracker.Event, submission: Bool) {
        // Listening is the other trigger for more mixes, alongside scrolling to the end of
        // the shelf. Cheap: it does nothing once the shelf is deep enough for one session.
        if submission, let appState {
            appState.mixes.topUpWhileListening(appState: appState, scope: appState.scope.mixScope)
        }

        guard let appState else { return }

        if submission, let song = queue.current, song.id == event.songID {
            // Recorded here rather than in the tracker so the local history and the
            // server's counts are written from the same decision -- they can differ in
            // reach, but never in whether a play happened.
            appState.history.record(song, at: event.listenedAt)
        }

        guard submission else {
            // "Now playing" is ephemeral -- it expires on the server in minutes, so
            // queueing a stale one would be worse than losing it.
            if !appState.isServerSilent {
                Task { try? await appState.client.scrobble(id: event.songID, submission: false) }
            }
            return
        }

        // Straight to the outbox while the server answers nothing, rather than after a
        // request has waited out its timeout. Sent once it answers.
        if appState.isServerSilent {
            Task { await appState.outbox.enqueue(songID: event.songID, listenedAt: event.listenedAt) }
            return
        }

        Task {
            do {
                try await appState.client.scrobble(
                    id: event.songID, submission: true, at: event.listenedAt
                )
            } catch {
                // Offline, or the server is down. The play is owed either way, so it
                // goes to disk with the time it actually happened -- marked if it was sent
                // and only the answer is missing, so it isn't counted twice.
                await appState.outbox.enqueue(
                    songID: event.songID,
                    listenedAt: event.listenedAt,
                    unconfirmed: (error as? SubsonicClient.ClientError)?.isUnanswered == true
                )
            }
        }
    }

    // MARK: - Output

    /// Current track plus the preload window. Three items: preloading the next is what
    /// makes an album boundary gapless, and inserting a 292-track playlist would be a
    /// connection stampede.
    ///
    /// Just the current track on repeat-one, so the output runs out at its end and the
    /// queue — which stays put — reloads it. Preloading the next track there meant the
    /// player moved on to it and the old repeat handling then rewound *that* song,
    /// while the queue still said the first one was playing.
    private var currentWindow: [Song] {
        guard let current = queue.current else { return [] }
        guard queue.repeatMode != .one else { return [current] }
        return [current] + queue.upcoming(windowSize - 1)
    }

    private func rebuildOutput(startPlaying: Bool, seekTo seconds: Double) {
        let window = currentWindow

        guard let current = window.first else {
            output.stop()
            isPlaying = false
            appState?.streamCache.pause()
            return
        }

        // With no server, a song that would have to be streamed can't start: on to the next
        // one on this device, rather than handing the output a stream that never comes. The
        // desktop's reconnects forever and never says it failed, so it waited there for good.
        if startPlaying, let appState, appState.isServerUnreachable, streams(current), !appState.isPlayableHere(current) {
            unreachableSongID = current.id
            if moveToPlayableHere(from: current.id) { return }
        }

        openingSongID = startPlaying && streams(current) ? current.id : nil
        output.load(window: window, startAt: seconds)
        queueChanged()

        duration = Double(current.duration ?? 0)
        elapsed = seconds
        tracker.trackChanged(to: current, duration: duration, isNewPlay: true)
        tracker.interrupted(at: seconds)
        // A new track or a new start: any try pending for the old one is moot.
        retryTask?.cancel()
        retryTask = nil

        if startPlaying {
            startOutput()
        } else {
            publishNowPlaying(force: true)
        }
    }

    /// Loads the current track into the output again, where it stopped unless that was
    /// its end. Only the output: the queue and the play tracker have not moved.
    private func reloadCurrent() {
        let window = currentWindow
        guard !window.isEmpty else { return }
        let start = elapsed > 0 && (duration <= 0 || elapsed < duration - 1) ? elapsed : 0
        output.load(window: window, startAt: start)
        elapsed = start
    }

    /// `reloadCurrent` on new players, for a track that failed or sat unopened. Loaded
    /// again on the same ones it can sit the same way: on 12-01 a download never opened on
    /// players the media server's restart had left dead, nor did the one after it, until
    /// the app was closed.
    private func reloadOnNewPlayers() {
        output.replacePlayers()
        reloadCurrent()
    }

    /// Asks the mix that is playing for more tracks before the queue runs out.
    ///
    /// Five tracks of headroom: enough that the extension's requests finish long before
    /// the music would have stopped, and late enough that a quick listen does not drag
    /// down a pile of tracks nobody will hear.
    private func topUpMixQueue() {
        guard let appState else { return }
        let remaining = queue.order.count - (queue.position + 1)
        guard remaining <= 5,
              let mix = appState.mixes.mixes.first(where: {
                  $0.title == queue.sourceDescription && $0.isExhausted != true
              })
        else { return }

        appState.mixes.extend(
            mixID: mix.id, appState: appState, scope: appState.scope.mixScope
        )
    }

    /// Keeps the preload window topped up without disturbing what is playing.
    private func refillWindow() {
        output.updateUpcoming(Array(currentWindow.dropFirst()))
        queueChanged()
    }

    /// Everything that follows the queue: the cache ahead, Autoplay's carousel, and the
    /// Guest DJ. Each is cheap when nothing it cares about moved.
    private func queueChanged() {
        planCache()
        autoplayRequested = false
        appState?.stations.queueChanged()
        appState?.autoplay.queueChanged()
        appState?.guestDJ.queueChanged()
    }

    /// A mix or a station tops itself up, so Autoplay must not cap it with a carousel.
    var isSelfExtending: Bool {
        guard let appState else { return false }
        if queue.station?.isEndless == true { return true }
        return appState.mixes.mixes.contains {
            $0.title == queue.sourceDescription && $0.isExhausted != true
        }
    }

    /// A Guest DJ's picks, where it says. Not additions for Add to Up Next.
    func insertPicks(_ songs: [Song], afterOrderIndex index: Int) {
        logCommand("add \(songs.count) picks after number \(index + 1)")
        guard !songs.isEmpty, remote == nil else { return }
        queue.insertPicks(songs, afterOrderIndex: index)
        refillWindow()
        persist()
    }

    func removeUpcoming(ids: Set<String>) {
        logCommand("remove \(ids.count) upcoming songs")
        guard !ids.isEmpty, remote == nil else { return }
        queue.removeUpcoming(ids: ids)
        refillWindow()
        persist()
    }

    /// Containers iOS cannot decode natively. Kept explicit rather than inverted from
    /// a supported list, so a container that merely lacks a MIME mapping is not
    /// needlessly transcoded.
    static func needsTranscode(_ suffix: String?) -> Bool {
        StreamingPolicy.needsTranscode(suffix)
    }

    private static func mimeType(for suffix: String?) -> String? {
        switch suffix?.lowercased() {
        case "flac": return "audio/flac"
        case "mp3": return "audio/mpeg"
        case "m4a", "aac", "mp4": return "audio/mp4"
        case "wav": return "audio/wav"
        case "aiff", "aif": return "audio/aiff"
        default: return nil
        }
    }

    // MARK: - Time and transitions

    private func tick(elapsed newElapsed: Double, isMoving: Bool) {
        guard remote == nil, video == nil else { return }
        elapsed = newElapsed
        if isMoving, isPlaying, press != nil { pressHeard() }
        // Heard: the cache can have the connection back.
        if isMoving, let opening = openingSongID, opening == queue.current?.id {
            openingSongID = nil
            planCache()
        }
        if isMoving, Date.now.timeIntervalSince(lastPositionSave) >= 10 { savePosition() }
        // Only when it changes: this runs four times a second, and an observed property
        // assigned its own value can still count as a change to whatever reads it.
        if isBuffering != output.isBuffering {
            isBuffering = output.isBuffering
            bufferingChanged()
        } else if isBuffering, let reason = output.waitingReason {
            bufferingReason = reason
        }

        // The queue's duration comes from the server and can be absent or wrong; the
        // output knows the real one once the file or stream is open.
        //
        // Adopted whenever it becomes known, not only while ours is still zero. The old
        // guard meant a track with no server duration whose length the output could not
        // determine at first stayed at 0:00 for its whole play -- the player showed
        // "6:09 of 0:00" -- and it also meant a wrong server duration could never be
        // corrected.
        if output.duration > 0, abs(output.duration - duration) > 0.5 {
            duration = output.duration
            tracker.trackChanged(to: queue.current, duration: duration)
        } else if elapsed > duration, elapsed > 0 {
            // The file is longer than anything claiming to know its length.
            //
            // The case that found this: the server says 157.4 s for one song,
            // while its own size and bitrate imply 214 s — the FLAC's STREAMINFO is wrong,
            // and AVFoundation, which decodes the actual stream, keeps playing past the
            // end. Trusting the metadata left the slider parked at 2:37 with audio still
            // going. Whatever the tags say, the position that has already been reached is
            // a lower bound on the truth.
            duration = elapsed
            tracker.trackChanged(to: queue.current, duration: duration)
        } else if duration <= 0, let known = queue.current?.duration, known > 0 {
            // Last resort, and the one that actually matters: whatever went wrong when
            // this track started, the queue still knows how long it is. Checked every
            // tick, so a duration that failed to apply once corrects itself within a
            // quarter of a second instead of reading 0:00 for the whole track.
            duration = Double(known)
            tracker.trackChanged(to: queue.current, duration: duration)
        }

        // Autoplay goes on half a minute before the end, so its first track is there in
        // time to fade or run gaplessly into, however long Sweet Fades makes the overlap.
        if !autoplayRequested, isPlaying, !queue.hasUpNext, duration > 0,
           duration - elapsed < 30, let autoplay = appState?.autoplay, autoplay.isActive {
            autoplayRequested = true
            Task { await autoplay.extend() }
        }

        // Sound again: whatever the server's trouble was, it is over.
        if isPlaying, isMoving, unreachableSongID != nil {
            unreachableSongID = nil
            retryAttempt = 0
        }
        if isPlaying, isMoving, unplayableInARow > 0 || retriedOpen != nil {
            unplayableInARow = 0
            retriedOpen = nil
            if playTrouble?.step == .retrying { playTrouble = nil }
        }

        // A stalled stream still ticks, so listening time is only credited while the
        // audio is genuinely moving.
        if isPlaying, isMoving {
            tracker.advanced(to: elapsed)
        } else {
            tracker.interrupted(at: elapsed)
        }
    }

    /// The output moved on by itself, so follow it in the logical queue.
    private func handleAdvanced(to songID: String?) {
        // A video standing in is what plays; the track waiting under it moves nothing.
        guard remote == nil, video == nil else { return }
        guard let songID, let orderIndex = queue.orderIndex(following: songID) else {
            // Ran off the end of the window -- the end of the queue, a track that could
            // not be loaded, or repeat-one reaching the end of its only track. The queue
            // decides, and the output is rebuilt from it -- loaded but not played if the
            // sleep timer was waiting for this track to end.
            if queue.advance() {
                let stops = appState?.sleepTimer.trackDidFinish(next: queue.current) == true
                rebuildOutput(startPlaying: !stops, seekTo: 0)
            } else if let autoplay = appState?.autoplay, autoplay.isActive {
                // The end came before Autoplay's tracks did — a short last track, or a
                // slow server. Wait for them rather than stopping. Not only with an option
                // already selected: `extend` works the options out when they are not
                // ready, and stops by itself if Silence was chosen.
                //
                // Unless something else is put on while it waits -- an album tapped in
                // the silence, which can be a minute with the server out of reach. That
                // was the later choice: moving on would skip its first track, and giving
                // up would pause it.
                let generation = playGeneration
                Task {
                    let added = await autoplay.extend()
                    guard playGeneration == generation, remote == nil else { return }
                    if added, queue.advance() {
                        let stops = appState?.sleepTimer.trackDidFinish(next: queue.current) == true
                        rebuildOutput(startPlaying: !stops, seekTo: 0)
                    } else {
                        appState?.sleepTimer.trackDidFinish(next: nil)
                        pause()
                    }
                }
            } else {
                appState?.sleepTimer.trackDidFinish(next: nil)
                pause()
            }
            return
        }

        let stops = appState?.sleepTimer.trackDidFinish(next: queue.tracks[queue.order[orderIndex]]) == true
        topUpMixQueue()
        // Played to the end: there is nothing to come back to.
        if let finished = queue.current { appState?.resume.clear(songID: finished.id) }
        resumeNotice = nil

        queue.position = orderIndex
        duration = output.duration > 0 ? output.duration : Double(queue.current?.duration ?? 0)
        elapsed = 0
        tracker.trackChanged(to: queue.current, duration: duration, isNewPlay: true)
        refillWindow()
        publishNowPlaying(force: true)
        persist()
        // It would not open while it waited, and is what plays now: it is seen to now.
        if failedAhead.remove(songID) != nil, !output.holdsCurrent {
            handleCouldNotOpen(songID: songID, movedOn: false)
        }

        // End of track or end of album: the next track has just begun, so stop at its
        // very start, and a later play starts it from the top.
        if stops {
            pause()
            seek(to: 0)
        }
    }

    /// The output could not fetch the current track: the server did not answer.
    ///
    /// Moving on would fail the same way down the queue. A server outage once worked
    /// through four tracks a minute apart and then sat on "Playing" in silence. So it
    /// pauses on this track, says why, and tries it again a few times before leaving it
    /// to the play button.
    private func handleUnreachable(songID: String) {
        // Not while a video stands in: the track is not what is playing, and pausing here
        // would pause the video. Switching back to it reloads it then.
        guard remote == nil, video == nil, let current = queue.current, current.id == songID else { return }
        if unreachableSongID != songID { retryAttempt = 0 }
        unreachableSongID = songID
        let title = current.title

        // Loaded paused — a restore at launch — so nothing was asked for yet.
        guard isPlaying else {
            Task { await Diagnostics.shared.record("playback", "\(title): server unreachable, holding it") }
            return
        }
        // With no server, though, a song on this device further down the queue plays where
        // this one can't: downloaded, or in the stream cache. The music goes on.
        if appState?.isServerUnreachable == true, moveToPlayableHere(from: songID) { return }
        Task { await Diagnostics.shared.record("playback", "\(title): server unreachable, holding it") }
        // Not known to be silent yet: a quick question, and on to a song here if it is.
        if appState?.isServerUnreachable == false {
            let generation = playGeneration
            Task { [weak self] in
                guard let self, let appState, !(await appState.serverAnswersQuickly()),
                      playGeneration == generation, unreachableSongID == songID, queue.current?.id == songID
                else { return }
                moveToPlayableHere(from: songID)
            }
        }
        output.pause()
        isPlaying = false
        tracker.interrupted(at: elapsed)
        session.noteIsPlaying(false)
        publishNowPlaying(force: true)
        persist()

        guard retryAttempt < Self.retryDelays.count else { return }
        let delay = Self.retryDelays[retryAttempt]
        retryAttempt += 1
        retryTask?.cancel()
        retryTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(delay))
            guard let self, !Task.isCancelled, remote == nil,
                  unreachableSongID == songID, queue.current?.id == songID
            else { return }
            play(handingOff: false)
        }
    }

    /// The server stopped answering. A song still waiting for its stream to open won't get
    /// it: on to one on this device. One already playing keeps what it has buffered, and a
    /// stream that gives out partway is `handleFailedMidTrack`'s.
    func serverWentSilent() {
        guard remote == nil, video == nil, isPlaying, let appState, let current = queue.current,
              openingSongID == current.id, !appState.isPlayableHere(current) else { return }
        unreachableSongID = current.id
        moveToPlayableHere(from: current.id)
    }

    /// The next song in the queue that plays with no server, started; when there is none
    /// left, what Autoplay puts on from this device (`AutoplayService.extend`), once it has.
    /// True when it moved on at once.
    @discardableResult
    private func moveToPlayableHere(from songID: String) -> Bool {
        guard let appState else { return false }
        func nextHere() -> Int? {
            ((queue.position + 1)..<queue.order.count).first { appState.isPlayableHere(queue.tracks[queue.order[$0]]) }
        }
        func play(_ index: Int) {
            let from = queue.current?.title ?? songID
            let next = queue.tracks[queue.order[index]]
            let passed = index - queue.position - 1
            Task {
                await Diagnostics.shared.record("playback", "“\(from)” can't be reached: on to “\(next.title)”, which is on this device"
                    + (passed > 0 ? ", past \(passed) that aren't" : ""))
            }
            unreachableSongID = nil
            retryTask?.cancel()
            queue.jump(toOrderIndex: index)
            rebuildOutput(startPlaying: true, seekTo: 0)
        }
        if let index = nextHere() {
            play(index)
            return true
        }
        guard appState.autoplay.isActive else { return false }
        let generation = playGeneration
        Task { [weak self] in
            guard let self, await appState.autoplay.extend(), playGeneration == generation,
                  queue.current?.id == songID, unreachableSongID == songID, let index = nextHere()
            else { return }
            play(index)
        }
        return false
    }

    /// When the last tries at a track that gave out partway were made: two in two minutes,
    /// then it is let go, so a track that cannot be played does not hold the queue.
    private var midTrackRetries: [Date] = []

    /// A streamed track gave out partway and the output moved past it: go back to it and
    /// play on from where it stopped, as a skip nobody asked for is worse than a pause.
    ///
    /// The failure can be reported before or just after the output's own move to the next
    /// track, so the song is looked for as the current one, then as the one just left.
    private func handleFailedMidTrack(songID: String, at position: Double) {
        guard remote == nil, video == nil, isPlaying, let wanted = queue.tracks.first(where: { $0.id == songID }) else { return }
        let length = Double(wanted.duration ?? 0)
        // At its very end there is nothing left to hear: moving on was right.
        guard length <= 0 || position < length - 3 else { return }

        let index: Int
        if queue.current?.id == songID {
            index = queue.position
        } else if queue.position > 0, queue.tracks[queue.order[queue.position - 1]].id == songID, elapsed < 10 {
            index = queue.position - 1
        } else {
            return
        }
        midTrackRetries.removeAll { Date.now.timeIntervalSince($0) > 120 }
        let title = wanted.title
        guard midTrackRetries.count < 2 else {
            Task { await Diagnostics.shared.record("playback", "“\(title)” gave out again, letting it go") }
            return
        }
        midTrackRetries.append(.now)
        let at = Diagnostics.duration(position)
        Task { await Diagnostics.shared.record("playback", "“\(title)” gave out at \(at), playing it again from there") }

        queue.position = index
        let window = currentWindow
        output.load(window: window, startAt: position)
        queueChanged()
        duration = Double(wanted.duration ?? 0)
        elapsed = position
        // Still the queue's current track: the same play goes on.
        tracker.trackChanged(to: wanted, duration: duration)
        tracker.interrupted(at: position)
        startOutput()
        persist()
    }

    /// A track would not open. Not the server's silence -- that is `handleUnreachable`'s,
    /// and goes to it when the quick question goes unanswered too -- but a song the server
    /// answered for with something that would not play. On the phone it sat on "playing",
    /// the clock still, with nothing said; on the desktop it was skipped without a word.
    /// Now it is asked for once more, then gone past with a word on the player, and after
    /// `unplayableLimit` in a row it stops rather than working through the queue.
    ///
    /// `retried` when it has been asked for again already (`watchOpening`).
    private func handleCouldNotOpen(songID: String, movedOn: Bool, retried: Bool = false) {
        guard remote == nil, video == nil else { return }
        if movedOn {
            let title = queue.tracks.first { $0.id == songID }?.title ?? "A song"
            wentPast(songID: songID, title: title, movedOn: true)
            return
        }
        guard let current = queue.current else { return }
        guard current.id == songID else {
            failedAhead.insert(songID)
            return
        }
        // Loaded paused, at launch: play loads it again (`holdsCurrent`).
        guard isPlaying else { return }
        guard let appState else {
            couldNotPlayCurrent(retried: retried)
            return
        }
        let generation = playGeneration
        Task { [weak self] in
            let answers = appState.isServerUnreachable ? false : await appState.serverAnswersQuickly()
            guard let self, remote == nil, playGeneration == generation, isPlaying, queue.current?.id == songID
            else { return }
            if answers {
                couldNotPlayCurrent(retried: retried)
            } else {
                handleUnreachable(songID: songID)
            }
        }
    }

    /// The song playing would not open, and the server answers: once more, then on.
    private func couldNotPlayCurrent(retried: Bool) {
        guard let current = queue.current else { return }
        guard retried || retriedOpen == current.id else {
            retriedOpen = current.id
            let line = "“\(current.title)” (\(current.id)) would not open: asking for it once more"
            Task { await Diagnostics.shared.record("playback", line) }
            playTrouble = PlayTrouble(songID: current.id, title: current.title, step: .retrying)
            reloadOnNewPlayers()
            startOutput()
            return
        }
        wentPast(songID: current.id, title: current.title, movedOn: false)
    }

    /// Past a song that would not play -- or, the `unplayableLimit`th in a row, stopped:
    /// every song failing is the server's trouble or the network's, and going on would
    /// only work through the queue.
    private func wentPast(songID: String, title: String, movedOn: Bool) {
        unplayableInARow += 1
        retriedOpen = nil
        if unplayableInARow >= Self.unplayableLimit {
            let count = unplayableInARow
            Task { await Diagnostics.shared.record("playback", "“\(title)” (\(songID)) would not play either: \(count) in a row, stopping") }
            let here = queue.current ?? Song(id: songID, title: title)
            playTrouble = PlayTrouble(songID: here.id, title: here.title, step: .stopped)
            unplayableInARow = 0
            output.pause()
            isPlaying = false
            tracker.interrupted(at: elapsed)
            session.noteIsPlaying(false)
            publishNowPlaying(force: true)
            persist()
            return
        }
        Task { await Diagnostics.shared.record("playback", "“\(title)” (\(songID)) would not play: on to the next") }
        playTrouble = PlayTrouble(songID: songID, title: title, step: .skipped)
        // The desktop's output has joined the next one on already.
        guard !movedOn else { return }
        if queue.advance() {
            rebuildOutput(startPlaying: true, seekTo: 0)
        } else {
            continueIntoAutoplay()
        }
    }

    private func clearTrouble() {
        playTrouble = nil
        retriedOpen = nil
        unplayableInARow = 0
        failedAhead = []
    }

    /// When the players were last replaced, so one restart is handled once.
    private var lastMediaReset: Date?

    /// The system's media services restarted, and every player made before is dead: make
    /// new ones and load the current track again where it was, playing if it was.
    ///
    /// A track's own failure can come while the media server is still starting again, and
    /// players made then are dead too. On 12-01, the AirPods going, one made new players at
    /// once, a system notice in the next five seconds would have been taken for the same
    /// restart, and nothing played until the app was closed. So the system's notice always
    /// makes new players; only the tracks' failures, one for each in the window, are taken
    /// once.
    private func mediaServicesWereReset(bySystem: Bool) {
        if !bySystem, let lastMediaReset, Date.now.timeIntervalSince(lastMediaReset) < 5 { return }
        lastMediaReset = .now
        let title = queue.current?.title ?? "nothing"
        let playing = isPlaying
        let told = bySystem ? "the system said so" : "a track failed for it"
        Task {
            await Diagnostics.shared.record(
                "audio", "the system's media services restarted (\(told)): new players, “\(title)” loaded again\(playing ? ", playing" : "")"
            )
        }
        output.replacePlayers()
        guard remote == nil else { return }
        reloadCurrent()
        if playing { startOutput() }
    }

    // MARK: - Now Playing

    private func publishNowPlaying(force: Bool) {
        guard let song = videoSong ?? queue.current else {
            nowPlaying.clear()
            return
        }

        nowPlaying.update(
            song: song,
            elapsed: elapsed,
            duration: duration > 0 ? duration : Double(song.duration ?? 0),
            isPlaying: isPlaying,
            speed: speed,
            queueIndex: queue.position,
            queueCount: queue.order.count,
            canGoNext: canGoNext
        )

        if let artwork = appState?.artwork {
            let id = song.coverArt
            let songID = song.id
            Task { @MainActor in
                guard let image = await artwork.image(for: id, size: .full) else { return }
                // Two guards, both needed. The song id lets `update` tell whether the
                // artwork it already has belongs to the track being published -- passing
                // nil made it clear and re-fetch the artwork on every play/pause, which
                // is a visible blink on the lock screen. And a fetch that started for
                // the previous track must not land on this one.
                guard queue.current?.id == songID else { return }
                nowPlaying.setArtwork(image, songID: songID)
            }
            // The next two tracks' covers too, at the player's size and the rows', so a
            // skip lands on its artwork rather than on a grey square that fills in.
            let coming = queue.upcoming(2).map(\.coverArt)
            artwork.prefetch(coming, size: .full)
            artwork.prefetch(coming, size: .thumb)
        }
    }

    // MARK: - Persistence

    /// Debounced, plus forced on the transitions that matter. Backgrounding does not
    /// kill the app while audio plays; the real risks are termination while paused
    /// and crashes.
    private func persist() {
        // The queue on screen is the other device's; this one's is already on disk. And
        // the time on screen while a search result is watched is the video's, not the song's.
        guard remote == nil, videoSong == nil else { return }
        saveTask?.cancel()
        let snapshot = QueueSnapshot(queue: queue, positionSeconds: elapsed, savedAt: .now)
        lastSavedAt = snapshot.savedAt
        saveTask = Task { [store] in
            try? await Task.sleep(for: .seconds(2))
            guard !Task.isCancelled else { return }
            await store.save(snapshot)
        }
        // Debounced inside QueueSync, so this is safe on every transition.
        appState?.queueSync.push(queue: queue, elapsed: elapsed)
    }

    @ObservationIgnored private var lastPositionSave = Date.distantPast

    /// The position on disk, at most ten seconds old, while a track plays. Saved before
    /// only at transitions and on going to the background, so a force-quit, which gives
    /// no warning, brought the song back at the start.
    /// Locally only: the server's copy follows the transitions as before.
    private func savePosition() {
        lastPositionSave = .now
        // A debounced save still waiting holds an older snapshot.
        saveTask?.cancel()
        saveTask = nil
        let snapshot = QueueSnapshot(queue: queue, positionSeconds: elapsed, savedAt: .now)
        lastSavedAt = snapshot.savedAt
        Task { [store] in await store.save(snapshot) }
        // And on the server now and then, for a device that cannot ask this one.
        if videoSong == nil, let appState {
            appState.queueSync.pushPlace(queue: queue, elapsed: elapsed, network: appState.reachability.network)
        }
    }

    func persistNow(uploading: Bool = true) {
        guard remote == nil else { return }
        // A debounced save still waiting holds an older snapshot, and would land on top
        // of this one.
        saveTask?.cancel()
        saveTask = nil
        let snapshot = QueueSnapshot(queue: queue, positionSeconds: elapsed, savedAt: .now)
        lastSavedAt = snapshot.savedAt
        Task { [store] in await store.save(snapshot) }
        if uploading { appState?.queueSync.pushNow(queue: queue, elapsed: elapsed) }
    }

    /// Restores the previous queue **paused**. Auto-playing on launch is hostile.
    func restore() async {
        guard let snapshot = await store.load(), !snapshot.queue.isEmpty else { return }
        lastSavedAt = snapshot.savedAt
        queue = snapshot.queue
        let title = queue.current?.title ?? "?"
        let line = "restored the queue: #\(queue.position + 1) of \(queue.order.count), “\(title)” at \(LogReport.clock(snapshot.positionSeconds)), saved \(Diagnostics.duration(Date.now.timeIntervalSince(snapshot.savedAt))) ago"
        Task { await Diagnostics.shared.record("playback", line) }
        rebuildOutput(startPlaying: false, seekTo: snapshot.positionSeconds)
    }
}
