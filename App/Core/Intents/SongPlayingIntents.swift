import AppIntents
import Foundation

// MARK: - The song playing

/// A playlist to add the song playing to. Playlists only, unlike `LibraryItemEntity`.
struct PlaylistEntity: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Playlist"
    static let defaultQuery = PlaylistQuery()

    let id: String
    @Property(title: "Playlist Name")
    var name: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)")
    }

    init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

/// The chosen library's playlists, for Siri to choose from: its tools only find what a query
/// lists in full. Every one for an id, which stays good whichever library is chosen.
struct PlaylistQuery: EnumerableEntityQuery, EntityStringQuery {
    @MainActor
    private func playlists(all: Bool = false) async -> [Playlist] {
        guard let appState = await MusicIntentBridge.state() else { return [] }
        await appState.playlistStore.loadIfNeeded()
        return all ? appState.playlistStore.playlists : appState.playlistStore.shown
    }

    @MainActor
    func allEntities() async throws -> [PlaylistEntity] {
        await playlists().map { PlaylistEntity(id: $0.id, name: $0.name) }
    }

    @MainActor
    func suggestedEntities() async throws -> [PlaylistEntity] {
        await playlists().map { PlaylistEntity(id: $0.id, name: $0.name) }
    }

    @MainActor
    func entities(matching string: String) async throws -> [PlaylistEntity] {
        let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]
        return await playlists()
            .filter { $0.name.range(of: string, options: options) != nil }
            .map { PlaylistEntity(id: $0.id, name: $0.name) }
    }

    @MainActor
    func entities(for identifiers: [String]) async throws -> [PlaylistEntity] {
        await playlists(all: true)
            .filter { identifiers.contains($0.id) }
            .map { PlaylistEntity(id: $0.id, name: $0.name) }
    }
}

/// What can be done to the song playing, as Siri hears it. The whole of each is its name,
/// so one App Shortcut, "<action> in Navidrome", is all three.
enum SongActionChoice: String, AppEnum {
    case love
    case radio
    case addToPlaylist
    case skip
    case pause
    case rateFive, rateFour, rateThree, rateTwo, rateOne

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Song Action"
    static let caseDisplayRepresentations: [SongActionChoice: DisplayRepresentation] = [
        .love: DisplayRepresentation(
            title: "Love this song",
            synonyms: ["Like this song", "Heart this song", "Favorite this song", "Favourite this song"]
        ),
        .radio: DisplayRepresentation(
            title: "Start a radio from this song",
            synonyms: ["Start radio from this song", "Play more like this", "Play songs like this"]
        ),
        .addToPlaylist: DisplayRepresentation(
            title: "Add this song to a playlist",
            synonyms: ["Add this to a playlist", "Save this song to a playlist"]
        ),
        .skip: DisplayRepresentation(title: "Skip this song", synonyms: ["Next song", "Skip it", "Play the next song"]),
        .pause: DisplayRepresentation(title: "Pause the music", synonyms: ["Pause", "Stop the music", "Pause this song"]),
        .rateFive: DisplayRepresentation(title: "Rate this song five stars", synonyms: ["Give this song five stars"]),
        .rateFour: DisplayRepresentation(title: "Rate this song four stars", synonyms: ["Give this song four stars"]),
        .rateThree: DisplayRepresentation(title: "Rate this song three stars", synonyms: ["Give this song three stars"]),
        .rateTwo: DisplayRepresentation(title: "Rate this song two stars", synonyms: ["Give this song two stars"]),
        .rateOne: DisplayRepresentation(title: "Rate this song one star", synonyms: ["Give this song one star"]),
    ]

    /// The app's own action, for the three it has; nil for the ones done here.
    var action: SongAction? {
        switch self {
        case .love: return .love
        case .radio: return .radio
        case .addToPlaylist: return .addToPlaylist
        default: return nil
        }
    }

    var stars: Int? {
        switch self {
        case .rateFive: 5
        case .rateFour: 4
        case .rateThree: 3
        case .rateTwo: 2
        case .rateOne: 1
        default: nil
        }
    }
}

/// Loves the song playing, starts a radio from it, or adds it to a playlist, without
/// opening the app: the song is already playing, and none of it has anything to show.
struct SongActionIntent: AppIntent {
    static let title: LocalizedStringResource = "Song Playing"
    static let description = IntentDescription("Loves the song playing, starts a radio from it, adds it to a playlist, skips it or pauses it.")
    static let openAppWhenRun = false

    @Parameter(title: "Action", description: "What to do with the song playing: love it, start a radio from it, add it to a playlist, skip it or pause.")
    var action: SongActionChoice

    @Parameter(title: "Playlist", description: "The playlist to add the song to, when adding it to one.")
    var playlist: PlaylistEntity?

    static var parameterSummary: some ParameterSummary {
        Summary("\(\.$action)") {
            \.$playlist
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("This Song: \(action)\(playlist.map { ", playlist “\($0.name)”" } ?? "")")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        switch action {
        case .radio where !appState.player.isPlaying:
            // Music started from the background with nothing playing fails silently (the
            // top of this file), so a radio waits for something to be playing.
            return MusicIntentBridge.answer("Start something playing first, then ask again.")
        case .addToPlaylist:
            var chosen = playlist
            if chosen == nil { chosen = try await $playlist.requestValue("Which playlist?") }
            guard let chosen else { return MusicIntentBridge.answer("Which playlist?") }
            await appState.playlistStore.loadIfNeeded()
            guard let target = appState.playlistStore.playlists.first(where: { $0.id == chosen.id }) else {
                return MusicIntentBridge.answer("I couldn't find the playlist \(chosen.name).")
            }
            let said = await appState.songAction(.addToPlaylist, playlist: target)
            return MusicIntentBridge.answer("\(said)")
        case .skip:
            guard appState.player.currentSong != nil else { return MusicIntentBridge.answer("Nothing is playing.") }
            appState.player.next()
            return MusicIntentBridge.answer("Skipped.")
        case .pause:
            appState.player.pause()
            return MusicIntentBridge.answer("Paused.")
        case .rateFive, .rateFour, .rateThree, .rateTwo, .rateOne:
            guard let song = appState.player.currentSong, let stars = action.stars else {
                return MusicIntentBridge.answer("Nothing is playing.")
            }
            // Stars said aloud, as a score out of ten (`Opinions`): five stars is a 10.
            appState.opinions.setScore(Double(stars * 2), for: Opinions.Item(song: song))
            return MusicIntentBridge.answer("Rated \(song.title) \(stars * 2) out of 10.")
        default:
            guard let songAction = action.action else { return MusicIntentBridge.answer("I can't do that.") }
            let said = await appState.songAction(songAction)
            return MusicIntentBridge.answer("\(said)")
        }
    }
}

/// A score out of ten for the song playing, in tenths, as the app's own rating sheet gives one.
struct RateSongIntent: AppIntent {
    static let title: LocalizedStringResource = "Rate the Song Playing"
    static let description = IntentDescription(
        "Gives the song playing a score out of 10, to one decimal place, such as 8.5."
    )

    @Parameter(title: "Score", description: "The score, from 0 to 10, to one decimal place.")
    var score: Double

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Rate: \(score)")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        guard let song = appState.player.currentSong else { return MusicIntentBridge.answer("Nothing is playing.") }
        guard (0...10).contains(score) else { return MusicIntentBridge.answer("A score is from 0 to 10.") }
        let value = Opinions.tenth(score)
        appState.opinions.setScore(value, for: Opinions.Item(song: song))
        return MusicIntentBridge.answer("Rated \(song.title) \(Opinions.text(value)) out of 10.")
    }
}
