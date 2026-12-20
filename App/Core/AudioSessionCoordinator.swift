import AVFoundation
import CallKit
import Foundation

/// Owns the `AVAudioSession` and the notifications that go with it.
///
/// The rules encoded here are the ones that produce "playback resumes but is
/// silent" and "the app stole audio at launch" bugs when they are missed.
@MainActor
final class AudioSessionCoordinator {
    /// Called when the system wants playback paused or resumed.
    var onPause: (() -> Void)?
    var onResume: (() -> Void)?
    /// Where the sound goes now, at every route change and when asked (`reportOutput`):
    /// the equaliser follows it (`AudioSettings.outputChanged`).
    var onOutputChange: ((OutputDevice) -> Void)?

    private var isActivated = false
    /// Mirrors the controller's play state, kept current by `noteIsPlaying`.
    private var isPlaying = false
    /// Latched when an interruption arrives while playing, and the only thing that
    /// authorises an automatic resume.
    private var wasInterruptedWhilePlaying = false
    /// When the interruption began, for how long it lasted.
    private var interruptedAt: Date?
    /// The resume after an interruption, while it waits for iOS to give the session back.
    private var resumeRetry: Task<Void, Never>?
    /// Asked at an interruption whether a call is under way: the session itself says
    /// only that something else took the audio.
    private let calls = CXCallObserver()
    private var observers: [NSObjectProtocol] = []

    func configure() {
        setCategory()
        observeNotifications()
    }

    private func setCategory() {
        let session = AVAudioSession.sharedInstance()
        // .longFormAudio is what marks this as a music app for routing and AirPlay 2.
        // Deliberately no .mixWithOthers: it is incompatible with that policy.
        try? session.setCategory(.playback, mode: .default, policy: .longFormAudio)
    }

    /// After the system's media services restarted. Apple's rule is that everything audio
    /// made before is gone, the session's settings with it, so the category is set again
    /// and the next play activates afresh. Called for the system's notice, and by the
    /// controller when a track fails for that reason, the only sign of it some times.
    func setUpAgain() {
        setCategory()
        isActivated = false
    }

    /// Activated lazily on the first play. Activating a `.playback` session at
    /// launch silently stops whatever the user was already listening to.
    /// A refusal is said and not taken for success: marked active after one, every later
    /// press of play skipped the session and played to nothing. iOS refuses a background
    /// app that starts its audio after the moment a lock-screen or headphone press gave it.
    /// Whether the session is active now.
    @discardableResult
    func activate() -> Bool {
        guard !isActivated else { return true }
        do {
            try AVAudioSession.sharedInstance().setActive(true)
            isActivated = true
            return true
        } catch {
            let line = "could not start the audio session: \(error.localizedDescription) (code \((error as NSError).code))"
            Task { await Diagnostics.shared.record("audio", line) }
            return false
        }
    }

    /// Holding an active session with nothing playing invites termination.
    func deactivate() {
        guard isActivated else { return }
        try? AVAudioSession.sharedInstance().setActive(
            false,
            options: .notifyOthersOnDeactivation
        )
        isActivated = false
    }

    private func observeNotifications() {
        let center = NotificationCenter.default

        // The raw values are pulled out *before* hopping to the main actor:
        // `Notification` is not `Sendable`, so it cannot cross the boundary, and the
        // two `UInt`s are all these handlers ever needed.
        observers.append(center.addObserver(
            forName: AVAudioSession.interruptionNotification,
            object: nil,
            queue: .main
        ) { [weak self] notification in
            let info = notification.userInfo
            let rawType = info?[AVAudioSessionInterruptionTypeKey] as? UInt
            let rawOptions = info?[AVAudioSessionInterruptionOptionKey] as? UInt
            let rawReason = info?[AVAudioSessionInterruptionReasonKey] as? UInt

            MainActor.assumeIsolated {
                self?.handleInterruption(rawType: rawType, rawOptions: rawOptions, rawReason: rawReason)
            }
        })

        // The system's media services restarted: the session is set up again and the output
        // stream built again, playing if the music was. The stream from before belonged to
        // the services that went, and played to nothing: a tap, a seek and a new list all
        // "started" with nothing heard until the app was closed (12-11).
        observers.append(center.addObserver(
            forName: AVAudioSession.mediaServicesWereResetNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.restartAfterMediaServicesReset()
            }
        })
        // Only said: when it went, against when the tracks failed and when it came back.
        observers.append(center.addObserver(
            forName: AVAudioSession.mediaServicesWereLostNotification,
            object: nil,
            queue: .main
        ) { _ in
            Task { await Diagnostics.shared.record("audio", "the system's media services stopped") }
        })

        observers.append(center.addObserver(
            forName: AVAudioSession.routeChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] notification in
            let rawReason = notification.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt

            MainActor.assumeIsolated {
                self?.handleRouteChange(rawReason: rawReason)
            }
        })
    }

    private func restartAfterMediaServicesReset() {
        setUpAgain()
        let active = isPlaying ? activate() : false
        restartAudioOutput()
        log("media services back: session set up again\(isPlaying ? (active ? " and active" : ", not active") : ""), output built again")
    }

    private func handleInterruption(rawType: UInt?, rawOptions: UInt?, rawReason: UInt?) {
        guard let rawType,
              let type = AVAudioSession.InterruptionType(rawValue: rawType)
        else { return }

        switch type {
        case .began:
            // Latched **here**, before pausing. `onPause` runs the controller's own
            // `pause()`, which reports `noteIsPlaying(false)` -- so reading the play state
            // at `.ended` instead always saw false and auto-resume could never fire. That
            // is the whole reason an Instagram reel used to stop the music for good.
            //
            // No special case for `.appWasSuspended`: it was never followed by `.ended`
            // and iOS 16 stopped sending it at all.
            //
            // A second `.began` with no `.ended` between keeps the first one's answer. A
            // call sends two -- "interrupted while playing, by a call", then a moment
            // later "interrupted, by a call" -- and by the second the first had already
            // paused, so reading `isPlaying` again latched false and the call's end said
            // "wasn't playing". Only a recent first counts: one left open for good by an
            // app that never gave the audio back must not authorise a resume much later.
            resumeRetry?.cancel()
            resumeRetry = nil
            let isRepeat = interruptedAt.map { Date.now.timeIntervalSince($0) < 300 } ?? false
            wasInterruptedWhilePlaying = isPlaying || (isRepeat && wasInterruptedWhilePlaying)
            if !isRepeat { interruptedAt = .now }
            log("interrupted\(isRepeat ? " again" : "")\(isPlaying ? " while playing" : ""), by \(cause(rawReason))")
            onPause?()

        case .ended:
            let options = rawOptions
                .map(AVAudioSession.InterruptionOptions.init(rawValue:)) ?? []

            let resumes = options.contains(.shouldResume) && wasInterruptedWhilePlaying
            let lasted = interruptedAt.map { " after \(Diagnostics.duration(Date.now.timeIntervalSince($0)))" } ?? ""
            interruptedAt = nil
            log("interruption over\(lasted): \(resumes ? "resuming" : options.contains(.shouldResume) ? "wasn't playing" : "iOS says don't resume")")
            guard resumes else { return }
            resumeAfterInterruption()

        @unknown default:
            break
        }
    }

    /// What took the audio, as near as iOS will say. A call is asked of CallKit; the
    /// session's own reason covers a muted mic or a lost device; anything else is either
    /// another app's sound, if one is playing, or Siri, an alarm or a system sound.
    private func cause(_ rawReason: UInt?) -> String {
        if calls.calls.contains(where: { !$0.hasEnded }) { return "a call" }
        if let rawReason, let reason = AVAudioSession.InterruptionReason(rawValue: rawReason) {
            switch reason {
            case .builtInMicMuted: return "the built-in mic being muted"
            case .routeDisconnected: return "the audio device disconnecting"
            default: break
            }
        }
        return AVAudioSession.sharedInstance().isOtherAudioPlaying
            ? "another app's audio" : "Siri, an alarm or a system sound"
    }

    private func handleRouteChange(rawReason: UInt?) {
        guard let rawReason,
              let reason = AVAudioSession.RouteChangeReason(rawValue: rawReason)
        else { return }

        // Which way the sound now goes, by kind, never by name: "AirPods" is a port
        // type, but a device's name can be a person's.
        let outputs = AVAudioSession.sharedInstance().currentRoute.outputs.map(\.portType.rawValue)
        log("route changed (\(Self.describe(reason))), now \(outputs.joined(separator: ", "))")
        reportOutput()

        // Headphones pulled out or an AirPod removed. Never auto-resume when a new
        // device appears -- that starts music in someone's pocket.
        if reason == .oldDeviceUnavailable {
            onPause?()
        }
    }

    /// The first output of the route as it is now: a Bluetooth device's UID stays the same
    /// from one connection to the next, and its name is the one shown in Settings.
    func reportOutput() {
        guard let port = AVAudioSession.sharedInstance().currentRoute.outputs.first else { return }
        onOutputChange?(OutputDevice(id: port.uid, name: port.portName))
    }

    /// Calls, other apps, headphones: the commonest reasons music stops by itself, and
    /// so the first thing to look for in the log when it did.
    private func log(_ what: String) {
        Task { await Diagnostics.shared.record("audio", what) }
    }

    private static func describe(_ reason: AVAudioSession.RouteChangeReason) -> String {
        switch reason {
        case .newDeviceAvailable: "a device came"
        case .oldDeviceUnavailable: "a device went"
        case .categoryChange: "category change"
        case .override: "override"
        case .wakeFromSleep: "wake from sleep"
        case .noSuitableRouteForCategory: "no suitable route"
        case .routeConfigurationChange: "configuration change"
        default: "reason \(reason.rawValue)"
        }
    }

    /// Resumes when the interruption ended without the system saying so.
    ///
    /// `.ended` is not guaranteed: an app that never deactivates its own session leaves
    /// ours interrupted indefinitely, and coming back to the app is then the only signal
    /// there is. Gated on the same latch, and on nothing else currently holding the
    /// speaker, so this can never start music the user did not ask for.
    func resumeIfInterruptionWentUnreported() {
        guard wasInterruptedWhilePlaying,
              !AVAudioSession.sharedInstance().isOtherAudioPlaying
        else { return }
        resumeAfterInterruption()
    }

    /// Reactivating *before* resuming is essential; skipping it is the classic cause of
    /// playback that resumes but produces no sound.
    ///
    /// And iOS can refuse the reactivation for a moment after it said the interruption was
    /// over: on 11-27 another app's short sounds interrupted the music over and over, and
    /// twice "interruption over: resuming" was followed by "Session activation failed". The
    /// player was told to play anyway, with no session, and stayed silent until a press of
    /// next. So it is retried, briefly, and the player resumes only once the session is back.
    /// A new interruption, or playing again by any route, ends the wait.
    private func resumeAfterInterruption() {
        wasInterruptedWhilePlaying = false
        interruptedAt = nil
        isActivated = false
        resumeRetry?.cancel()
        resumeRetry = nil
        if activate() {
            onResume?()
            return
        }
        resumeRetry = Task { @MainActor [weak self] in
            let waits: [Double] = [0.3, 0.7, 1.5, 3, 5]
            for (attempt, wait) in waits.enumerated() {
                try? await Task.sleep(for: .seconds(wait))
                guard let self, !Task.isCancelled, self.interruptedAt == nil, !self.isPlaying else { return }
                if self.activate() {
                    self.log("the audio session came back on try \(attempt + 2): resuming")
                    self.resumeRetry = nil
                    self.onResume?()
                    return
                }
            }
            self?.log("the audio session was still refused after \(waits.count + 1) tries over 10 s: not resuming")
            self?.resumeRetry = nil
        }
    }

    /// The play state as last told, which an interruption's start latches.
    var toldPlaying: Bool { isPlaying }

    func noteIsPlaying(_ isPlaying: Bool) {
        self.isPlaying = isPlaying
        // So the next launch can say whether this run ended mid-music (`ExitReports`).
        ExitReports.notePlaying(isPlaying)
        // A start already on its way when an interruption came is not a new decision to
        // play: on 11-27 Siri's prompt ended, the music was resumed, a call rang a second
        // later, and that resume's "playing" arrived after the call had begun -- clearing
        // the latch, so the call's end said "wasn't playing" and the music stayed paused.
        // Only a start well after the interruption began settles it.
        if isPlaying, let interruptedAt, Date.now.timeIntervalSince(interruptedAt) < 2 {
            log("playing reported \(String(format: "%.1f", Date.now.timeIntervalSince(interruptedAt))) s into an interruption: kept as interrupted")
            return
        }
        // Playing again -- by any route -- settles the question, so a stale latch cannot
        // restart music minutes later -- nor make the next interruption look like a repeat
        // of an old one.
        if isPlaying {
            wasInterruptedWhilePlaying = false
            interruptedAt = nil
            resumeRetry?.cancel()
            resumeRetry = nil
        }
    }
}
