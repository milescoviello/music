import AppIntents
import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

// MARK: - Songs, playlists, artists and albums

/// A song, a playlist, an artist or an album: what "Play <name> in Sonic" names. One kind for
/// all four rather than four, because an app has ten App Shortcuts, and one phrase can
/// then reach every one of them; Siri tells them apart by the names it was given
/// (`suggestedEntities`), and asks when one name is two things. The whole library is in
/// Spotlight as these (`SpotlightLibrary`): Siri's tools find music only there.
struct LibraryItemEntity: AppEntity, IndexedEntity {
    enum Kind: String, Sendable {
        case playlist, artist, album, song
    }

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Music"
    static let defaultQuery = LibraryItemQuery()

    /// "playlist:<id>", "artist:<id>", "album:<id>", "song:<id>": the server's id, and which
    /// list it is an id in.
    let id: String
    let name: String
    /// What Siri reads to tell two of the same name apart, and what Spotlight keeps.
    @Property(title: "Kind and Artist")
    var detail: String
    @Property(title: "Artist")
    var artist: String?
    @Property(title: "Album")
    var album: String?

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
        artist = album.artist
    }

    init(_ album: LibraryListing.ListedAlbum) {
        self.init(Album(id: album.id, name: album.name, artist: album.artist, artistId: album.artistId))
    }

    init(_ song: LibraryListing.ListedSong) {
        id = "song:\(song.id)"
        name = song.title
        let by = song.displayArtist ?? song.artist
        detail = by.map { "Song by \($0)" } ?? "Song"
        artist = by
        album = song.album
    }

    init(_ song: Song) {
        self.init(LibraryListing.ListedSong(
            id: song.id, title: song.title, artist: song.artist, displayArtist: song.displayArtist,
            artistId: song.artistId, album: song.album, albumId: song.albumId
        ))
    }

    /// What Spotlight keeps: the name, the kind, and for a song or an album who made it.
    var attributeSet: CSSearchableItemAttributeSet {
        let set = CSSearchableItemAttributeSet(contentType: kind == .song ? .audio : .content)
        set.displayName = name
        set.title = name
        set.contentDescription = detail
        set.artist = artist
        set.album = album
        return set
    }

    /// The songs it plays, in order.
    @MainActor
    func songs(in appState: AppState) async -> AppState.Songs {
        switch kind {
        case .song:
            guard let song = try? await appState.client.song(id: serverID) else {
                return .missing("I couldn't reach your library for \(name).")
            }
            return .found([song], name: song.title)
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

    /// Plays it from the top, or shuffled, and says so; or says why it can't.
    @MainActor
    func play(in appState: AppState, shuffled: Bool) async -> String {
        switch await songs(in: appState) {
        case let .missing(said):
            return said
        case let .found(songs, name):
            appState.player.play(songs: songs, startingAt: 0, source: name, shuffled: shuffled)
            return shuffled ? "Shuffling \(name)." : "Playing \(name)."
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
                if let listed = await LibraryListingStore.shared.artist(parts[1]) {
                    found.append(LibraryItemEntity(Artist(id: listed.id, name: listed.name)))
                } else if let detail = try? await appState.client.artistDetail(id: parts[1]) {
                    found.append(LibraryItemEntity(Artist(id: detail.id, name: detail.name)))
                }
            case "album":
                if let listed = await LibraryListingStore.shared.album(parts[1]) {
                    found.append(LibraryItemEntity(listed))
                } else if let detail = try? await appState.client.albumDetail(id: parts[1]) {
                    found.append(LibraryItemEntity(detail.summary))
                }
            case "song":
                if let listed = await LibraryListingStore.shared.song(parts[1]) {
                    found.append(LibraryItemEntity(listed))
                } else if let song = try? await appState.client.song(id: parts[1]) {
                    found.append(LibraryItemEntity(song))
                }
            default:
                continue
            }
        }
        return found
    }
}

struct PlayLibraryItemIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play Music"
    static let description = IntentDescription(
        "Plays a song, a playlist, an artist or an album from your library, from the top.",
        searchKeywords: ["play", "listen", "put on"]
    )

    @Parameter(title: "Music", description: "The song, playlist, artist or album in the library.")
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
    static let title: LocalizedStringResource = "Shuffle Music"
    static let description = IntentDescription(
        "Plays a playlist, an artist or an album from your library in random order.",
        searchKeywords: ["shuffle", "random"]
    )

    @Parameter(title: "Music", description: "The playlist, artist or album in the library.")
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

/// Spotlight asks for the library again when its copy was lost.
@available(iOS 27.0, *)
extension LibraryItemQuery: IndexedEntityQuery {
    func reindexEntities(for identifiers: [String], indexDescription: CSSearchableIndexDescription) async throws {
        try await SpotlightLibrary.put(identifiers)
    }

    func reindexAllEntities(indexDescription: CSSearchableIndexDescription) async throws {
        try await SpotlightLibrary.refresh(force: true)
    }
}
