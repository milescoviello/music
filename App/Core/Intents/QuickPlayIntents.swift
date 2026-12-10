import AppIntents
import Foundation

struct PlayPlaylistIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play Playlist"
    static let description = IntentDescription("Plays one of your Navidrome playlists.")

    @Parameter(title: "Playlist", description: "The name of the playlist.")
    var playlist: String

    @Parameter(title: "Shuffle", description: "Whether to play it in random order.", default: false)
    var shuffled: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Play \(\.$playlist)") {
            \.$shuffled
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Play Playlist: “\(playlist)”\(shuffled ? ", shuffled" : "")")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.playPlaylist(named: playlist, shuffled: shuffled) }
        return MusicIntentBridge.answer(said)
    }
}

struct ShuffleLibraryIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Shuffle My Library"
    static let description = IntentDescription("Plays a random mix from your whole library.")

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Shuffle My Library")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.quickPlay(.shuffleLibrary) }
        return MusicIntentBridge.answer(said)
    }
}

struct PlayFavouritesIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play My Favourites"
    static let description = IntentDescription("Shuffles the songs you have starred.")

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Play Favourites")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.quickPlay(.favourites) }
        return MusicIntentBridge.answer(said)
    }
}

/// Heavy Rotation, today's: the songs played most lately. One press of the Action button.
struct PlayHeavyRotationIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play Heavy Rotation"
    static let description = IntentDescription("Plays today's Heavy Rotation: the songs you play most lately.")

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Play Heavy Rotation")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.quickPlay(.heavyRotation) }
        return MusicIntentBridge.answer(said)
    }
}

/// One of today's Made for You mixes, by its place on the shelf.
struct PlayMadeForYouIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play Made for You"
    static let description = IntentDescription("Plays one of today's Made for You mixes, the first unless told which.")

    @Parameter(title: "Mix", description: "Which mix on the shelf, from 1.", default: 1, inclusiveRange: (1, 40))
    var mix: Int

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Play Made for You, mix \(mix)")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.quickPlay(.madeForYou, mix: mix) }
        return MusicIntentBridge.answer(said)
    }
}

/// The most-played downloads, shuffled: music with no signal at all.
struct ShuffleMostPlayedIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Shuffle Most Played"
    static let description = IntentDescription("Shuffles the most-played songs kept on the phone, which play offline.")

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Shuffle Most Played")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.quickPlay(.mostPlayed) }
        return MusicIntentBridge.answer(said)
    }
}

/// Continues whatever was left in the queue. The most useful one in a car.
struct ResumeMusicIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Resume My Queue"
    static let description = IntentDescription(
        "Picks up the queue Sonic was playing, where it stopped, without choosing any new music."
    )

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Resume")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.quickPlay(.resume) }
        return MusicIntentBridge.answer(said)
    }
}
