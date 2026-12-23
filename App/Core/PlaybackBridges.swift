import Foundation

final class PhoneHooksBridge: PhoneHooks, @unchecked Sendable {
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

final class AutoplayAnswer: @unchecked Sendable {
    var json = "[]"
}

final class VideoFollowerBridge: VideoFollower, @unchecked Sendable {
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

final class SnapshotPump: PlaybackListener, @unchecked Sendable {
    private let handler: (String) -> Void

    init(_ handler: @escaping (String) -> Void) {
        self.handler = handler
    }

    func onPlayback(snapshotJson: String) {
        handler(snapshotJson)
    }
}

final class VideoStandInBridge: VideoStandInLink, @unchecked Sendable {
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

final class RemoteLinkBridge: RemoteLink, @unchecked Sendable {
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

/// A Codable `Data` -- how the Swift apps kept structs in defaults --
/// crosses as its UTF-8 text inside a JSON string, so the engine's reads still see the
/// bytes it expects; a value the engine cannot represent removes the key.
final class UserDefaultsSettingsBridge: SettingsBridge, @unchecked Sendable {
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
