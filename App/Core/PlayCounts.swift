import Foundation

/// All-time plays from the listening history, by recording, album and artist: every
/// device's plays, the server's own log and the imports (YouTube, Apple Music, Spotify),
/// since the first play. The server's `playCount` is none of that: one copy's plays, only
/// those scrobbled to it, only since it was set up; a song kept in both libraries showed
/// half its plays, and a song played for years before then showed none.
///
/// A recording goes by title and artist (`Charts.trackKey`), so both libraries' copies are
/// one. An album goes by its name and artist, and, for a compilation the album's own artist
/// does not match, by its name. An artist by name. Built once, off the main thread, and
/// kept with each play: any count shown is a lookup.
struct PlayCounts: Sendable, Equatable {
    private var songs: [String: Int] = [:]
    private var albums: [String: Int] = [:]
    private var albumNames: [String: Int] = [:]
    private var artists: [String: Int] = [:]

    init() {}

    init(_ plays: some Sequence<ListeningHistory.Play>) {
        for play in plays { add(play) }
    }

    mutating func add(_ play: ListeningHistory.Play) {
        songs[Self.song(play.title, play.artist), default: 0] += 1
        let artist = Self.name(play.artist)
        artists[artist, default: 0] += 1
        guard play.album != Charts.unknownAlbum, !play.album.isEmpty else { return }
        let album = Self.name(play.album)
        albums["\(album)\u{1F}\(artist)", default: 0] += 1
        albumNames[album, default: 0] += 1
    }

    /// Every play of this recording, from either library's copy.
    func of(_ song: Song) -> Int {
        songs[Self.song(song.title, song.artist ?? "Unknown Artist")] ?? 0
    }

    /// Every play of this album's songs. A compilation's plays are under each track's own
    /// artist, so one whose album artist matched none of them goes by its name alone.
    func of(_ album: Album) -> Int {
        let name = Self.name(album.name)
        if let artist = album.artist, let count = albums["\(name)\u{1F}\(Self.name(artist))"] {
            return count
        }
        return albumNames[name] ?? 0
    }

    func of(artist name: String) -> Int {
        artists[Self.name(name)] ?? 0
    }

    private static func song(_ title: String, _ artist: String) -> String {
        "\(name(title))\u{1F}\(name(artist))"
    }

    private static func name(_ text: String) -> String {
        SearchRanking.normalised(text)
    }
}

/// The counts as last made, for code off the main actor and for plain functions over songs
/// (the mixes' "never played", Deep Cuts, the best-of lists): set by `ListeningHistory`
/// whenever they change.
final class SharedPlayCounts: @unchecked Sendable {
    static let shared = SharedPlayCounts()
    private let lock = NSLock()
    private var counts = PlayCounts()

    func set(_ counts: PlayCounts) {
        lock.lock()
        self.counts = counts
        lock.unlock()
    }

    func read() -> PlayCounts {
        lock.lock()
        defer { lock.unlock() }
        return counts
    }
}

extension Song {
    /// Its plays, all time: the whole listening history's, or the server's count for this
    /// copy where that says more (Plex's imported counts, a player the history never heard).
    var allTimePlays: Int {
        max(SharedPlayCounts.shared.read().of(self), playCount ?? 0)
    }
}

extension Album {
    /// As `Song.allTimePlays`, for every song of the album.
    var allTimePlays: Int {
        max(SharedPlayCounts.shared.read().of(self), playCount ?? 0)
    }
}
