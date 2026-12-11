import CryptoKit
import Foundation

/// The library's whole listing, as the Rust core keeps it for search (`library_listing_json`):
/// what Spotlight is given, and what Siri's music is looked up in by id without asking the
/// server. Only the fields those need are read.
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

    /// What the chosen library holds of it (`LibraryFilter`), or all of it.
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

    /// What changes when anything Spotlight shows changes: names and ids, not play counts.
    func digest(playlists: [Playlist]) -> String {
        var hash = SHA256()
        func add(_ parts: String?...) {
            for part in parts { hash.update(data: Data((part ?? "").utf8)); hash.update(data: Data([0x1F])) }
        }
        for song in songs { add(song.id, song.title, song.displayArtist ?? song.artist, song.album, song.albumId) }
        for album in albums { add(album.id, album.name, album.artist) }
        for artist in artists { add(artist.id, artist.name) }
        for playlist in playlists { add(playlist.id, playlist.name, playlist.owner) }
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }
}

/// The listing read once and kept: a Siri request looks a few ids up in it, and reading the
/// whole file for each would take longer than the request.
actor LibraryListingStore {
    static let shared = LibraryListingStore()

    private var kept: (listing: LibraryListing, songs: [String: Int], albums: [String: Int], artists: [String: Int], at: Date)?

    /// The listing, read again when the kept copy is an hour old (the core fetches it anew
    /// every six); nil until the core has fetched it once.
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
