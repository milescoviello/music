import Foundation

struct LastPlay: Sendable {
    let id: String
    let at: Date?
}

struct ForgottenFavourites: Sendable {
    var songs: [Song] = []
    /// Absent means never played, which is not the same as unknown.
    var lastPlayed: [String: Date] = [:]
}

extension ForgottenFavourites {
    /// `lastPlays` does not cover another library's favourites, or more than 200: those go at
    /// the end.
    init(starred: [Song], lastPlays: [LastPlay], limit: Int) {
        guard !starred.isEmpty else { return }
        for row in lastPlays {
            if let played = row.at { lastPlayed[row.id] = played }
        }
        let byID = Dictionary(starred.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var seen: Set<String> = []
        for row in lastPlays {
            guard let song = byID[row.id], seen.insert(song.id).inserted else { continue }
            songs.append(song)
        }
        songs += starred.filter { !seen.contains($0.id) }
        songs = Array(songs.prefix(limit))
    }
}
