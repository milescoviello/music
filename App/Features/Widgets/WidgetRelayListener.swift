import Foundation

/// The app's side of `WidgetRelay`: a press the widget handed over, run here, and the
/// widgets' trace (`WidgetTrace`) moved into the log, where Send Logs carries it.
@MainActor
enum WidgetRelayListener {
    static func start() {
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(),
            nil,
            { _, _, _, _, _ in
                Task { @MainActor in WidgetRelayListener.check(at: "the widget's notice") }
            },
            WidgetRelay.notification as CFString,
            nil,
            .deliverImmediately
        )
        check(at: "launch")
    }

    /// Runs a press waiting from the widget, if there is one, and logs what the widgets wrote.
    static func check(at moment: String) {
        Task { await take(at: moment) }
    }

    /// The same, finished before it returns: for a log about to be sent, so it carries what the
    /// widgets wrote up to now.
    static func take(at moment: String) async {
        let trace = WidgetTrace.drain()
        let action = WidgetRelay.take()
        guard !trace.isEmpty || action != nil else { return }
        let clock = Date.FormatStyle(date: .omitted, time: .standard)
        for (at, line) in trace {
            await Diagnostics.shared.record("widget", "\(line) (at \(at.formatted(clock)))")
        }
        guard let action else { return }
        await Diagnostics.shared.record("widget", "\(action.written) handed over by the widget, taken at \(moment)")
        await WidgetControl.deliver(action)
    }
}
