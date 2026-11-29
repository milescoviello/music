import Foundation

/// The songs skipped most, all time: the skip log counted against the play log.
enum SkipStats {
    struct Song: Identifiable, Sendable, Equatable {
        let title: String
        let artist: String
        let skips: Int
        /// The plays of the same title and artist, from every library copy of it.
        let plays: Int
        let key: String

        var id: String { key }
    }

    /// Songs skipped at least once, most skipped first, ties by title and then artist. Keyed as
    /// the charts key a song, by its title and artist, so a copy in each library is one song.
    static func mostSkipped<Play: ListenedPlay>(_ skips: [SkipMemory.Skip], plays: [Play], limit: Int = 10) -> [Song] {
        func key(_ title: String, _ artist: String) -> String {
            "\(SearchRanking.normalised(title))\u{1F}\(SearchRanking.normalised(artist))"
        }

        var skipped: [String: (title: String, artist: String, skips: Int)] = [:]
        for skip in skips {
            let name = key(skip.title, skip.artist)
            if var entry = skipped[name] {
                entry.skips += 1
                skipped[name] = entry
            } else {
                skipped[name] = (skip.title, skip.artist, 1)
            }
        }
        guard !skipped.isEmpty else { return [] }

        var played: [String: Int] = [:]
        for play in plays {
            let name = key(play.title, play.artist)
            if skipped[name] != nil { played[name, default: 0] += 1 }
        }

        return skipped
            .map { name, entry in
                Song(title: entry.title, artist: entry.artist, skips: entry.skips, plays: played[name] ?? 0, key: name)
            }
            .sorted { a, b in
                a.skips != b.skips ? a.skips > b.skips : (a.title, a.artist) < (b.title, b.artist)
            }
            .prefix(limit)
            .map { $0 }
    }
}
