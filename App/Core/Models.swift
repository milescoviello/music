import Foundation

enum AlbumSort: String, CaseIterable, Identifiable, Sendable {
    case recent
    case newest
    case frequent
    case alphabeticalByName
    case random

    var id: String { rawValue }

    var title: String {
        switch self {
        case .recent: return "Recently Played"
        case .newest: return "Recently Added"
        case .frequent: return "Most Played"
        case .alphabeticalByName: return "A–Z"
        case .random: return "Random"
        }
    }
}

protocol PayloadKeyed {
    static var payloadKey: String { get }
}

struct Album: Codable, Identifiable, Hashable, Sendable {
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

    // OpenSubsonic. Every one optional and appended, so a cached album written before they
    // existed still decodes, and a server that predates them simply leaves them nil.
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

    var isFavorite: Bool { starred != nil }
    var lastPlayedAt: Date? { ServerDate.parse(played) }
    var addedAt: Date? { ServerDate.parse(created) }
    var kind: ReleaseKind { ReleaseKind(album: self) }
}

struct NamedItem: Codable, Hashable, Sendable {
    let name: String
}

struct ItemDate: Codable, Hashable, Sendable {
    var year: Int?
    var month: Int?
    var day: Int?
}

extension ItemDate {
    var spelledOut: String? {
        guard let year, year > 0 else { return nil }
        guard let month,
              let parsed = Calendar.current.date(from: DateComponents(year: year, month: month, day: day ?? 1))
        else { return String(year) }
        return parsed.formatted(day == nil ? .dateTime.month(.wide).year() : .dateTime.day().month(.wide).year())
    }
}

struct ArtistLink: Codable, Hashable, Sendable {
    let id: String
    let name: String
}

struct ReplayGain: Codable, Hashable, Sendable {
    var trackGain: Double?
    var albumGain: Double?
    var trackPeak: Double?
    var albumPeak: Double?
    /// A gain the server applies on top, for formats whose tags are relative to a
    /// different reference (Opus R128). Usually absent or zero.
    var baseGain: Double?
}

/// Case order is the order on the page.
enum ReleaseKind: String, CaseIterable, Sendable {
    case album
    case singleOrEP
    case live
    case compilation
    case soundtrack
    case remix
    case other

    var title: String {
        switch self {
        case .album: return "Albums"
        case .singleOrEP: return "Singles & EPs"
        case .live: return "Live"
        case .compilation: return "Compilations"
        case .soundtrack: return "Soundtracks"
        case .remix: return "Remixes"
        case .other: return "Other"
        }
    }

    /// The first type that settles it, in precedence order. A live compilation is filed as
    /// live, and a soundtrack single as a soundtrack, because those are the words that
    /// describe what it sounds like. With no types at all it is an album -- that is what
    /// every release was before tags said otherwise -- unless it holds one song: a lone
    /// download of a hit, untyped, sat among the albums under the song's own name.
    init(album: Album) {
        let types = Set((album.releaseTypes ?? []).map { $0.lowercased() })
        if types.contains("live") {
            self = .live
        } else if types.contains("soundtrack") {
            self = .soundtrack
        } else if types.contains("compilation") || album.isCompilation == true {
            self = .compilation
        } else if types.contains("remix") {
            self = .remix
        } else if types.contains("single") || types.contains("ep") {
            self = .singleOrEP
        } else if types.isEmpty, album.songCount == 1 {
            self = .singleOrEP
        } else if types.isEmpty || types.contains("album") {
            self = .album
        } else {
            self = .other
        }
    }
}

struct Song: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let title: String
    var album: String?
    var albumId: String?
    var artist: String?
    var artistId: String?
    var coverArt: String?
    var duration: Int?
    var track: Int?
    var discNumber: Int?
    var year: Int?
    var genre: String?
    var size: Int64?
    var suffix: String?
    var contentType: String?
    var bitRate: Int?
    var bitDepth: Int?
    var samplingRate: Int?
    var channelCount: Int?
    var starred: String?
    var userRating: Int?
    var playCount: Int?

    var replayGain: ReplayGain?
    var played: String?
    var created: String?
    var bpm: Int?
    var comment: String?
    var genres: [NamedItem]?
    var moods: [String]?
    var artists: [ArtistLink]?
    var albumArtists: [ArtistLink]?
    var displayArtist: String?

    var isFavorite: Bool { starred != nil }
    var lastPlayedAt: Date? { ServerDate.parse(played) }

    var albumOrder: Int { (discNumber ?? 1) * 1000 + (track ?? 0) }

    /// The album artist when the server says who that is, else the track artist. What
    /// "same artist" means for a DJ or a mix: a guest verse should not count as a new
    /// artist.
    var primaryArtistID: String? { albumArtists?.first?.id ?? artistId }
}

struct Artist: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    var albumCount: Int?
    var coverArt: String?
    var artistImageUrl: String?
    var starred: String?
}

struct MusicFolder: Codable, Identifiable, Hashable, Sendable {
    let id: Int
    let name: String
}

struct Playlist: Codable, Identifiable, Hashable, Sendable {
    let id: String
    let name: String
    var comment: String?
    var owner: String?
    var songCount: Int?
    var duration: Int?
    var coverArt: String?
    var changed: String?
    /// True for a smart playlist, which fills itself, and for someone else's: the server
    /// refuses additions to both.
    var readonly: Bool?
}

struct Genre: Codable, Hashable, Sendable, Identifiable {
    let value: String
    var songCount: Int?
    var albumCount: Int?

    var id: String { value }
}

struct AlbumRef: Hashable, Sendable {
    let id: String
    let name: String
    var artist: String?
    var coverArt: String?

    init(id: String, name: String, artist: String? = nil, coverArt: String? = nil) {
        self.id = id
        self.name = name
        self.artist = artist
        self.coverArt = coverArt
    }

    init(_ album: Album) {
        self.init(id: album.id, name: album.name, artist: album.artist, coverArt: album.coverArt)
    }
}

struct ArtistRef: Hashable, Sendable {
    let id: String
    let name: String
    var coverArt: String?

    init(id: String, name: String, coverArt: String? = nil) {
        self.id = id
        self.name = name
        self.coverArt = coverArt
    }

    init(_ artist: Artist) {
        self.init(id: artist.id, name: artist.name, coverArt: artist.coverArt)
    }
}

struct PlaylistRef: Hashable, Sendable {
    let id: String
    let name: String
    var coverArt: String?

    init(id: String, name: String, coverArt: String? = nil) {
        self.id = id
        self.name = name
        self.coverArt = coverArt
    }

    init(_ playlist: Playlist) {
        self.init(id: playlist.id, name: playlist.name, coverArt: playlist.coverArt)
    }
}

extension Int {
    var asDuration: String {
        let minutes = self / 60
        let seconds = self % 60
        return String(format: "%d:%02d", minutes, seconds)
    }

    var asLongDuration: String {
        let hours = self / 3600
        let minutes = (self % 3600) / 60
        if hours > 0 { return "\(hours) hr \(minutes) min" }
        return "\(minutes) min"
    }
}

extension Int64 {
    var asFileSize: String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .file
        return formatter.string(fromByteCount: self)
    }

    /// The track cache's sizes. Its limit is chosen in binary megabytes (1 GB is
    /// 1,024 MB), which `asFileSize` counts in thousands as Files does -- the 1 GB choice
    /// read "1.07 GB". The limit and what is in use are both shown this way, so a full
    /// cache reads as exactly its limit.
    var asCacheSize: String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .binary
        return formatter.string(fromByteCount: self)
    }
}
