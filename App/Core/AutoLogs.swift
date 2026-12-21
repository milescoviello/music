import Foundation

@MainActor
final class AutoLogs {
    static let shared = AutoLogs()
    static let every: Duration = .seconds(15 * 60)

    private weak var app: AppState?
    private var version = ""
    private var loop: Task<Void, Never>?
    private var sending = false
    private var reportSent = false

    /// Which device, for the server's folder: the platform (and on Linux the machine) and the
    /// start of this install's id, so the two laptops never share a file.
    static var source: String {
        "\(LogReport.source)-\(RemoteControlServer.shared.serverID.prefix(4))"
    }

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
        let mark = LogMark(defaults: .standard)
        var since = mark.load()
        // Only what was logged before this send began. Each piece sent logs its own request,
        // which made the next piece: nine more of one line each, every send.
        let through = Date.now
        // At most ten pieces at a time: days offline go over the next few sends.
        for piece in 0..<10 {
            let lines = await Diagnostics.shared.lines(after: since).filter { $0.at <= through }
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
            guard let last = lines.last, since.map({ last.at > $0 }) ?? true else { break }
            since = last.at
            mark.save(last.at)
        }
    }

    private func header(_ reason: String, app: AppState) async -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "MM-dd HH:mm:ss"
        var text = "\n=== \(formatter.string(from: .now)) · \(reason) · \(version) on \(LogReport.currentSystem) ===\n"
        // A piece after the first of one send: what the app is doing was said already.
        guard reason != "continued" else { return text }
        let report = await app.logReport(version: version, note: "")
        if !reportSent {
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
