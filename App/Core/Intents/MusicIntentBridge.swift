import AppIntents
import Foundation

/// Siri and Shortcuts.
///
/// App Intents are the one piece of system integration a **free** Apple account can
/// actually have. Widgets, Live Activities and Control Center controls all need App
/// Groups or entitlements that a personal team cannot provision; intents need neither —
/// they are declared in the binary and the system reads them from the installed app.
///
/// The intents that start music are `AudioPlaybackIntent`s: the system runs them in the app,
/// launched in the background if it isn't running, with the audio session allowed to start,
/// so nothing opens. A session that fails to start fails silently, so each one checks the
/// music is playing before it says so (`played`).
@MainActor
enum MusicIntentBridge {
    /// The running app, if there is one. Intents cannot be injected into, so this is the
    /// hand-off point — deliberately the only global in the codebase.
    static weak var appState: AppState?

    /// Waits for the app to finish launching when an intent opened it cold: up to eight
    /// seconds, since the first launch after an update takes longer than three (the old
    /// wait), and Siri then said "Sorry, something's wrong" (12-04).
    static func state() async -> AppState? {
        let asked = Date.now
        for attempt in 0..<54 {
            if let appState, appState.phase == .ready {
                if attempt > 0 { log("the app was ready after \(Diagnostics.duration(Date.now.timeIntervalSince(asked)))") }
                return appState
            }
            try? await Task.sleep(for: .milliseconds(150))
        }
        log("the app wasn't ready after \(Diagnostics.duration(Date.now.timeIntervalSince(asked))): \(appState == nil ? "not started" : "still \(appState!.phase)")")
        return appState
    }

    /// Every Siri and Shortcuts request in the log (`[siri]`): what was asked, what it was
    /// found to be, and what was said back, so "Siri doesn't work" can be read off the log.
    nonisolated static func log(_ what: String) {
        Task { await Diagnostics.shared.record("siri", what) }
    }

    /// What Siri says back, in the log as well.
    nonisolated static func answer(_ said: String) -> some IntentResult & ProvidesDialog {
        log("said: \(said)")
        return .result(dialog: "\(said)")
    }

    /// What to say after asking for music to start: what `start` said if the music plays, and
    /// the truth if it doesn't. When `start` put on something new that is not sounding within
    /// five seconds, the background start failed.
    static func said(afterStarting appState: AppState, _ start: () async -> String) async -> String {
        let before = appState.player.currentSong?.id
        let said = await start()
        for _ in 0..<25 where !appState.player.isPlaying {
            try? await Task.sleep(for: .milliseconds(200))
        }
        if appState.player.currentSong?.id != before, !appState.player.isPlaying {
            log("the music was put on but did not start playing in the background")
            return "It's queued, but it didn't start playing. Open Sonic to start it."
        }
        return said
    }
}
