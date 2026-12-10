import Foundation

/// The songs played most between two moments, most played first: what Siri's Get Most Played
/// Songs tool answers with, and what a playlist of a month's favourites is made from.
enum MostPlayed {
    /// One play, as the ranking reads it.
    struct Play: Sendable {
        let songID: String
        let title: String
        let artist: String
        let at: Date
    }

    struct Entry: Equatable, Sendable {
        /// The id the song's latest play in the window had: the server gives a song a new id
        /// when its file moves, and the latest is the one that still plays.
        let songID: String
        let title: String
        let artist: String
        let count: Int
    }

    /// One entry per title and artist, as the Stats page counts songs; ties go by title,
    /// then artist, so the order is the same every time.
    static func songs(_ plays: [Play], from start: Date, to end: Date, limit: Int) -> [Entry] {
        var counted: [String: (latest: Play, count: Int)] = [:]
        for play in plays where play.at >= start && play.at <= end && !play.title.isEmpty {
            let key = "\(play.title)\u{1F}\(play.artist)"
            if let seen = counted[key] {
                counted[key] = (play.at > seen.latest.at ? play : seen.latest, seen.count + 1)
            } else {
                counted[key] = (play, 1)
            }
        }
        return counted.values
            .map { Entry(songID: $0.latest.songID, title: $0.latest.title, artist: $0.latest.artist, count: $0.count) }
            .sorted { a, b in a.count != b.count ? a.count > b.count : (a.title, a.artist) < (b.title, b.artist) }
            .prefix(max(limit, 0))
            .map { $0 }
    }
}
