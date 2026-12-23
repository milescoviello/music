import Foundation

/// All of this exists because of one number: 95% of this library has never been played.
/// A client that only ever shows recently-added and most-played is a client that shows the
/// same 5% forever.
enum Rediscovery {
    /// Main-actor because `RelativeDateTimeFormatter` is not `Sendable` and building one
    /// per row is measurably slow in a list.
    @MainActor
    static func lastPlayedText(_ date: Date?) -> String {
        guard let date else { return "Never" }
        return relativeFormatter.localizedString(for: date, relativeTo: .now)
    }

    @MainActor
    private static let relativeFormatter: RelativeDateTimeFormatter = {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .full
        return formatter
    }()

    /// Random rather than paged: at that proportion one random page is a better sample
    /// than the first page of anything, and it gives a different answer each time, which
    /// is the whole point of the section.
    @MainActor
    static func neverPlayed(
        appState: AppState,
        scope: LibraryScope,
        limit: Int = 30
    ) async -> [Song] {
        let pool = (try? await appState.client.randomSongs(size: 200, scope: scope)) ?? []
        return Array(pool.filter { $0.allTimePlays == 0 }.prefix(limit))
    }

    /// The window is ±1 day, because a single date is often empty and the point is the
    /// memory, not the anniversary. Reads the app's own log, since the server keeps only
    /// the *last* play of each track.
    @MainActor
    static func plays(
        from history: ListeningHistory,
        daysAgo: Int,
        window: Int = 1,
        now: Date = .now
    ) -> [ListeningHistory.Play] {
        let calendar = Calendar.current
        guard let target = calendar.date(byAdding: .day, value: -daysAgo, to: now) else { return [] }

        let start = calendar.startOfDay(for: calendar.date(byAdding: .day, value: -window, to: target) ?? target)
        let end = calendar.date(byAdding: .day, value: window + 1, to: calendar.startOfDay(for: target)) ?? target

        var seen: Set<String> = []
        return history.plays
            .filter { $0.at >= start && $0.at < end }
            .filter { seen.insert($0.songID).inserted }
            .sorted { $0.at > $1.at }
    }

    /// `getSong.view`, one request each, which is why the caller passes a handful rather
    /// than a day's listening. A track that has since been deleted from the library simply
    /// drops out — better than a row that does nothing when tapped.
    @MainActor
    static func resolve(
        _ plays: [ListeningHistory.Play],
        appState: AppState,
        limit: Int = 12
    ) async -> [Song] {
        var songs: [Song] = []
        for play in plays.prefix(limit) {
            if let song = try? await appState.client.song(id: play.songID) {
                songs.append(song)
            }
        }
        return songs
    }
}

extension ForgottenFavourites {
    /// The list is fetched once, and the shelf kept offering the very songs being played
    /// from it (2026-11-03).
    @MainActor
    func remaining(after history: ListeningHistory, limit: Int = .max) -> [Song] {
        let since = Date.now.addingTimeInterval(-30 * 86_400)
        var played: Set<String> = []
        // Oldest first, so the month is at the end.
        for play in history.plays.reversed() {
            guard play.at >= since else { break }
            played.insert(MixEngine.identity(title: play.title, artist: play.artist))
        }
        return Array(songs.lazy.filter { !played.contains(MixEngine.identity($0)) }.prefix(limit))
    }
}
