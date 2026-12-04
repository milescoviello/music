import AppIntents
import Foundation

/// Siri and Shortcuts.
///
/// App Intents are the one piece of system integration a **free** Apple account can
/// actually have. Widgets, Live Activities and Control Center controls all need App
/// Groups or entitlements that a personal team cannot provision; intents need neither —
/// they are declared in the binary and the system reads them from the installed app.
///
/// Every intent opens the app rather than conforming to `AudioPlaybackIntent`. That
/// protocol allows starting playback without showing UI, but it requires the audio
/// session to come up in an extension context, and a session that fails to activate there
/// fails *silently* — which on a music app means Siri says "OK" and nothing plays. Opening
/// the app is a beat slower and always works.
@MainActor
enum MusicIntentBridge {
    /// The running app, if there is one. Intents cannot be injected into, so this is the
    /// hand-off point — deliberately the only global in the codebase.
    static weak var appState: AppState?

    /// Waits briefly for the app to finish launching when an intent opened it cold.
    static func state() async -> AppState? {
        for _ in 0..<20 {
            if let appState, appState.phase == .ready { return appState }
            try? await Task.sleep(for: .milliseconds(150))
        }
        return appState
    }
}

struct PlayPlaylistIntent: AppIntent {
    static let title: LocalizedStringResource = "Play Playlist"
    static let description = IntentDescription("Plays one of your Navidrome playlists.")
    static let openAppWhenRun = true

    @Parameter(title: "Playlist")
    var playlist: String

    @Parameter(title: "Shuffle", default: false)
    var shuffled: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Play \(\.$playlist)") {
            \.$shuffled
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.playPlaylist(named: playlist, shuffled: shuffled)
        return .result(dialog: "\(said)")
    }
}

struct ShuffleLibraryIntent: AppIntent {
    static let title: LocalizedStringResource = "Shuffle My Library"
    static let description = IntentDescription("Plays a random mix from your whole library.")
    static let openAppWhenRun = true

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.quickPlay(.shuffleLibrary)
        return .result(dialog: "\(said)")
    }
}

struct PlayFavouritesIntent: AppIntent {
    static let title: LocalizedStringResource = "Play My Favourites"
    static let description = IntentDescription("Shuffles the songs you have starred.")
    static let openAppWhenRun = true

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.quickPlay(.favourites)
        return .result(dialog: "\(said)")
    }
}

/// Heavy Rotation, today's: the songs played most lately. One press of the Action button.
struct PlayHeavyRotationIntent: AppIntent {
    static let title: LocalizedStringResource = "Play Heavy Rotation"
    static let description = IntentDescription("Plays today's Heavy Rotation: the songs you play most lately.")
    static let openAppWhenRun = true

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.quickPlay(.heavyRotation)
        return .result(dialog: "\(said)")
    }
}

/// One of today's Made for You mixes, by its place on the shelf.
struct PlayMadeForYouIntent: AppIntent {
    static let title: LocalizedStringResource = "Play Made for You"
    static let description = IntentDescription("Plays one of today's Made for You mixes, the first unless told which.")
    static let openAppWhenRun = true

    @Parameter(title: "Mix", description: "Which mix on the shelf, from 1.", default: 1, inclusiveRange: (1, 40))
    var mix: Int

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.quickPlay(.madeForYou, mix: mix)
        return .result(dialog: "\(said)")
    }
}

/// The most-played downloads, shuffled: music with no signal at all.
struct ShuffleMostPlayedIntent: AppIntent {
    static let title: LocalizedStringResource = "Shuffle Most Played"
    static let description = IntentDescription("Shuffles the most-played songs kept on the phone, which play offline.")
    static let openAppWhenRun = true

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.quickPlay(.mostPlayed)
        return .result(dialog: "\(said)")
    }
}

/// Continues whatever was left in the queue. The most useful one in a car.
struct ResumeMusicIntent: AppIntent {
    static let title: LocalizedStringResource = "Resume Music"
    static let description = IntentDescription("Carries on with the current queue.")
    static let openAppWhenRun = true

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await appState.quickPlay(.resume)
        return .result(dialog: "\(said)")
    }
}

// MARK: - Playlists, artists and albums by name

/// A playlist, an artist or an album: what "Play <name> in Navidrome" names. One kind for
/// all three rather than three, because an app has ten App Shortcuts, and one phrase can
/// then reach every one of them; Siri tells them apart by the names it was given
/// (`suggestedEntities`), and asks when one name is two things.
struct LibraryItemEntity: AppEntity {
    enum Kind: String, Sendable {
        case playlist, artist, album
    }

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Music"
    static let defaultQuery = LibraryItemQuery()

    /// "playlist:<id>", "artist:<id>", "album:<id>": the server's id, and which list it
    /// is an id in.
    let id: String
    let name: String
    let detail: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)", subtitle: "\(detail)")
    }

    var kind: Kind? { Kind(rawValue: String(id.prefix { $0 != ":" })) }
    var serverID: String { String(id.drop { $0 != ":" }.dropFirst()) }

    init(_ playlist: Playlist) {
        id = "playlist:\(playlist.id)"
        name = playlist.name
        detail = "Playlist"
    }

    init(_ artist: Artist) {
        id = "artist:\(artist.id)"
        name = artist.name
        detail = "Artist"
    }

    init(_ album: Album) {
        id = "album:\(album.id)"
        name = album.name
        detail = album.artist.map { "Album by \($0)" } ?? "Album"
    }

    @MainActor
    func play(in appState: AppState, shuffled: Bool) async -> String {
        switch kind {
        case .playlist:
            await appState.playlistStore.loadIfNeeded()
            guard let playlist = appState.playlistStore.playlists.first(where: { $0.id == serverID }) else {
                return "I couldn't find the playlist \(name)."
            }
            return await appState.play(playlist, shuffled: shuffled)
        case .artist:
            return await appState.play(Artist(id: serverID, name: name), shuffled: shuffled)
        case .album:
            return await appState.play(Album(id: serverID, name: name), shuffled: shuffled)
        case nil:
            return "I couldn't find \(name)."
        }
    }
}

struct LibraryItemQuery: EntityStringQuery {
    /// What Siri knows by name before anything is said: every playlist, and the most played
    /// artists and albums. Kept to a few dozen of each: it is read whenever the app comes
    /// forward (`updateAppShortcutParameters`), and the whole library is thousands.
    @MainActor
    func suggestedEntities() async throws -> [LibraryItemEntity] {
        guard let appState = await MusicIntentBridge.state() else { return [] }
        await appState.playlistStore.loadIfNeeded()
        let (artists, albums) = await appState.mostPlayedArtistsAndAlbums(limit: 40)
        return appState.playlistStore.playlists.prefix(60).map { LibraryItemEntity($0) }
            + artists.map { LibraryItemEntity($0) }
            + albums.map { LibraryItemEntity($0) }
    }

    /// A name Siri did not know, said when it asked "Which one?": anything in the library.
    @MainActor
    func entities(matching string: String) async throws -> [LibraryItemEntity] {
        guard let appState = await MusicIntentBridge.state() else { return [] }
        await appState.playlistStore.loadIfNeeded()
        let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]
        let playlists = appState.playlistStore.playlists.filter { $0.name.range(of: string, options: options) != nil }
        let found = try? await appState.client.search(
            query: string, artistCount: 5, albumCount: 10, songCount: 0, scope: appState.scope.scope
        )
        let items = playlists.prefix(5).map { LibraryItemEntity($0) }
            + (found?.artists ?? []).map { LibraryItemEntity($0) }
            + SearchRanking.oneOfEach(found?.albums ?? []).prefix(5).map { LibraryItemEntity($0) }
        // The very name first, whichever kind it is.
        let exact = items.filter { $0.name.compare(string, options: options) == .orderedSame }
        return exact + items.filter { $0.name.compare(string, options: options) != .orderedSame }
    }

    @MainActor
    func entities(for identifiers: [String]) async throws -> [LibraryItemEntity] {
        guard let appState = await MusicIntentBridge.state() else { return [] }
        var found: [LibraryItemEntity] = []
        for identifier in identifiers {
            let parts = identifier.split(separator: ":", maxSplits: 1).map(String.init)
            guard parts.count == 2 else { continue }
            switch parts[0] {
            case "playlist":
                await appState.playlistStore.loadIfNeeded()
                if let playlist = appState.playlistStore.playlists.first(where: { $0.id == parts[1] }) {
                    found.append(LibraryItemEntity(playlist))
                }
            case "artist":
                if let detail = try? await appState.client.artistDetail(id: parts[1]) {
                    found.append(LibraryItemEntity(Artist(id: detail.id, name: detail.name)))
                }
            case "album":
                if let detail = try? await appState.client.albumDetail(id: parts[1]) {
                    found.append(LibraryItemEntity(detail.summary))
                }
            default:
                continue
            }
        }
        return found
    }
}

struct PlayLibraryItemIntent: AppIntent {
    static let title: LocalizedStringResource = "Play Playlist, Artist or Album"
    static let description = IntentDescription("Plays a playlist, an artist or an album, by its name.")
    static let openAppWhenRun = true

    @Parameter(title: "Music")
    var item: LibraryItemEntity

    static var parameterSummary: some ParameterSummary {
        Summary("Play \(\.$item)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await item.play(in: appState, shuffled: false)
        return .result(dialog: "\(said)")
    }
}

struct ShuffleLibraryItemIntent: AppIntent {
    static let title: LocalizedStringResource = "Shuffle Playlist, Artist or Album"
    static let description = IntentDescription("Shuffles a playlist, an artist or an album, by its name.")
    static let openAppWhenRun = true

    @Parameter(title: "Music")
    var item: LibraryItemEntity

    static var parameterSummary: some ParameterSummary {
        Summary("Shuffle \(\.$item)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let said = await item.play(in: appState, shuffled: true)
        return .result(dialog: "\(said)")
    }
}

// MARK: - The song playing

/// A playlist to add the song playing to. Playlists only, unlike `LibraryItemEntity`.
struct PlaylistEntity: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Playlist"
    static let defaultQuery = PlaylistQuery()

    let id: String
    let name: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)")
    }
}

struct PlaylistQuery: EntityStringQuery {
    @MainActor
    private func playlists() async -> [Playlist] {
        guard let appState = await MusicIntentBridge.state() else { return [] }
        await appState.playlistStore.loadIfNeeded()
        return appState.playlistStore.playlists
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
        await playlists()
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
    static let description = IntentDescription("Loves the song playing, starts a radio from it, or adds it to a playlist.")
    static let openAppWhenRun = false

    @Parameter(title: "Action")
    var action: SongActionChoice

    @Parameter(title: "Playlist", description: "For adding the song to a playlist.")
    var playlist: PlaylistEntity?

    static var parameterSummary: some ParameterSummary {
        Summary("\(\.$action)") {
            \.$playlist
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        switch action {
        case .radio where !appState.player.isPlaying:
            // Music started from the background with nothing playing fails silently (the
            // top of this file), so a radio waits for something to be playing.
            return .result(dialog: "Start something playing first, then ask again.")
        case .addToPlaylist:
            var chosen = playlist
            if chosen == nil { chosen = try await $playlist.requestValue("Which playlist?") }
            guard let chosen else { return .result(dialog: "Which playlist?") }
            await appState.playlistStore.loadIfNeeded()
            guard let target = appState.playlistStore.playlists.first(where: { $0.id == chosen.id }) else {
                return .result(dialog: "I couldn't find the playlist \(chosen.name).")
            }
            let said = await appState.songAction(.addToPlaylist, playlist: target)
            return .result(dialog: "\(said)")
        case .skip:
            guard appState.player.currentSong != nil else { return .result(dialog: "Nothing is playing.") }
            appState.player.next()
            return .result(dialog: "Skipped.")
        case .pause:
            appState.player.pause()
            return .result(dialog: "Paused.")
        case .rateFive, .rateFour, .rateThree, .rateTwo, .rateOne:
            guard let song = appState.player.currentSong, let stars = action.stars else {
                return .result(dialog: "Nothing is playing.")
            }
            appState.userState.setRating(song, to: stars, current: -1)
            return .result(dialog: "Rated \(song.title) \(stars) \(stars == 1 ? "star" : "stars").")
        default:
            guard let songAction = action.action else { return .result(dialog: "I can't do that.") }
            let said = await appState.songAction(songAction)
            return .result(dialog: "\(said)")
        }
    }
}

// MARK: - Devices

/// One of the account's devices to play on, or this iPhone.
struct DeviceEntity: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Device"
    static let defaultQuery = DeviceQuery()

    /// "here", or the device's id (`RemoteControlServer.serverID`).
    let id: String
    let name: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)")
    }

    static let here = DeviceEntity(id: "here", name: "This iPhone")
}

struct DeviceQuery: EntityStringQuery {
    @MainActor
    private func devices() async -> [DeviceEntity] {
        guard let appState = await MusicIntentBridge.state() else { return [.here] }
        let others = appState.handoff?.players?.paired.map { DeviceEntity(id: $0.id, name: $0.name) } ?? []
        return [.here] + others
    }

    @MainActor
    func suggestedEntities() async throws -> [DeviceEntity] {
        await devices()
    }

    @MainActor
    func entities(matching string: String) async throws -> [DeviceEntity] {
        let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]
        return await devices().filter { $0.name.range(of: string, options: options) != nil }
    }

    @MainActor
    func entities(for identifiers: [String]) async throws -> [DeviceEntity] {
        await devices().filter { identifiers.contains($0.id) }
    }
}

/// Plays a playlist, artist or album on any of the account's devices: the way Play On in the
/// player does, so the device plays it and this iPhone shows it.
struct PlayOnDeviceIntent: AppIntent {
    static let title: LocalizedStringResource = "Play on a Device"
    static let description = IntentDescription("Plays a playlist, an artist or an album on this iPhone or one of your computers.")
    static let openAppWhenRun = true

    @Parameter(title: "Music")
    var item: LibraryItemEntity

    @Parameter(title: "Device")
    var device: DeviceEntity

    @Parameter(title: "Shuffle", default: false)
    var shuffle: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Play \(\.$item) on \(\.$device)") {
            \.$shuffle
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        guard let players = appState.handoff?.players else { return .result(dialog: "Music isn't ready yet.") }
        if device.id == DeviceEntity.here.id {
            if players.session != nil { await players.playHere(moving: false) }
        } else {
            guard let computer = players.paired.first(where: { $0.id == device.id }) else {
                return .result(dialog: "I can't find \(device.name).")
            }
            await players.select(computer)
            guard players.session?.computer.id == computer.id else {
                let why = players.problem ?? "I couldn't reach \(device.name)."
                return .result(dialog: "\(why)")
            }
        }
        let said = await item.play(in: appState, shuffled: shuffle)
        return .result(dialog: "\(said)")
    }
}

enum PlaybackActionChoice: String, AppEnum {
    case play, pause, toggle, next, previous

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Playback"
    static let caseDisplayRepresentations: [PlaybackActionChoice: DisplayRepresentation] = [
        .play: "Play", .pause: "Pause", .toggle: "Play or Pause", .next: "Next Song", .previous: "Previous Song",
    ]

    var command: RemoteCommand {
        switch self {
        case .play: RemoteCommand(.play)
        case .pause: RemoteCommand(.pause)
        case .toggle: RemoteCommand(.toggle)
        case .next: RemoteCommand(.next)
        case .previous: RemoteCommand(.previous)
        }
    }
}

/// Play, pause or skip here or on another device, without moving anything.
struct ControlPlaybackIntent: AppIntent {
    static let title: LocalizedStringResource = "Control Playback"
    static let description = IntentDescription("Plays, pauses or skips on this iPhone or on one of your computers.")
    static let openAppWhenRun = false

    @Parameter(title: "Action")
    var action: PlaybackActionChoice

    @Parameter(title: "Device", description: "Leave empty for wherever the music is.")
    var device: DeviceEntity?

    static var parameterSummary: some ParameterSummary {
        Summary("\(\.$action) on \(\.$device)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let player = appState.player
        guard let device, device.id != DeviceEntity.here.id,
              let players = appState.handoff?.players,
              let computer = players.paired.first(where: { $0.id == device.id })
        else {
            // Here, or wherever this iPhone is playing to: the player sends it there itself.
            switch action {
            case .play: player.play(handingOff: false)
            case .pause: player.pause()
            case .toggle: player.togglePlayPause()
            case .next: player.next()
            case .previous: player.previous()
            }
            return .result(dialog: "Done.")
        }
        let done = await players.send(action.command, to: computer)
        return .result(dialog: done ? "Done on \(computer.name)." : "I couldn't reach \(computer.name).")
    }
}

// MARK: - Asking about the music

enum MusicQuestionChoice: String, AppEnum {
    case whatsPlaying
    case topArtistsWeek, topSongsWeek, topArtistsMonth, topArtistsYear
    case timeWeek, timeMonth, timeYear

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Question"
    static let caseDisplayRepresentations: [MusicQuestionChoice: DisplayRepresentation] = [
        .whatsPlaying: DisplayRepresentation(title: "What's playing", synonyms: ["What song is this", "What is playing", "What's this song"]),
        .topArtistsWeek: DisplayRepresentation(title: "My top artists this week", synonyms: ["Who did I listen to most this week"]),
        .topSongsWeek: DisplayRepresentation(title: "My top songs this week", synonyms: ["What did I play most this week"]),
        .topArtistsMonth: DisplayRepresentation(title: "My top artists this month", synonyms: ["Who did I listen to most this month"]),
        .topArtistsYear: DisplayRepresentation(title: "My top artists this year", synonyms: ["Who did I listen to most this year"]),
        .timeWeek: DisplayRepresentation(title: "How much did I listen this week", synonyms: ["How much music did I play this week"]),
        .timeMonth: DisplayRepresentation(title: "How much did I listen this month", synonyms: ["How much music did I play this month"]),
        .timeYear: DisplayRepresentation(title: "How much did I listen this year", synonyms: ["How much music did I play this year"]),
    ]
}

/// What's playing, and the listening history, read out: from this iPhone's own copy of
/// every play, so it answers offline too.
struct AskMusicIntent: AppIntent {
    static let title: LocalizedStringResource = "Ask About My Music"
    static let description = IntentDescription("What's playing, your top artists and songs, and how much you've listened.")
    static let openAppWhenRun = false

    @Parameter(title: "Question")
    var question: MusicQuestionChoice

    static var parameterSummary: some ParameterSummary {
        Summary("\(\.$question)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let history = appState.history
        func names(_ ranked: [ListeningHistory.Ranked]) -> String {
            let top = ranked.prefix(3).map { "\($0.name) (\($0.count))" }
            switch top.count {
            case 0: return "nothing yet"
            case 1: return top[0]
            default: return top.dropLast().joined(separator: ", ") + " and " + top.last!
            }
        }
        func time(_ seconds: Int) -> String {
            let hours = Double(seconds) / 3600
            return hours >= 1 ? String(format: "%.1f hours", hours) : "\(seconds / 60) minutes"
        }
        switch question {
        case .whatsPlaying:
            if let song = appState.player.currentSong {
                let artist = song.displayArtist ?? song.artist ?? "someone"
                let where_ = appState.handoff?.players?.session.map { " on \($0.computer.name)" } ?? ""
                return .result(dialog: "\(song.title) by \(artist)\(where_).")
            }
            if let following = appState.handoff?.following { return .result(dialog: "Music is playing on \(following).") }
            return .result(dialog: "Nothing is playing.")
        case .topArtistsWeek: return .result(dialog: "This week: \(names(history.topArtists(in: .week, limit: 3))).")
        case .topSongsWeek: return .result(dialog: "This week: \(names(history.topSongs(in: .week, limit: 3))).")
        case .topArtistsMonth: return .result(dialog: "This month: \(names(history.topArtists(in: .month, limit: 3))).")
        case .topArtistsYear: return .result(dialog: "This year: \(names(history.topArtists(in: .year, limit: 3))).")
        case .timeWeek: return .result(dialog: "\(time(history.totalSeconds(in: .week))) this week.")
        case .timeMonth: return .result(dialog: "\(time(history.totalSeconds(in: .month))) this month.")
        case .timeYear: return .result(dialog: "\(time(history.totalSeconds(in: .year))) this year.")
        }
    }
}

// MARK: - Getting music

enum GrabKindChoice: String, AppEnum {
    case album, song

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Kind"
    static let caseDisplayRepresentations: [GrabKindChoice: DisplayRepresentation] = [.album: "Album", .song: "Song"]
}

/// Asks the server to get an album or a song from Soulseek (lossless, checked, added), the way
/// Search's Soulseek side does.
struct GetMusicIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Music"
    static let description = IntentDescription("Asks the server to find an album or a song on Soulseek and add it to your library.")
    static let openAppWhenRun = false

    @Parameter(title: "Artist")
    var artist: String

    @Parameter(title: "Title")
    var title: String

    @Parameter(title: "Kind", default: .album)
    var kind: GrabKindChoice

    static var parameterSummary: some ParameterSummary {
        Summary("Get the \(\.$kind) \(\.$title) by \(\.$artist)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        guard let appState = await MusicIntentBridge.state() else {
            return .result(dialog: "Music isn't signed in yet.")
        }
        let ask = SonicClient.GrabAsk(kind: kind == .album ? .album : .song, artist: artist, title: title, library: .myMusic)
        do {
            _ = try await appState.grab.ask(ask)
            return .result(dialog: "Asked for \(title) by \(artist). It's in Requests.")
        } catch {
            return .result(dialog: "The server couldn't take the request: \(error.localizedDescription)")
        }
    }
}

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
        updateAppShortcutParameters()
    }
}

/// The phrases Siri accepts without opening Shortcuts first.
///
/// `.applicationName` is **required** in every phrase — Apple will not register a shortcut
/// without it — and it expands to the app name *and* every entry in `INAlternativeAppNames`.
/// That is why those alternates exist: this app is called "Music", so "play my favourites
/// in Music" is heard as Apple Music, and a bare "play X" goes to whichever media app has
/// registered a media intent (Plexamp). Saying "in Navidrome" resolves it unambiguously.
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
