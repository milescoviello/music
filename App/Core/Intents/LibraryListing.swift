import Foundation

struct LibraryListing: Decodable, Sendable {
    struct ListedSong: Decodable, Sendable {
        let id: String
        let title: String
        let artist: String?
        let displayArtist: String?
        let artistId: String?
        let album: String?
        let albumId: String?
    }

    struct ListedAlbum: Decodable, Sendable {
        let id: String
        let name: String
        let artist: String?
        let artistId: String?
    }

    struct ListedArtist: Decodable, Sendable {
        let id: String
        let name: String
    }

    let songs: [ListedSong]
    let albums: [ListedAlbum]
    let artists: [ListedArtist]

    init(songs: [ListedSong], albums: [ListedAlbum], artists: [ListedArtist]) {
        self.songs = songs
        self.albums = albums
        self.artists = artists
    }

    func kept(by filter: LibraryFilter?) -> LibraryListing {
        guard let filter else { return self }
        return LibraryListing(
            songs: songs.filter {
                filter.holdsAlbum(id: $0.albumId, name: $0.album ?? "", artistID: $0.artistId, artist: $0.artist)
            },
            albums: albums.filter { filter.holdsAlbum(id: $0.id, name: $0.name, artistID: $0.artistId, artist: $0.artist) },
            artists: artists.filter { filter.holdsArtist(id: $0.id, name: $0.name) }
        )
    }

    /// Names and ids, not play counts: those change with every play and Spotlight never shows them.
    func spotlightItems(playlists: [Playlist]) -> [String: UInt64] {
        typealias Contents = SpotlightContents
        var items: [String: UInt64] = [:]
        items.reserveCapacity(songs.count + albums.count + artists.count + playlists.count)
        for song in songs {
            items["song:\(song.id)"] = Contents.hash(song.title, song.displayArtist ?? song.artist, song.album)
        }
        for album in albums { items["album:\(album.id)"] = Contents.hash(album.name, album.artist) }
        for artist in artists { items["artist:\(artist.id)"] = Contents.hash(artist.name) }
        for playlist in playlists { items["playlist:\(playlist.id)"] = Contents.hash(playlist.name) }
        return items
    }
}

/// The listing read once and kept: a Siri request looks a few ids up in it, and reading the
/// whole file for each would take longer than the request.
actor LibraryListingStore {
    static let shared = LibraryListingStore()

    private var kept: (listing: LibraryListing, songs: [String: Int], albums: [String: Int], artists: [String: Int], at: Date)?

    func listing() -> LibraryListing? {
        if let kept, Date.now.timeIntervalSince(kept.at) < 3600 { return kept.listing }
        guard let json = libraryListingJson() else { return kept?.listing }
        do {
            let listing = try JSONDecoder().decode(LibraryListing.self, from: Data(json.utf8))
            func positions(_ ids: [String]) -> [String: Int] {
                Dictionary(ids.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
            }
            kept = (listing, positions(listing.songs.map(\.id)), positions(listing.albums.map(\.id)),
                    positions(listing.artists.map(\.id)), .now)
            return listing
        } catch {
            MusicIntentBridge.log("the library's listing is unreadable: \(error)")
            return kept?.listing
        }
    }

    func song(_ id: String) -> LibraryListing.ListedSong? {
        guard let listing = listing(), let at = kept?.songs[id] else { return nil }
        return listing.songs[at]
    }

    func album(_ id: String) -> LibraryListing.ListedAlbum? {
        guard let listing = listing(), let at = kept?.albums[id] else { return nil }
        return listing.albums[at]
    }

    func artist(_ id: String) -> LibraryListing.ListedArtist? {
        guard let listing = listing(), let at = kept?.artists[id] else { return nil }
        return listing.artists[at]
    }
}
