import AVFoundation
import AVKit
import UIKit

/// iOS pauses a player whose picture is on screen when the app leaves it, so the surfaces let go of the player then
/// and the sound plays on, unless the picture floats on as Picture in Picture.
@MainActor
final class VideoEngine {
    struct Progress: Equatable, Sendable {
        var elapsed: Double
        var duration: Double
        var isPlaying: Bool
        var isWaiting: Bool
    }

    var onProgress: ((Progress) -> Void)?
    var onEnd: (() -> Void)?
    var onFailure: ((String) -> Void)?
    var onRestore: (() -> Void)?
    var onShown: (() -> Void)?

    var wantsPictureInPicture = false {
        didSet { updatePictureInPicture() }
    }

    let player = AVPlayer()

    private(set) var wantsPlaying = false
    private(set) var isSilent = false
    private var seeksUnderway = 0
    var sync = PictureSync()
    private var pendingSeek: Double?
    private var itemObservations: [NSKeyValueObservation] = []
    private var itemNotifications: [NSObjectProtocol] = []
    private var timeObserver: Any?
    private var statusObservation: NSKeyValueObservation?
    private var surfaces: [WeakLayer] = []
    private var isInBackground = false
    private var pictureInPicture: AVPictureInPictureController?
    private let pictureInPictureDelegate = PictureInPictureDelegate()

    private struct WeakLayer {
        weak var layer: AVPlayerLayer?
    }

    init() {
        player.automaticallyWaitsToMinimizeStalling = true
        player.allowsExternalPlayback = true
        player.preventsDisplaySleepDuringVideoPlayback = true
        pictureInPictureDelegate.restore = { [weak self] in self?.onRestore?() }
        pictureInPictureDelegate.note = { line in Task { await Diagnostics.shared.record("video", line) } }
        timeObserver = player.addPeriodicTimeObserver(
            forInterval: CMTime(value: 1, timescale: 4), queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.report() }
        }
        // KVO may call it from any thread.
        statusObservation = player.observe(\.timeControlStatus) { @Sendable [weak self] _, _ in
            Task { @MainActor in self?.report() }
        }
        let center = NotificationCenter.default
        _ = center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.enteredBackground(true) }
        }
        _ = center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.enteredBackground(false) }
        }
    }

    var isOpen: Bool { player.currentItem != nil }
    var isShown: Bool { !isInBackground && surfaces.contains { $0.layer != nil } }

    var steadyPosition: Double? {
        guard let item = player.currentItem, item.status == .readyToPlay, pendingSeek == nil, seeksUnderway == 0,
              player.timeControlStatus != .waitingToPlayAtSpecifiedRate
        else { return nil }
        let seconds = player.currentTime().seconds
        return seconds.isFinite ? seconds : nil
    }

    var length: Double? {
        guard let seconds = player.currentItem?.duration.seconds, seconds.isFinite, seconds > 0 else { return nil }
        return seconds
    }

    var quality: VideoQuality = .auto

    func open(videoID: String, client: VideoClient, at seconds: Double, playing: Bool, silent: Bool = false) {
        stop()
        isSilent = silent
        player.isMuted = silent
        guard let url = client.masterURL(videoID: videoID, quality: quality, sound: !silent) else {
            onFailure?("The video service's address is not valid.")
            return
        }
        let item = AVPlayerItem(url: url)
        let itemID = ObjectIdentifier(item)
        itemObservations.append(item.observe(\.status) { @Sendable [weak self] item, _ in
            let status = item.status
            let message = item.error.map(Diagnostics.describe)
            Task { @MainActor in self?.statusChanged(itemID, status, message) }
        })
        let center = NotificationCenter.default
        itemNotifications.append(center.addObserver(
            forName: AVPlayerItem.didPlayToEndTimeNotification, object: item, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.ended() }
        })
        itemNotifications.append(center.addObserver(
            forName: AVPlayerItem.failedToPlayToEndTimeNotification, object: item, queue: .main
        ) { [weak self] note in
            let message = (note.userInfo?[AVPlayerItemFailedToPlayToEndTimeErrorKey] as? Error)
                .map(Diagnostics.describe) ?? "The video stopped."
            MainActor.assumeIsolated { self?.fail(message) }
        })
        pendingSeek = seconds > 0.5 ? seconds : nil
        wantsPlaying = playing
        player.replaceCurrentItem(with: item)
        if playing { player.play() }
        report()
    }

    func play() {
        wantsPlaying = true
        guard isOpen else { report(); return }
        player.play()
        report()
    }

    func pause() {
        wantsPlaying = false
        player.pause()
        report()
    }

    func seek(to seconds: Double) {
        guard let item = player.currentItem, item.status == .readyToPlay else {
            pendingSeek = seconds
            report()
            return
        }
        let time = CMTime(seconds: max(0, seconds), preferredTimescale: 600)
        let tolerance = CMTime(value: 1, timescale: 4)
        let id = ObjectIdentifier(item)
        seeksUnderway += 1
        player.seek(to: time, toleranceBefore: tolerance, toleranceAfter: tolerance) { @Sendable [weak self] _ in
            Task { @MainActor in self?.seekEnded(on: id) }
        }
        report()
    }

    private func seekEnded(on id: ObjectIdentifier) {
        guard let item = player.currentItem, ObjectIdentifier(item) == id else { return }
        seeksUnderway -= 1
    }

    func setRate(_ rate: Float) {
        guard abs(player.defaultRate - rate) > 0.001 else { return }
        player.defaultRate = rate
        if player.rate > 0 { player.rate = rate }
    }

    func stop() {
        player.pause()
        for observation in itemObservations { observation.invalidate() }
        itemObservations.removeAll()
        for token in itemNotifications { NotificationCenter.default.removeObserver(token) }
        itemNotifications.removeAll()
        player.replaceCurrentItem(with: nil)
        wantsPlaying = false
        pendingSeek = nil
        seeksUnderway = 0
        sync = PictureSync()
        player.defaultRate = 1
    }

    func attach(_ layer: AVPlayerLayer) {
        surfaces.removeAll { $0.layer == nil || $0.layer === layer }
        surfaces.append(WeakLayer(layer: layer))
        layer.player = isInBackground ? nil : player
        updatePictureInPicture()
        if !isInBackground { onShown?() }
    }

    func detach(_ layer: AVPlayerLayer) {
        surfaces.removeAll { $0.layer == nil || $0.layer === layer }
        if layer.player === player { layer.player = nil }
        updatePictureInPicture()
    }

    private func updatePictureInPicture() {
        guard pictureInPicture?.isPictureInPictureActive != true else { return }
        guard wantsPictureInPicture, AVPictureInPictureController.isPictureInPictureSupported(),
              let layer = surfaces.last(where: { $0.layer != nil })?.layer else {
            if wantsPictureInPicture {
                pictureInPictureDelegate.note?("picture in picture: off (supported \(AVPictureInPictureController.isPictureInPictureSupported()), "
                    + "\(surfaces.filter { $0.layer != nil }.count) surfaces)")
            }
            pictureInPicture = nil
            return
        }
        guard pictureInPicture?.playerLayer !== layer else { return }
        let controller = AVPictureInPictureController(playerLayer: layer)
        controller?.canStartPictureInPictureAutomaticallyFromInline = true
        controller?.delegate = pictureInPictureDelegate
        pictureInPicture = controller
        pictureInPictureDelegate.note?(controller == nil
            ? "picture in picture: no controller for the surface"
            : "picture in picture: ready, on the newest of \(surfaces.count) surfaces")
    }

    private func enteredBackground(_ background: Bool) {
        isInBackground = background
        if background, wantsPictureInPicture {
            pictureInPictureDelegate.note?("app left while watching: floating \(pictureInPictureDelegate.isFloating), "
                + "possible \(pictureInPicture?.isPictureInPicturePossible == true), playing \(player.rate > 0)")
        }
        // Locking the screen starts no Picture in Picture, and then the picture lets go so the sound plays on.
        if background, pictureInPictureDelegate.isFloating { return }
        for surface in surfaces {
            surface.layer?.player = background ? nil : player
        }
        // Letting go of the picture can pause it on the way out, and the sound is wanted.
        if background, wantsPlaying, isOpen {
            isSilent ? pause() : player.play()
        }
        if !background { onShown?() }
    }

    private func statusChanged(_ id: ObjectIdentifier, _ status: AVPlayerItem.Status, _ message: String?) {
        guard let item = player.currentItem, ObjectIdentifier(item) == id else { return }
        switch status {
        case .readyToPlay:
            if let pending = pendingSeek {
                pendingSeek = nil
                seek(to: pending)
            }
            if wantsPlaying { player.play() }
        case .failed:
            fail(message ?? "The video could not be opened.")
        default:
            break
        }
        report()
    }

    private func ended() {
        wantsPlaying = false
        report()
        onEnd?()
    }

    private func fail(_ message: String) {
        stop()
        onFailure?(message)
    }

    private func report() {
        guard let item = player.currentItem else { return }
        let now = pendingSeek ?? player.currentTime().seconds
        let length = item.duration.seconds
        let waiting = item.status != .readyToPlay
            || (wantsPlaying && player.timeControlStatus == .waitingToPlayAtSpecifiedRate)
        onProgress?(Progress(
            elapsed: now.isFinite ? max(0, now) : 0,
            duration: length.isFinite ? length : 0,
            isPlaying: wantsPlaying,
            isWaiting: waiting
        ))
    }
}

@MainActor
private final class PictureInPictureDelegate: NSObject, AVPictureInPictureControllerDelegate {
    var restore: (() -> Void)?
    var note: ((String) -> Void)?
    private(set) var isFloating = false

    nonisolated func pictureInPictureControllerWillStartPictureInPicture(_ controller: AVPictureInPictureController) {
        MainActor.assumeIsolated {
            isFloating = true
            note?("picture in picture: starting")
        }
    }

    nonisolated func pictureInPictureControllerDidStopPictureInPicture(_ controller: AVPictureInPictureController) {
        MainActor.assumeIsolated {
            isFloating = false
            note?("picture in picture: stopped")
        }
    }

    nonisolated func pictureInPictureController(_ controller: AVPictureInPictureController,
                                                failedToStartPictureInPictureWithError error: any Error) {
        let message = error.localizedDescription
        MainActor.assumeIsolated {
            isFloating = false
            note?("picture in picture: failed to start: \(message)")
        }
    }

    nonisolated func pictureInPictureController(
        _ controller: AVPictureInPictureController,
        restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completionHandler: @escaping (Bool) -> Void
    ) {
        MainActor.assumeIsolated { restore?() }
        completionHandler(true)
    }
}
