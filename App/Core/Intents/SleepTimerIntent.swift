import AppIntents
import Foundation

enum SleepTimerChoice: String, AppEnum {
    case minutes, endOfSong, off

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Sleep Timer"
    static let caseDisplayRepresentations: [SleepTimerChoice: DisplayRepresentation] = [
        .minutes: DisplayRepresentation(title: "After some minutes", synonyms: ["In a while", "After a time"]),
        .endOfSong: DisplayRepresentation(title: "At the end of this song", synonyms: ["After this song"]),
        .off: DisplayRepresentation(title: "Turn the sleep timer off", synonyms: ["Cancel the sleep timer"]),
    ]
}

/// The player's sleep timer (`SleepTimer`): stop after some minutes or at the end of the song, or not.
struct SleepTimerIntent: AppIntent {
    static let title: LocalizedStringResource = "Set a Sleep Timer"
    static let description = IntentDescription(
        "Stops the music after a number of minutes or at the end of the song playing, or turns the sleep timer off."
    )

    @Parameter(title: "When", description: "After some minutes, at the end of this song, or off.", default: .minutes)
    var when: SleepTimerChoice

    @Parameter(
        title: "Minutes",
        description: "How many minutes from now, for a timer in minutes.",
        default: 30,
        inclusiveRange: (1, 720)
    )
    var minutes: Int

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Sleep timer: \(when)\(when == .minutes ? ", \(minutes) min" : "")")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        switch when {
        case .minutes:
            appState.sleepTimer.arm(minutes: minutes)
            return MusicIntentBridge.answer("The music stops in \(minutes == 1 ? "1 minute" : "\(minutes) minutes").")
        case .endOfSong:
            guard appState.player.currentSong != nil else { return MusicIntentBridge.answer("Nothing is playing.") }
            appState.sleepTimer.armEndOfTrack()
            return MusicIntentBridge.answer("The music stops at the end of this song.")
        case .off:
            appState.sleepTimer.cancel()
            return MusicIntentBridge.answer("The sleep timer is off.")
        }
    }
}
