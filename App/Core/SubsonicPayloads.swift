import Foundation

// Every list field stays optional with a `?? []` accessor: Navidrome omits the key
// entirely rather than returning an empty array when there are no results.

struct MusicFolders: Decodable, PayloadKeyed, Sendable {
    let musicFolder: [MusicFolder]?
    static var payloadKey: String { "musicFolders" }
}

struct AlbumList2: Decodable, PayloadKeyed, Sendable {
    let album: [Album]?
    static var payloadKey: String { "albumList2" }
}

struct AlbumDetail: Codable, PayloadKeyed, Identifiable, Sendable {
    let id: String
    let name: String
    var artist: String?
    var artistId: String?
    var coverArt: String?
    var songCount: Int?
    var duration: Int?
    var year: Int?
    var genre: String?
    var starred: String?
    var song: [Song]?

    var playCount: Int?
    var played: String?
    var userRating: Int?
    var created: String?
    var releaseTypes: [String]?
    var recordLabels: [NamedItem]?
    var isCompilation: Bool?
    var genres: [NamedItem]?
    var moods: [String]?
    var originalReleaseDate: ItemDate?
    var releaseDate: ItemDate?

    static var payloadKey: String { "album" }

    var songs: [Song] { (song ?? []).sorted { $0.albumOrder < $1.albumOrder } }
    var isFavorite: Bool { starred != nil }
    var hasMultipleDiscs: Bool { Set(songs.map { $0.discNumber ?? 1 }).count > 1 }

    var summary: Album {
        Album(
            id: id, name: name, artist: artist, artistId: artistId, coverArt: coverArt,
            songCount: songCount, duration: duration, year: year, genre: genre,
            starred: starred, playCount: playCount, played: played, userRating: userRating,
            created: created, releaseTypes: releaseTypes, recordLabels: recordLabels,
            isCompilation: isCompilation, genres: genres, moods: moods,
            originalReleaseDate: originalReleaseDate, releaseDate: releaseDate
        )
    }
}

struct ArtistIndex: Codable, Hashable, Sendable, Identifiable {
    let name: String
    let artist: [Artist]?

    var id: String { name }
    var artists: [Artist] { artist ?? [] }
}

struct FolderIndexes: Decodable, PayloadKeyed, Sendable {
    let index: [ArtistIndex]?
    static var payloadKey: String { "indexes" }
}

struct MusicDirectory: Decodable, PayloadKeyed, Sendable {
    let id: String
    let name: String
    var parent: String?
    var child: [DirectoryChild]?

    static var payloadKey: String { "directory" }

    var folders: [DirectoryChild] { (child ?? []).filter(\.isDir) }
    var songs: [Song] { (child ?? []).filter { !$0.isDir }.map(\.song).sorted { $0.albumOrder < $1.albumOrder } }
}

struct DirectoryChild: Decodable, Identifiable, Sendable {
    let isDir: Bool
    let song: Song

    var id: String { song.id }

    private enum CodingKeys: String, CodingKey { case isDir }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        isDir = try container.decodeIfPresent(Bool.self, forKey: .isDir) ?? false
        song = try Song(from: decoder)
    }
}

struct FetchedSongs: Decodable, PayloadKeyed, Sendable {
    let song: [Song]
    static var payloadKey: String { "songs" }
}

struct ArtistsRoot: Decodable, PayloadKeyed, Sendable {
    let index: [ArtistIndex]?
    static var payloadKey: String { "artists" }
}

struct ArtistDetail: Codable, PayloadKeyed, Identifiable, Sendable {
    let id: String
    let name: String
    var coverArt: String?
    var artistImageUrl: String?
    var albumCount: Int?
    var starred: String?
    var album: [Album]?

    static var payloadKey: String { "artist" }

    var albums: [Album] { (album ?? []).sorted { ($0.year ?? 0) > ($1.year ?? 0) } }
    var isFavorite: Bool { starred != nil }
}

/// Comes from the server's metadata agents (Last.fm, Spotify), empty on a server without them
/// configured: a normal state, not an error.
struct ArtistInfo: Codable, PayloadKeyed, Sendable {
    var biography: String?
    var musicBrainzId: String?
    var lastFmUrl: String?
    var largeImageUrl: String?
    var similarArtist: [Artist]?

    static var payloadKey: String { "artistInfo2" }

    var similarArtists: [Artist] { similarArtist ?? [] }

    var plainBiography: String? { ServerText.plain(biography) }
}

struct AlbumInfo: Codable, PayloadKeyed, Sendable {
    var notes: String?
    var musicBrainzId: String?
    var lastFmUrl: String?

    static var payloadKey: String { "albumInfo" }

    var plainNotes: String? { ServerText.plain(notes) }
}

enum ServerText {
    /// Last.fm text ends with a "Read more on Last.fm" anchor. The prose is worth showing;
    /// the link and the tags are not. Nil for anything that is empty once they are gone.
    static func plain(_ html: String?) -> String? {
        guard var text = html?.trimmingCharacters(in: .whitespacesAndNewlines),
              !text.isEmpty
        else { return nil }
        if let anchor = text.range(of: "<a ") { text = String(text[..<anchor.lowerBound]) }
        text = text.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }
}

struct TopSongs: Decodable, PayloadKeyed, Sendable {
    let song: [Song]?
    static var payloadKey: String { "topSongs" }
}

struct Playlists: Decodable, PayloadKeyed, Sendable {
    let playlist: [Playlist]?
    static var payloadKey: String { "playlists" }
}

struct PlaylistDetail: Codable, PayloadKeyed, Identifiable, Sendable {
    let id: String
    let name: String
    var comment: String?
    var owner: String?
    var songCount: Int?
    var duration: Int?
    var coverArt: String?
    var entry: [Song]?

    static var payloadKey: String { "playlist" }

    var songs: [Song] { entry ?? [] }
}

struct Genres: Decodable, PayloadKeyed, Sendable {
    let genre: [Genre]?
    static var payloadKey: String { "genres" }
}

struct SongsByGenre: Decodable, PayloadKeyed, Sendable {
    let song: [Song]?
    static var payloadKey: String { "songsByGenre" }
}

struct Starred2: Codable, PayloadKeyed, Sendable {
    var song: [Song]?
    var album: [Album]?
    var artist: [Artist]?

    static var payloadKey: String { "starred2" }

    var songs: [Song] { song ?? [] }
    var albums: [Album] { album ?? [] }
    var artists: [Artist] { artist ?? [] }
}

struct RandomSongs: Decodable, PayloadKeyed, Sendable {
    let song: [Song]?
    static var payloadKey: String { "randomSongs" }
}

struct SearchResult3: Codable, PayloadKeyed, Sendable {
    var artist: [Artist]?
    var album: [Album]?
    var song: [Song]?

    static var payloadKey: String { "searchResult3" }

    var artists: [Artist] { artist ?? [] }
    var albums: [Album] { album ?? [] }
    var songs: [Song] { song ?? [] }
    var isEmpty: Bool { artists.isEmpty && albums.isEmpty && songs.isEmpty }
}

struct LyricsList: Decodable, PayloadKeyed, Sendable {
    let structuredLyrics: [StructuredLyrics]?
    static var payloadKey: String { "lyricsList" }
}

/// Decoded tolerantly on purpose: the songLyrics v2 extension may add word-level
/// timing fields, and unknown keys must not break decoding. Encodable too, because
/// lyrics are cached to disk alongside downloaded audio.
struct StructuredLyrics: Codable, Hashable, Sendable {
    var displayArtist: String?
    var displayTitle: String?
    var lang: String?
    var offset: Int?
    var synced: Bool
    var line: [LyricLine]?

    var lines: [LyricLine] { line ?? [] }
}

struct SavedQueue: Codable, PayloadKeyed, Sendable {
    var entry: [Song]?
    var current: String?
    var position: Int?
    var changed: String?
    /// The `c=` client name that saved it. Ours is skipped, so the app never adopts
    /// its own save back over a queue the user has since changed locally.
    var changedBy: String?

    static var payloadKey: String { "playQueue" }

    var songs: [Song] { entry ?? [] }

    var changedAt: Date? { ServerDate.parse(changed) }
}

struct NowPlayingEntry: Codable, Identifiable, Sendable {
    let id: String
    var title: String?
    var artist: String?
    var album: String?
    var coverArt: String?
    var playerName: String?
    var username: String?
    var minutesAgo: Int?
}

struct NowPlayingList: Codable, PayloadKeyed, Sendable {
    var entry: [NowPlayingEntry]?
    static var payloadKey: String { "nowPlaying" }
}

struct ScanStatus: Codable, PayloadKeyed, Sendable {
    var scanning: Bool
    var count: Int?
    var folderCount: Int?
    var lastScan: String?
    var scanType: String?
    var elapsedTime: Int?

    static var payloadKey: String { "scanStatus" }

    var lastScanAt: Date? { ServerDate.parse(lastScan) }
}

struct CreatedPlaylist: Decodable, PayloadKeyed, Sendable {
    let playlist: Playlist
    static var payloadKey: String { "playlist" }

    /// The payload *is* the playlist, so the key is consumed by the envelope and this
    /// wrapper decodes from the same object rather than from a nested one.
    init(from decoder: Decoder) throws {
        playlist = try Playlist(from: decoder)
    }
}

struct SimilarSongs: Decodable, PayloadKeyed, Sendable {
    let song: [Song]?
    static var payloadKey: String { "similarSongs2" }
}

struct FetchedSong: Decodable, PayloadKeyed, Sendable {
    let song: Song
    static var payloadKey: String { "song" }

    init(from decoder: Decoder) throws {
        song = try Song(from: decoder)
    }
}

/// **Not** `savePlayQueue`, which stores one position for the whole queue and is how this
/// app and desktop Feishin share a session. A bookmark is per song, survives the queue
/// being replaced, and is what a two-hour live set or a DJ mix needs. Don't merge them.
struct BookmarkList: Decodable, PayloadKeyed, Sendable {
    var bookmark: [Bookmark]?
    static var payloadKey: String { "bookmarks" }
}

struct Bookmark: Decodable, Sendable, Identifiable {
    let entry: Song
    /// Milliseconds — the unit `savePlayQueue` uses, not the seconds `scrobble` wants.
    let position: Int
    var comment: String?
    var created: String?
    var changed: String?

    var id: String { entry.id }
    var seconds: Double { Double(position) / 1_000 }
}

struct LyricLine: Codable, Hashable, Sendable {
    var start: Int?
    let value: String
}
