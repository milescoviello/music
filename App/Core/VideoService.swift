import Foundation
import Observation

@MainActor
@Observable
final class VideoService: VideoStandIn {
    enum Lookup: Equatable, Sendable {
        case looking
        case found(VideoClient.Match)
        case unavailable
        case failed

        var video: VideoClient.Video? {
            if case let .found(match) = self { return match.video }
            return nil
        }
    }

    enum Showing: Equatable, Sendable {
        case song
        case loading
        case video
        case noVideo
        case failed(String)
    }

    struct Progress: Equatable, Sendable {
        var elapsed: Double = 0
        var duration: Double = 0
        var isPlaying = false
        var isWaiting = false
    }

    private static let wantsVideoKey = "video.wantsVideo"
    private static let qualityKey = "video.quality"

    private(set) var wantsVideo: Bool {
        didSet { UserDefaults.standard.set(wantsVideo, forKey: Self.wantsVideoKey) }
    }
    var quality: VideoQuality {
        didSet {
            guard quality != oldValue else { return }
            UserDefaults.standard.set(quality.rawValue, forKey: Self.qualityKey)
            engine.quality = quality
            if isElsewhere {
                engine.stop()
                keepPictureInTime()
            } else if let video = current, engine.isOpen {
                engine.open(videoID: video.id, client: client, at: progress.elapsed, playing: progress.isPlaying)
            }
        }
    }
    private(set) var showing: Showing = .song
    private(set) var lookups: [String: Lookup] = [:]
    private(set) var watching: VideoClient.Video?
    private(set) var isWatchingMinimized = false
    private(set) var current: VideoClient.Video?
    private(set) var progress = Progress()
    private(set) var watchError: String?

    let engine = VideoEngine()

    @ObservationIgnored private weak var appState: AppState?
    private var songID: String?
    private var elsewhereSongID: String?
    @ObservationIgnored private var offset: Double = 0
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var lookupTasks: [String: Task<Lookup, Never>] = [:]
    @ObservationIgnored private var afterWatching: (songVideo: Bool, playing: Bool, position: Double)?

    init() {
        wantsVideo = UserDefaults.standard.bool(forKey: Self.wantsVideoKey)
        quality = VideoQuality(rawValue: UserDefaults.standard.integer(forKey: Self.qualityKey)) ?? .auto
        engine.quality = quality
    }

    func configure(appState: AppState) {
        self.appState = appState
        engine.onProgress = { [weak self] progress in self?.engineProgressed(progress) }
        engine.onEnd = { [weak self] in self?.engineEnded() }
        engine.onFailure = { [weak self] message in self?.engineFailed(message) }
        // After the redraw that shows the picture, which must not change what it reads.
        engine.onShown = { [weak self] in Task { self?.followElsewhere() } }
        #if os(iOS)
        engine.onRestore = { [weak self] in self?.expandWatching() }
        #endif
    }

    var client: VideoClient {
        VideoClient(configuration: appState?.sonic.configuration ?? .unconfigured)
    }

    var isReachable: Bool { appState?.sonic.status != nil }
    var isAvailable: Bool { isReachable && appState?.player.remote == nil }

    var isStandingIn: Bool { songID != nil }
    private var isElsewhere: Bool { elsewhereSongID != nil }

    func soundDescription(for song: Song) -> String? {
        songID == song.id && showing == .video && !isElsewhere ? "Video · YouTube audio" : nil
    }

    func lookup(for song: Song) -> Lookup? { lookups[song.id] }

    @discardableResult
    func find(_ song: Song, warm: Bool = true) async -> Lookup {
        if let known = lookups[song.id], known != .looking, known != .failed { return known }
        if let running = lookupTasks[song.id] { return await running.value }
        lookups[song.id] = .looking
        let client = client
        let artist = song.artist ?? ""
        let title = song.title
        let duration = song.duration.map(Double.init)
        let task = Task<Lookup, Never> {
            do {
                let match = try await client.match(artist: artist, title: title, duration: duration, warm: warm)
                return match.video == nil ? .unavailable : .found(match)
            } catch {
                await Diagnostics.shared.record("video", "lookup failed: \(error.localizedDescription)")
                return .failed
            }
        }
        lookupTasks[song.id] = task
        let answer = await task.value
        lookupTasks[song.id] = nil
        lookups[song.id] = answer
        return answer
    }

    func prepare(_ song: Song) async {
        guard isReachable else { return }
        await find(song)
        if wantsVideo, let next = appState?.player.queue.upcoming(1).first {
            await find(next)
        }
    }

    func setWantsVideo(_ on: Bool) {
        guard on != wantsVideo else { return }
        if on {
            guard isReachable, let player = appState?.player, let song = player.currentSong else { return }
            wantsVideo = true
            if player.remote == nil {
                show(song, at: player.elapsed, playing: player.isPlaying)
            } else {
                followElsewhere()
            }
        } else {
            wantsVideo = false
            if isElsewhere {
                stopFollowing()
            } else {
                backToSong(play: nil)
            }
        }
        appState?.player.videoModeChanged()
    }

    private func show(_ song: Song, at seconds: Double, playing: Bool) {
        guard let player = appState?.player else { return }
        elsewhereSongID = nil
        letGo(showing: .loading)
        let generation = generation
        songID = song.id
        progress = Progress(elapsed: seconds, duration: Double(song.duration ?? 0), isPlaying: playing, isWaiting: true)
        // Taken over before the lookup, so the track is not heard while it runs.
        player.beginVideo(self)
        player.mirrorVideo(elapsed: seconds, duration: Double(song.duration ?? 0), isPlaying: playing, isBuffering: true)

        Task {
            let lookup = await find(song)
            guard self.generation == generation, songID == song.id else { return }
            // Read now, not when asked: a pause while the video was being found counts.
            let playingNow = player.isPlaying
            guard case let .found(match) = lookup, let video = match.video else {
                letGo(showing: Self.reasonForNone(lookup))
                player.endVideo(resumingAt: seconds, play: playingNow)
                return
            }
            offset = match.offset
            current = video
            showing = .video
            engine.open(videoID: video.id, client: client, at: max(0, seconds + match.offset), playing: playingNow)
        }
    }

    private static func reasonForNone(_ lookup: Lookup) -> Showing {
        lookup == .failed ? .failed("Couldn't reach the video service.") : .noVideo
    }

    private func letGo(showing next: Showing) {
        generation += 1
        engine.stop()
        songID = nil
        current = nil
        progress = Progress()
        showing = next
    }

    private func backToSong(play: Bool?) {
        guard songID != nil else {
            generation += 1
            showing = .song
            return
        }
        let wasPlaying = appState?.player.isPlaying ?? false
        let position = songPosition
        letGo(showing: .song)
        appState?.player.endVideo(resumingAt: position, play: play ?? wasPlaying)
    }

    private var songPosition: Double {
        showing == .video ? max(0, progress.elapsed - offset) : (appState?.player.elapsed ?? 0)
    }

    /// The player has already let go of what stood in for the last song, and holds this one's track silent while
    /// video mode is on (`setVideoMode`), so nothing here hands a track back: a video shows, or the track's own
    /// play takes over when there is none.
    func followTrack(_ song: Song?, at seconds: Double, playing: Bool) {
        elsewhereSongID = nil
        if watching != nil {
            engine.stop()
            watching = nil
            isWatchingMinimized = false
            #if os(iOS)
            engine.wantsPictureInPicture = false
            #endif
            current = nil
            watchError = nil
            progress = Progress()
            afterWatching = nil
        }
        guard let song, wantsVideo, isAvailable else {
            if songID != nil {
                log("the track plays itself again")
            }
            letGo(showing: .song)
            return
        }
        log("“\(song.title)” (\(song.id)): its video in the track's place, from \(Int(seconds)) s")
        show(song, at: seconds, playing: playing)
    }

    func takeOverPlay(_ song: Song, at seconds: Double) {
        guard wantsVideo, isAvailable, watching == nil else {
            appState?.player.endVideo(resumingAt: nil, play: true)
            return
        }
        log("“\(song.title)” (\(song.id)): its video in the track's place, from \(Int(seconds)) s")
        show(song, at: seconds, playing: true)
    }

    var isVideoMode: Bool { wantsVideo && isAvailable && watching == nil }

    func playerWentRemote() {
        guard !isElsewhere else { return }
        watching = nil
        afterWatching = nil
        letGo(showing: .song)
    }

    func followElsewhere() {
        guard let player = appState?.player, player.remote != nil, wantsVideo, isReachable, watching == nil,
              let song = player.currentSong
        else {
            stopFollowing()
            return
        }
        if elsewhereSongID != song.id { openPicture(of: song) }
        keepPictureInTime()
    }

    private func stopFollowing() {
        guard isElsewhere else { return }
        elsewhereSongID = nil
        letGo(showing: .song)
    }

    private func openPicture(of song: Song) {
        elsewhereSongID = song.id
        letGo(showing: .loading)
        let generation = generation
        songID = song.id
        Task {
            let lookup = await find(song)
            guard self.generation == generation else { return }
            guard case let .found(match) = lookup, let video = match.video else {
                letGo(showing: Self.reasonForNone(lookup))
                return
            }
            offset = match.offset
            current = video
            showing = .video
            log("“\(song.title)” (\(song.id)): its video without sound, in time with the device playing it")
            keepPictureInTime()
        }
    }

    private func keepPictureInTime() {
        guard let player = appState?.player, let remote = player.remote, let video = current else { return }
        showPlaceElsewhere(isWaiting: progress.isWaiting)
        guard engine.isShown else {
            if engine.wantsPlaying { engine.pause() }
            return
        }
        remote.keepExact()
        let place = remote.elapsedNow + offset
        let plays = player.isPlaying && !player.isBuffering
        if engine.isOpen {
            engine.follow(place: place, playing: plays, speed: player.speed)
        } else {
            engine.open(videoID: video.id, client: client, at: max(0, place), playing: plays, silent: true)
        }
    }

    private func showPlaceElsewhere(isWaiting: Bool) {
        guard let player = appState?.player else { return }
        let next = Progress(elapsed: player.elapsed, duration: player.duration,
                            isPlaying: player.isPlaying, isWaiting: isWaiting)
        if next != progress { progress = next }
    }

    private func log(_ line: String) {
        Task { await Diagnostics.shared.record("video", line) }
    }

    func candidates(for song: Song, query: String? = nil) async -> [VideoClient.Video] {
        let typed = query?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if let id = VideoClient.videoID(fromLink: typed) {
            if let streams = try? await client.streams(videoID: id) {
                return [VideoClient.Video(id: id, title: streams.title, channel: streams.channel, duration: streams.duration)]
            }
            return [VideoClient.Video(id: id, title: "YouTube video \(id)", channel: "")]
        }
        let text = typed.isEmpty ? [song.artist, song.title].compactMap { $0 }.joined(separator: " ") : typed
        return (try? await client.search(text, limit: 15)) ?? []
    }

    func choose(_ video: VideoClient.Video, for song: Song) async -> Bool {
        guard let match = try? await client.choose(video, artist: song.artist ?? "", title: song.title) else {
            return false
        }
        lookups[song.id] = .found(match)
        reloadIfShowing(song)
        return true
    }

    func useAutomatic(for song: Song) async -> Bool {
        guard (try? await client.useAutomatic(artist: song.artist ?? "", title: song.title)) != nil else {
            return false
        }
        lookups[song.id] = nil
        await find(song)
        reloadIfShowing(song)
        return true
    }

    private func reloadIfShowing(_ song: Song) {
        guard let player = appState?.player, player.currentSong?.id == song.id, wantsVideo, isReachable,
              watching == nil
        else { return }
        guard player.remote == nil else {
            elsewhereSongID = nil
            followElsewhere()
            return
        }
        let seconds = songID == song.id ? songPosition : player.elapsed
        let playing = player.isPlaying
        songID = nil
        show(song, at: seconds, playing: playing)
    }

    func search(_ query: String) async -> [VideoClient.Video]? {
        guard isAvailable else { return nil }
        return try? await client.search(query, limit: 15)
    }

    func watch(_ video: VideoClient.Video) {
        guard let player = appState?.player, player.remote == nil else { return }
        if watching != nil { finishWatching(resume: false) }
        let songVideo = songID != nil
        let playing = player.isPlaying
        let position = songVideo ? songPosition : player.elapsed
        if songVideo {
            letGo(showing: .song)
            player.endVideo(resumingAt: position, play: false)
        } else if playing {
            player.pause()
        }
        afterWatching = (songVideo, playing, position)

        generation += 1
        watching = video
        isWatchingMinimized = false
        #if os(iOS)
        engine.wantsPictureInPicture = true
        #endif
        current = video
        watchError = nil
        offset = 0
        progress = Progress(duration: video.duration ?? 0, isPlaying: true, isWaiting: true)
        // A stand-in too, so the lock screen and headphones drive the video, not the paused music underneath --
        // shown there as the video, and never counted as a play.
        player.beginVideo(self, showing: Song(
            id: "youtube:\(video.id)", title: video.title, artist: video.channel,
            duration: video.duration.map { Int($0.rounded()) }
        ))
        engine.open(videoID: video.id, client: client, at: 0, playing: true)
    }

    func stopWatching() {
        finishWatching(resume: true)
    }

    func minimizeWatching() {
        guard watching != nil else { return }
        isWatchingMinimized = true
    }

    func expandWatching() {
        guard watching != nil else { return }
        isWatchingMinimized = false
    }

    private func finishWatching(resume: Bool) {
        guard watching != nil else { return }
        generation += 1
        engine.stop()
        watching = nil
        isWatchingMinimized = false
        #if os(iOS)
        engine.wantsPictureInPicture = false
        #endif
        current = nil
        watchError = nil
        progress = Progress()
        let back = afterWatching
        afterWatching = nil
        guard let player = appState?.player else { return }
        player.endVideo(resumingAt: back?.position, play: false)
        guard resume, let back else { return }
        if back.songVideo, wantsVideo, isAvailable, let song = player.currentSong {
            show(song, at: back.position, playing: back.playing)
        } else if back.playing {
            player.play()
        }
    }

    func togglePlayPause() {
        progress.isPlaying ? pause() : play()
    }

    func skip(by seconds: Double) {
        seek(to: min(max(0, progress.elapsed + seconds), max(0, progress.duration - 1)))
    }

    func play() {
        engine.play()
    }

    func pause() {
        engine.pause()
    }

    func seek(to seconds: Double) {
        engine.seek(to: seconds)
        progress.elapsed = seconds
    }

    private func engineProgressed(_ update: VideoEngine.Progress) {
        if isElsewhere {
            showPlaceElsewhere(isWaiting: update.isWaiting)
            return
        }
        let next = Progress(elapsed: update.elapsed, duration: update.duration,
                            isPlaying: update.isPlaying, isWaiting: update.isWaiting)
        if next != progress { progress = next }
        if songID != nil || watching != nil {
            appState?.player.mirrorVideo(elapsed: update.elapsed, duration: update.duration,
                                         isPlaying: update.isPlaying, isBuffering: update.isWaiting)
        }
    }

    private func engineEnded() {
        if watching != nil {
            progress.isPlaying = false
            appState?.player.mirrorVideo(elapsed: progress.elapsed, duration: progress.duration,
                                         isPlaying: false, isBuffering: false)
            return
        }
        guard songID != nil, !isElsewhere, let player = appState?.player else { return }
        let before = player.currentSong?.id
        player.videoFinished()
        // Repeat one, or the same song again: there is no change of song to follow, so its video starts over.
        if player.currentSong?.id == before, songID == before, player.isPlaying {
            engine.seek(to: offset)
            engine.play()
        }
    }

    private func engineFailed(_ message: String) {
        log("playback failed: \(message)")
        if watching != nil {
            watchError = message
            progress.isPlaying = false
            progress.isWaiting = false
            appState?.player.mirrorVideo(elapsed: progress.elapsed, duration: progress.duration,
                                         isPlaying: false, isBuffering: false)
            return
        }
        guard songID != nil, let song = appState?.player.currentSong else { return }
        let position = songPosition
        let playing = appState?.player.isPlaying ?? false
        lookups[song.id] = .failed
        letGo(showing: .failed(message))
        if !isElsewhere { appState?.player.endVideo(resumingAt: position, play: playing) }
    }
}

@MainActor
protocol VideoStandIn: AnyObject {
    func play()
    func pause()
    func seek(to seconds: Double)
}
