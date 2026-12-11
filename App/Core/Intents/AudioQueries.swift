import AppIntents
import Foundation
import MediaIntents

// How Siri gets the library's music as its own types (`AudioEntities`): by id from the listing
// kept on the phone (the server for anything newer), and by name from the library searched on
// the phone, as Search does.

@available(iOS 27.0, *)
@MainActor
enum AudioLookup {
    /// The library searched on the phone for `text`, best first (`search_library_json`).
    static func search(_ text: String) async -> (songs: [Song], albums: [Album], artists: [Artist]) {
        struct Found: Decodable {
            let artist: [Artist]
            let album: [Album]
            let song: [Song]
        }
        let json = await Task.detached(priority: .userInitiated) { searchLibraryJson(query: text) }.value
        guard let json else { return ([], [], []) }
        do {
            let found = try JSONDecoder().decode(Found.self, from: Data(json.utf8))
            // The phone's index is both libraries': cut to the chosen one.
            guard let library = await MusicIntentBridge.state()?.libraryFilter else {
                return (found.song, found.album, found.artist)
            }
            return (found.song.filter { library.holds($0) }, found.album.filter { library.holds($0) },
                    found.artist.filter { library.holdsArtist(id: $0.id, name: $0.name) })
        } catch {
            MusicIntentBridge.log("the library on this phone answered unreadably: \(error)")
            return ([], [], [])
        }
    }

    /// The chosen library's playlists (`PlaylistStore.shown`), or every one, for looking one
    /// up by id: an id Siri kept stays good whichever library is chosen.
    static func playlists(all: Bool = false) async -> [Playlist] {
        guard let appState = await MusicIntentBridge.state() else { return [] }
        await appState.playlistStore.loadIfNeeded()
        return all ? appState.playlistStore.playlists : appState.playlistStore.shown
    }

    static func playlists(named text: String) async -> [Playlist] {
        let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]
        return await playlists().filter { $0.name.range(of: text, options: options) != nil }
    }

    static func songs(_ ids: [String]) async -> [AudioSong] {
        var found: [AudioSong] = []
        for id in ids {
            if let listed = await LibraryListingStore.shared.song(id) {
                found.append(AudioSong(listed))
            } else if let appState = await MusicIntentBridge.state(), let song = try? await appState.client.song(id: id) {
                found.append(AudioSong(song))
            }
        }
        return found
    }

    static func albums(_ ids: [String]) async -> [AudioAlbum] {
        var found: [AudioAlbum] = []
        for id in ids {
            if let listed = await LibraryListingStore.shared.album(id) {
                found.append(AudioAlbum(id: listed.id, title: listed.name, artistName: listed.artist ?? "", artistID: listed.artistId))
            } else if let appState = await MusicIntentBridge.state(), let album = try? await appState.client.albumDetail(id: id) {
                found.append(AudioAlbum(album.summary))
            }
        }
        return found
    }

    static func artists(_ ids: [String]) async -> [AudioArtist] {
        var found: [AudioArtist] = []
        for id in ids {
            if let listed = await LibraryListingStore.shared.artist(id) {
                found.append(AudioArtist(id: listed.id, name: listed.name))
            } else if let appState = await MusicIntentBridge.state(), let artist = try? await appState.client.artistDetail(id: id) {
                found.append(AudioArtist(id: artist.id, name: artist.name))
            }
        }
        return found
    }
}

@available(iOS 27.0, *)
struct AudioSongQuery: EntityStringQuery {
    @MainActor
    func entities(for identifiers: [String]) async throws -> [AudioSong] {
        await AudioLookup.songs(identifiers)
    }

    @MainActor
    func entities(matching string: String) async throws -> [AudioSong] {
        await AudioLookup.search(string).songs.map(AudioSong.init)
    }
}

@available(iOS 27.0, *)
struct AudioAlbumQuery: EntityStringQuery {
    @MainActor
    func entities(for identifiers: [String]) async throws -> [AudioAlbum] {
        await AudioLookup.albums(identifiers)
    }

    @MainActor
    func entities(matching string: String) async throws -> [AudioAlbum] {
        await AudioLookup.search(string).albums.map(AudioAlbum.init)
    }
}

@available(iOS 27.0, *)
struct AudioArtistQuery: EntityStringQuery {
    @MainActor
    func entities(for identifiers: [String]) async throws -> [AudioArtist] {
        await AudioLookup.artists(identifiers)
    }

    @MainActor
    func entities(matching string: String) async throws -> [AudioArtist] {
        await AudioLookup.search(string).artists.map { AudioArtist(id: $0.id, name: $0.name) }
    }
}

/// Every playlist: a few hundred at most, so Siri is given them all.
@available(iOS 27.0, *)
struct AudioPlaylistQuery: EnumerableEntityQuery, EntityStringQuery {
    @MainActor
    func allEntities() async throws -> [AudioPlaylist] {
        await AudioLookup.playlists().map(AudioPlaylist.init)
    }

    @MainActor
    func entities(for identifiers: [String]) async throws -> [AudioPlaylist] {
        await AudioLookup.playlists(all: true).filter { identifiers.contains($0.id) }.map(AudioPlaylist.init)
    }

    @MainActor
    func entities(matching string: String) async throws -> [AudioPlaylist] {
        await AudioLookup.playlists(named: string).map(AudioPlaylist.init)
    }
}

/// What to play when Siri is asked for music it did not find on its own: the library searched
/// on the phone for what was said, or, for "play something", the songs played most this month.
@available(iOS 27.0, *)
extension AudioItem {
    struct Search: IntentValueQuery {
        @MainActor
        func values(for input: AudioSearch) async throws -> [AudioItem] {
            switch input.criteria {
            case let .searchQuery(text):
                let found = await AudioLookup.search(text)
                let items = await AudioLookup.playlists(named: text).map { AudioItem.playlist(AudioPlaylist($0)) }
                    + found.artists.prefix(5).map { .artist(AudioArtist(id: $0.id, name: $0.name)) }
                    + found.albums.prefix(5).map { .album(AudioAlbum($0)) }
                    + found.songs.prefix(10).map { .song(AudioSong($0)) }
                MusicIntentBridge.log("Siri looked for “\(text)”: \(items.isEmpty ? "nothing" : items.prefix(5).map { "“\($0.name)”" }.joined(separator: ", "))")
                return items
            case .unspecified:
                guard let appState = await MusicIntentBridge.state() else { return [] }
                let month = Calendar.current.date(byAdding: .month, value: -1, to: .now) ?? .now
                let top = appState.history.mostPlayedSongs(from: month, to: .now, limit: 25)
                return await AudioLookup.songs(top.map(\.songID)).map { .song($0) }
            case .url:
                return []
            @unknown default:
                return []
            }
        }
    }
}
