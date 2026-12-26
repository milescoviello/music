import Foundation

struct PlaylistSuggestions: Equatable, Sendable {
    static let shownCount = 6
    static let seedCount = 6
    static let askedOfEach = 30
    static let perArtist = 2

    private(set) var shown: [Song] = []
    private var waiting: [Song] = []

    init() {}

    init(near: [Song], playlist: [Song]) {
        var byArtist: [String: Int] = [:]
        let fitting = PlaylistMembership.missing(near, from: playlist).filter { song in
            if let stars = song.userRating, (1..<3).contains(stars) { return false }
            guard let artist = song.artist else { return true }
            byArtist[artist, default: 0] += 1
            return byArtist[artist, default: 0] <= Self.perArtist
        }
        shown = Array(fitting.prefix(Self.shownCount))
        waiting = Array(fitting.dropFirst(Self.shownCount))
    }

    var hasRunShort: Bool { shown.count < Self.shownCount }

    static func addedLast(in playlist: [Song]) -> [String] {
        playlist.suffix(seedCount).reversed().map(\.id)
    }

    static func takingTurns(_ lists: [[String]]) -> [String] {
        var seen: Set<String> = []
        return (0..<(lists.map(\.count).max() ?? 0))
            .flatMap { rank in lists.compactMap { $0.indices.contains(rank) ? $0[rank] : nil } }
            .filter { seen.insert($0).inserted }
    }

    mutating func leaveOut(_ present: [Song]) {
        waiting = PlaylistMembership.missing(waiting, from: present)
        shown = shown.compactMap { song in
            guard PlaylistMembership.missing([song], from: present).isEmpty else { return song }
            return waiting.isEmpty ? nil : waiting.removeFirst()
        }
    }
}
