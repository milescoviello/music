import AppIntents
import Foundation

extension MusicShortcuts {
    @MainActor private static var namesReadAt: Date?

    /// Has Siri read the names it knows again (`LibraryItemQuery.suggestedEntities`): a
    /// playlist made since is then one it knows. At most hourly, as the app comes forward.
    ///
    /// Only once the app is signed in and ready (12-04): asked during a cold launch, the names
    /// came back empty (`MusicIntentBridge.state()` gives up after 3 s), and for the next hour
    /// Siri knew no playlist by name, so "play <playlist> in Navidrome" matched nothing.
    /// `MusicApp` asks again the moment the app is ready.
    @MainActor
    static func refreshNamesIfStale(force: Bool = false) {
        guard MusicIntentBridge.appState?.phase == .ready else { return }
        if !force, let namesReadAt, Date.now.timeIntervalSince(namesReadAt) < 3600 { return }
        namesReadAt = .now
        MusicIntentBridge.log("handing Siri the names\(force ? "" : ", an hour on")")
        updateAppShortcutParameters()
    }
}

/// The phrases Siri accepts without opening Shortcuts first.
///
/// `.applicationName` is **required** in every phrase — Apple will not register a shortcut
/// without it — and it expands to the app name *and* every entry in `INAlternativeAppNames`.
/// The app was called "Music" at first, and "play my favourites in Music" was heard as
/// Apple Music; as "Sonic" it has a name of its own, and the alternates ("in Navidrome")
/// still work. A bare "play X" goes to whichever media app has registered a media intent
/// (Plexamp).
///
/// Bare "play <something>" cannot be captured on a free account: that is `INPlayMediaIntent`
/// in the SiriKit media domain, which needs the Siri capability, which needs a paid team.
/// Plexamp has one, which is exactly why Siri prefers it.
///
/// Ten is the most an app may have, and these are ten (Ask came 12-04): which is why playlists, artists and
/// albums share one entity, and the song actions one enum. `PlayPlaylistIntent` is still
/// there for Shortcuts that use it, without phrases of its own; Play <name> has them.
/// The names Siri knows are read again when the app comes forward
/// (`refreshNamesIfStale`, from `MusicApp`).
struct MusicShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: ResumeMusicIntent(),
            phrases: [
                "Resume \(.applicationName)",
                "Keep playing in \(.applicationName)",
                "Continue \(.applicationName)",
            ],
            shortTitle: "Resume",
            systemImageName: "play.fill"
        )
        AppShortcut(
            intent: PlayHeavyRotationIntent(),
            phrases: [
                "Play Heavy Rotation in \(.applicationName)",
                "Play my heavy rotation in \(.applicationName)",
            ],
            shortTitle: "Heavy Rotation",
            systemImageName: "flame.fill"
        )
        AppShortcut(
            intent: PlayMadeForYouIntent(),
            phrases: [
                "Play Made for You in \(.applicationName)",
                "Play my mix in \(.applicationName)",
            ],
            shortTitle: "Made for You",
            systemImageName: "sparkles.rectangle.stack"
        )
        AppShortcut(
            intent: ShuffleMostPlayedIntent(),
            phrases: [
                "Shuffle my most played in \(.applicationName)",
                "Play my most played in \(.applicationName)",
            ],
            shortTitle: "Most Played",
            systemImageName: "arrow.down.circle.fill"
        )
        AppShortcut(
            intent: ShuffleLibraryIntent(),
            phrases: [
                "Shuffle my library in \(.applicationName)",
                "Shuffle \(.applicationName)",
                "Shuffle my music in \(.applicationName)",
            ],
            shortTitle: "Shuffle Library",
            systemImageName: "shuffle"
        )
        AppShortcut(
            intent: PlayFavouritesIntent(),
            phrases: [
                "Play my favourites in \(.applicationName)",
                "Play my favorites in \(.applicationName)",
            ],
            shortTitle: "Play Favourites",
            systemImageName: "heart.fill"
        )
        AppShortcut(
            intent: PlayLibraryItemIntent(),
            phrases: [
                "Play \(\.$item) in \(.applicationName)",
                "Play \(\.$item) on \(.applicationName)",
                "Play a playlist in \(.applicationName)",
                "Play playlist in \(.applicationName)",
            ],
            shortTitle: "Play",
            systemImageName: "music.note.list"
        )
        AppShortcut(
            intent: ShuffleLibraryItemIntent(),
            phrases: [
                "Shuffle \(\.$item) in \(.applicationName)",
                "Shuffle \(\.$item) on \(.applicationName)",
                "Play \(\.$item) on shuffle in \(.applicationName)",
                "Play \(\.$item) shuffled in \(.applicationName)",
                "Shuffle play \(\.$item) in \(.applicationName)",
            ],
            shortTitle: "Shuffle",
            systemImageName: "shuffle.circle"
        )
        AppShortcut(
            intent: AskMusicIntent(),
            phrases: [
                "\(\.$question) in \(.applicationName)",
                "\(\.$question) on \(.applicationName)",
            ],
            shortTitle: "Ask",
            systemImageName: "questionmark.bubble"
        )
        AppShortcut(
            intent: SongActionIntent(),
            phrases: [
                "\(\.$action) in \(.applicationName)",
                "\(\.$action) on \(.applicationName)",
            ],
            shortTitle: "This Song",
            systemImageName: "heart"
        )
    }
}
