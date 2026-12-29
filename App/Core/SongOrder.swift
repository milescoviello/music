import Foundation

enum SongSort: String, CaseIterable, Identifiable, Sendable {
    case own, added, title, artist, album, year, plays, length

    var id: String { rawValue }

    var title: String {
        switch self {
        case .own: return "My Order"
        case .added: return "Date Added"
        case .title: return "Title"
        case .artist: return "Artist"
        case .album: return "Album"
        case .year: return "Year"
        case .plays: return "Most Played"
        case .length: return "Length"
        }
    }

    var directions: (natural: String, reversed: String)? {
        switch self {
        case .own: return nil
        case .added: return ("Oldest First", "Newest First")
        case .title, .artist, .album: return ("A to Z", "Z to A")
        case .year: return ("Newest First", "Oldest First")
        case .plays: return ("Most First", "Fewest First")
        case .length: return ("Longest First", "Shortest First")
        }
    }
}

struct SongOrder: RawRepresentable, Equatable, Sendable {
    var by: SongSort
    var isReversed = false

    static let own = SongOrder(by: .own)

    init(by: SongSort, isReversed: Bool = false) {
        self.by = by
        self.isReversed = isReversed
    }

    init?(rawValue: String) {
        let isReversed = rawValue.hasPrefix("-")
        guard let by = SongSort(rawValue: isReversed ? String(rawValue.dropFirst()) : rawValue) else { return nil }
        self.init(by: by, isReversed: isReversed)
    }

    var rawValue: String { (isReversed ? "-" : "") + by.rawValue }

    /// The playlist's own places in the order they are shown, as its songs are moved and removed by place.
    func places(in playlist: PlaylistDetail) -> [Int] {
        let songs = playlist.songs
        let own = Array(songs.indices)
        let added: [Int]
        switch (by, playlist.addedOrder) {
        case (.own, _), (.added, nil): return own
        case let (.added, order?): added = Self.ranks(of: songs, in: order)
        default: added = own
        }
        let keys = songs.indices.map { Key(songs[$0], added: added[$0]) }
        return own.sorted { placeA, placeB in
            let (a, b) = (keys[placeA], keys[placeB])
            if by == .year, a.year == nil || b.year == nil {
                // Songs of no known year stay at the end either way round.
                if (a.year == nil) != (b.year == nil) { return b.year == nil }
            } else {
                let first = first(a, b)
                if first != .orderedSame { return (first == .orderedAscending) != isReversed }
            }
            let ties = a.afterTies(b, by: by)
            return ties == .orderedSame ? placeA < placeB : ties == .orderedAscending
        }
    }

    func songs(of playlist: PlaylistDetail) -> [Song] {
        let songs = playlist.songs
        return places(in: playlist).map { songs[$0] }
    }

    private func first(_ a: Key, _ b: Key) -> ComparisonResult {
        switch by {
        case .own: return .orderedSame
        case .added: return a.added.compared(to: b.added)
        case .title: return a.title.localizedStandardCompare(b.title)
        case .artist: return a.artist.localizedStandardCompare(b.artist)
        case .album: return a.album.localizedStandardCompare(b.album)
        case .year: return (b.year ?? 0).compared(to: a.year ?? 0)
        case .plays: return b.plays.compared(to: a.plays)
        case .length: return b.length.compared(to: a.length)
        }
    }

    private struct Key {
        let title, artist, album: String
        let onAlbum: Int
        let year: Int?
        let plays, length, added: Int

        init(_ song: Song, added: Int) {
            title = NameOrder.key(song.title)
            artist = NameOrder.key(song.artist ?? "")
            album = NameOrder.key(song.album ?? "")
            onAlbum = song.albumOrder
            year = song.year.flatMap { $0 > 0 ? $0 : nil }
            plays = song.playCount ?? 0
            length = song.duration ?? 0
            self.added = added
        }

        func afterTies(_ other: Key, by sort: SongSort) -> ComparisonResult {
            let orders: [() -> ComparisonResult] = [
                { artist.localizedStandardCompare(other.artist) },
                { album.localizedStandardCompare(other.album) },
                { onAlbum.compared(to: other.onAlbum) },
            ]
            let from: Int
            switch sort {
            case .title, .plays, .length, .year: from = 0
            case .artist: from = 1
            case .album: from = 2
            case .own, .added: from = orders.count
            }
            for order in orders[from...] {
                let result = order()
                if result != .orderedSame { return result }
            }
            return .orderedSame
        }
    }

    private static func ranks(of songs: [Song], in order: [String]) -> [Int] {
        var places: [String: [Int]] = [:]
        for (rank, id) in order.enumerated().reversed() { places[id, default: []].append(rank) }
        return songs.enumerated().map { place, song in places[song.id]?.popLast() ?? order.count + place }
    }
}

private extension Int {
    func compared(to other: Int) -> ComparisonResult {
        self == other ? .orderedSame : self < other ? .orderedAscending : .orderedDescending
    }
}
