import AppIntents
import Foundation

/// What the widgets' buttons do, in the app: the widgets cannot reach the player, which
/// lives in the app's process. The transport intents are run there by the system, the app
/// started in the background if it is not running, and the app hands its player to `handler`.
@MainActor
enum WidgetControl {
    enum Action: Sendable, Equatable {
        case toggle, next, previous
        case mix(Int)
        case playlist(String)

        /// As it is written down for the relay and the log: "toggle", "mix 3", "playlist <id>".
        var written: String {
            switch self {
            case .toggle: "toggle"
            case .next: "next"
            case .previous: "previous"
            case let .mix(number): "mix \(number)"
            case let .playlist(id): "playlist \(id)"
            }
        }

        init?(written: String) {
            let parts = written.split(separator: " ", maxSplits: 1).map(String.init)
            switch (parts.first, parts.count > 1 ? parts[1] : nil) {
            case ("toggle", nil): self = .toggle
            case ("next", nil): self = .next
            case ("previous", nil): self = .previous
            case let ("mix", number?): guard let number = Int(number) else { return nil }; self = .mix(number)
            case let ("playlist", id?): self = .playlist(id)
            default: return nil
            }
        }
    }

    static var handler: (@MainActor (Action) async -> Void)?

    /// Whether this code is running in the widget extension rather than the app.
    static var isExtension: Bool { Bundle.main.bundlePath.hasSuffix(".appex") }

    static func run(_ action: Action) async {
        // The buttons did nothing (11-28) and nothing said why: every press is written down
        // where the app reads it into its log, saying which process the system ran it in, and
        // when it is done, so a press that never returns shows.
        WidgetTrace.note("\(action.written) pressed, run in \(isExtension ? "the widget" : "the app")")
        defer { WidgetTrace.note("\(action.written) returned to the system") }
        if isExtension {
            // The player is in the app, not here: hand the press over to it.
            WidgetRelay.send(action)
            return
        }
        await deliver(action)
    }

    /// The press to the app's player, once it has one.
    static func deliver(_ action: Action) async {
        // An app started just for this sets its handler a moment after launching.
        for _ in 0..<40 where handler == nil {
            try? await Task.sleep(for: .milliseconds(150))
        }
        guard let handler else {
            WidgetTrace.note("\(action.written): the app had no player to give it to after 6 s")
            return
        }
        await handler(action)
    }
}

/// A press handed from the widget to the app, for when the system runs a button's intent in
/// the widget's own process, where there is no player: written to the shared container and
/// announced with a Darwin notification, which the running app listens for (and checks for
/// again whenever it comes to the front).
enum WidgetRelay {
    static let notification = "com.milescoviello.music.widget-press"
    private static let key = "widget.press"
    private static let timeKey = "widget.press.at"

    static func send(_ action: WidgetControl.Action) {
        guard let defaults = AppGroup.defaults else {
            WidgetTrace.note("\(action.written): no shared container to hand it over in")
            return
        }
        defaults.set(action.written, forKey: key)
        defaults.set(Date.now.timeIntervalSince1970, forKey: timeKey)
        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(notification as CFString), nil, nil, true
        )
    }

    /// The press waiting, if one is, taken so it runs once. One older than half a minute is
    /// dropped: a pause pressed long ago must not happen now.
    static func take() -> WidgetControl.Action? {
        guard let defaults = AppGroup.defaults, let written = defaults.string(forKey: key) else { return nil }
        let at = defaults.double(forKey: timeKey)
        defaults.removeObject(forKey: key)
        defaults.removeObject(forKey: timeKey)
        guard Date.now.timeIntervalSince1970 - at < 30 else {
            WidgetTrace.note("\(written): handed over too long ago, dropped")
            return nil
        }
        return WidgetControl.Action(written: written)
    }
}

/// Lines about the widgets' buttons, from whichever process ran them, kept in the shared
/// container until the app moves them into its own log (`drain`).
enum WidgetTrace {
    private static let fileName = "widget-trace.log"

    static func note(_ line: String) {
        guard let url = AppGroup.container?.appendingPathComponent(fileName) else { return }
        let stamp = ISO8601DateFormatter().string(from: .now)
        let entry = Data("\(stamp)\t\(line)\n".utf8)
        if let handle = try? FileHandle(forWritingTo: url) {
            defer { try? handle.close() }
            _ = try? handle.seekToEnd()
            try? handle.write(contentsOf: entry)
        } else {
            try? entry.write(to: url, options: .atomic)
        }
    }

    /// Every line written since the last drain, with when it was written, and the file
    /// emptied.
    static func drain() -> [(at: Date, line: String)] {
        guard let url = AppGroup.container?.appendingPathComponent(fileName),
              let text = try? String(contentsOf: url, encoding: .utf8)
        else { return [] }
        try? FileManager.default.removeItem(at: url)
        let formatter = ISO8601DateFormatter()
        return text.split(separator: "\n").compactMap { row in
            let parts = row.split(separator: "\t", maxSplits: 1)
            guard parts.count == 2, let at = formatter.date(from: String(parts[0])) else { return nil }
            return (at, String(parts[1]))
        }
    }
}

// The transport buttons run in the app's process, where the player is. As audio playback
// intents (`AudioPlaybackIntent`) the system stopped running them at all after 12-01 -- no
// press reached `perform` in either process while the widget's other buttons worked -- so they
// are Live Activity intents, which the system also runs in the app, starting it if it must.
struct TogglePlaybackIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Play or Pause"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        await WidgetControl.run(.toggle)
        return .result()
    }
}

struct NextTrackIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Next Song"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        await WidgetControl.run(.next)
        return .result()
    }
}

struct PreviousTrackIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Previous Song"
    static let isDiscoverable = false

    func perform() async throws -> some IntentResult {
        await WidgetControl.run(.previous)
        return .result()
    }
}

/// One of the Made for You widget's mixes: opens the app, which plays it.
struct PlayWidgetMixIntent: AppIntent {
    static let title: LocalizedStringResource = "Play a Mix"
    static let isDiscoverable = false
    static let openAppWhenRun = true

    @Parameter(title: "Mix")
    var number: Int

    init() {}

    init(number: Int) {
        self.number = number
    }

    func perform() async throws -> some IntentResult {
        await WidgetControl.run(.mix(number))
        return .result()
    }
}

/// One of the pinned playlists the Now Playing widget shows when nothing is playing: opens
/// the app, which plays it.
struct PlayWidgetPlaylistIntent: AppIntent {
    static let title: LocalizedStringResource = "Play a Pinned Playlist"
    static let isDiscoverable = false
    static let openAppWhenRun = true

    @Parameter(title: "Playlist")
    var id: String

    init() {}

    init(id: String) {
        self.id = id
    }

    func perform() async throws -> some IntentResult {
        await WidgetControl.run(.playlist(id))
        return .result()
    }
}
