import Foundation

/// The log, sent to the server by itself (12-04: "auto send logs always every set time like
/// 15 min"), on the phone and the laptops alike: every 15 minutes, whatever was logged since
/// the last time, under a line saying what the app was doing; and at once when the phone goes
/// to the background, where iOS may end it. The server keeps one file a day for each device
/// (`data/logs/auto/<device>/<date>.log`), so what happened can be read there without anyone
/// pressing Send Logs. The first piece after a launch carries the whole report (settings,
/// downloads and all). What could not be sent goes with the next piece.
@MainActor
final class AutoLogs {
    static let shared = AutoLogs()
    static let every: Duration = .seconds(15 * 60)

    private weak var app: AppState?
    private var version = ""
    private var loop: Task<Void, Never>?
    private var sending = false
    private var reportSent = false
    private static let markKey = "autoLogs.sentThrough"

    /// Which device, for the server's folder: the platform (and on Linux the machine) and the
    /// start of this install's id, so the two laptops never share a file.
    static var source: String {
        "\(LogReport.source)-\(RemoteControlServer.shared.serverID.prefix(4))"
    }

    /// A test copy keeps to itself (`TestCopy`), unless told to send.
    static var isOn: Bool {
        !TestCopy.isOn || ProcessInfo.processInfo.environment["MUSIC_AUTO_LOGS"] == "1"
    }

    func start(app: AppState, version: String) {
        self.app = app
        self.version = version
        guard Self.isOn, loop == nil else { return }
        loop = Task { [weak self] in
            // The launch's own lines first.
            try? await Task.sleep(for: .seconds(20))
            while !Task.isCancelled {
                await self?.send(because: "every 15 minutes")
                try? await Task.sleep(for: Self.every)
            }
        }
    }

    /// Now, as well as on the clock.
    func send(because reason: String) async {
        guard Self.isOn, !sending, let app else { return }
        sending = true
        defer { sending = false }
        // The widgets' own lines, which wait in the shared container until the app takes them.
        await WidgetRelayListener.take(at: "a log upload")
        // The last minute's repeated requests, as lines, before they are read.
        RequestLog.shared.flush()
        try? await Task.sleep(for: .milliseconds(300))

        let client = SonicClient(configuration: app.sonic.configuration)
        var since = UserDefaults.standard.object(forKey: Self.markKey) as? Double
        // Only what was logged before this send began. Each piece sent logs its own request,
        // which made the next piece: nine more of one line each, every send.
        let through = Date.now
        // At most ten pieces at a time: days offline go over the next few sends.
        for piece in 0..<10 {
            let lines = await Diagnostics.shared.lines(after: since.map { Date(timeIntervalSince1970: $0) })
                .filter { $0.at <= through }
            if piece > 0, lines.isEmpty { break }
            var text = await header(piece == 0 ? reason : "continued", app: app)
            text += lines.isEmpty ? "  (nothing new)\n" : Diagnostics.text(lines) + "\n"
            do {
                try await client.sendAutoLogs(text, source: Self.source)
            } catch {
                // Kept for the next piece; the failed request is in the log already.
                return
            }
            if piece == 0 { reportSent = true }
            guard let last = lines.last else { break }
            since = last.at.timeIntervalSince1970
            UserDefaults.standard.set(since, forKey: Self.markKey)
        }
    }

    /// "=== 12-04 08:15:02 · every 15 minutes · 0.1.489 ===" and what the app is doing; after
    /// a launch, the whole report.
    private func header(_ reason: String, app: AppState) async -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "MM-dd HH:mm:ss"
        var text = "\n=== \(formatter.string(from: .now)) · \(reason) · \(version) on \(LogReport.currentSystem) ===\n"
        // A piece after the first of one send: what the app is doing was said already.
        guard reason != "continued" else { return text }
        let report = await app.logReport(version: version, note: "")
        if !reportSent {
            // Everything but the log, which follows.
            let whole = report.text()
            let cut = whole.range(of: "\nLog, oldest first:")?.lowerBound ?? whole.endIndex
            text += String(whole[..<cut]) + "\n"
        } else {
            for section in report.sections where section.title == "Playback" || section.title == "Connection" {
                text += section.rows.map { "  \($0.label): \($0.value)" }.joined(separator: "\n") + "\n"
            }
        }
        return text
    }
}
