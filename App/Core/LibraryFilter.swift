import Foundation

/// What one library holds, for cutting what spans both libraries (the play log, the server's
/// all-time lists, recent plays) down to the chosen one.
///
/// Its albums by id, and by name and artist: so a copy of one of its albums in the other
/// library counts here too, its plays with this copy's, and so do plays recorded before a
/// play kept its album's id.
struct LibraryFilter: Sendable, Equatable {
    private let albumIDs: Set<String>
    private let albumKeys: Set<String>
    private let artistIDs: Set<String>
    private let artistNames: Set<String>

    init(albums: [Album]) {
        var albumIDs = Set<String>(), albumKeys = Set<String>()
        var artistIDs = Set<String>(), artistNames = Set<String>()
        for album in albums {
            albumIDs.insert(album.id)
            let name = SearchRanking.normalised(album.name)
            if let id = album.artistId {
                albumKeys.insert(Self.key(name, id))
                artistIDs.insert(id)
            }
            if let artist = album.artist {
                let artist = SearchRanking.normalised(artist)
                albumKeys.insert(Self.key(name, artist))
                artistNames.insert(artist)
            }
        }
        self.albumIDs = albumIDs
        self.albumKeys = albumKeys
        self.artistIDs = artistIDs
        self.artistNames = artistNames
    }

    /// An album, or a play of a song on it: by the album's id, else by its name with its
    /// artist's id or name.
    func holdsAlbum(id: String?, name: String, artistID: String?, artist: String?) -> Bool {
        if let id, albumIDs.contains(id) { return true }
        let name = SearchRanking.normalised(name)
        if let artistID, albumKeys.contains(Self.key(name, artistID)) { return true }
        if let artist, albumKeys.contains(Self.key(name, SearchRanking.normalised(artist))) { return true }
        return false
    }

    func holds(_ album: Album) -> Bool {
        holdsAlbum(id: album.id, name: album.name, artistID: album.artistId, artist: album.artist)
    }

    func holds(_ song: Song) -> Bool {
        holdsAlbum(id: song.albumId, name: song.album ?? "", artistID: song.artistId, artist: song.artist)
    }

    /// A playlist with one of this library's songs on it, or with none at all: an empty one
    /// is every library's, so a playlist just made is there to add to.
    func holdsPlaylist(of songs: [Song]) -> Bool {
        songs.isEmpty || songs.contains { holds($0) }
    }

    func holds(_ play: ChartPlay) -> Bool {
        holdsAlbum(id: play.albumID, name: play.album, artistID: play.artistID, artist: play.artist)
    }

    /// A recent play (`PlayOrigin`) of an album or an artist this library holds. A playlist
    /// or a station is not one library's, and stays.
    func holds(_ origin: PlayOrigin) -> Bool {
        switch origin {
        case let .album(id, name, artist, _): return holdsAlbum(id: id, name: name, artistID: nil, artist: artist)
        case let .artist(id, name, _): return holdsArtist(id: id, name: name)
        case .playlist, .station: return true
        }
    }

    /// The recent plays to show: this library's, or every one with no filter.
    static func recent(_ origins: [PlayOrigin], in filter: LibraryFilter?) -> [PlayOrigin] {
        guard let filter else { return origins }
        return origins.filter(filter.holds)
    }

    /// A rated song, album or artist this library holds.
    func holds(_ item: Opinions.Item) -> Bool {
        switch item.about {
        case .song: holdsAlbum(id: item.albumID, name: item.album ?? "", artistID: item.artistID, artist: item.artist)
        case .album: holdsAlbum(id: item.id, name: item.title, artistID: item.artistID, artist: item.artist)
        case .artist: holdsArtist(id: item.id, name: item.title)
        }
    }

    /// An artist with an album here, by id, else by name.
    func holdsArtist(id: String?, name: String) -> Bool {
        if let id, artistIDs.contains(id) { return true }
        return artistNames.contains(SearchRanking.normalised(name))
    }

    /// Where it is the album page that opens, and the plays that rank it: each album once
    /// with the plays of every copy (`Charts.mergingCopies`), shown as this library's copy,
    /// and only the ones this library holds. Every one, merged, with no filter.
    static func mostPlayed(_ albums: [Album], in filter: LibraryFilter?) -> [Album] {
        guard let filter else { return Charts.mergingCopies(albums) }
        // This library's own copy first, so it is the one that stands for the rest.
        let own = { (album: Album) in filter.albumIDs.contains(album.id) }
        let ordered = albums.filter(own) + albums.filter { !own($0) }
        return Charts.mergingCopies(ordered).filter(own)
    }

    private static func key(_ name: String, _ artist: String) -> String {
        "\(name)\u{1F}\(artist)"
    }
}
