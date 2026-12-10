import AppIntents
import Foundation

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

    /// The songs it plays, in order.
    @MainActor
    func songs(in appState: AppState) async -> AppState.Songs {
        switch kind {
        case .playlist:
            await appState.playlistStore.loadIfNeeded()
            guard let playlist = appState.playlistStore.playlists.first(where: { $0.id == serverID }) else {
                return .missing("I couldn't find the playlist \(name).")
            }
            return await appState.songs(of: playlist)
        case .artist:
            return await appState.songs(of: Artist(id: serverID, name: name))
        case .album:
            return await appState.songs(of: Album(id: serverID, name: name))
        case nil:
            return .missing("I couldn't find \(name).")
        }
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
        let names = appState.playlistStore.playlists.prefix(60).map { LibraryItemEntity($0) }
            + artists.map { LibraryItemEntity($0) }
            + albums.map { LibraryItemEntity($0) }
        // iOS asks once for each shortcut that takes a name: one line, then a count.
        let counted = "\(min(appState.playlistStore.playlists.count, 60)) playlists, \(artists.count) artists, \(albums.count) albums"
        RequestLog.shared.repeating("siri", key: "names \(counted)", "names for Siri: \(counted)")
        return names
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
        let answer = exact + items.filter { $0.name.compare(string, options: options) != .orderedSame }
        MusicIntentBridge.log("looked for “\(string)”: \(answer.isEmpty ? "nothing" : answer.prefix(5).map { "“\($0.name)” (\($0.id))" }.joined(separator: ", "))")
        return answer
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

struct PlayLibraryItemIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play Playlist, Artist or Album"
    static let description = IntentDescription("Plays a playlist, an artist or an album, by its name.")

    @Parameter(title: "Music", description: "The playlist, artist or album in the library, by its name.")
    var item: LibraryItemEntity

    static var parameterSummary: some ParameterSummary {
        Summary("Play \(\.$item)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Play: “\(item.name)” (\(item.id))")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await item.play(in: appState, shuffled: false) }
        return MusicIntentBridge.answer(said)
    }
}

struct ShuffleLibraryItemIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Shuffle Playlist, Artist or Album"
    static let description = IntentDescription("Shuffles a playlist, an artist or an album, by its name.")

    @Parameter(title: "Music", description: "The playlist, artist or album in the library, by its name.")
    var item: LibraryItemEntity

    static var parameterSummary: some ParameterSummary {
        Summary("Shuffle \(\.$item)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Shuffle: “\(item.name)” (\(item.id))")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await item.play(in: appState, shuffled: true) }
        return MusicIntentBridge.answer(said)
    }
}
