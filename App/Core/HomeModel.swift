import Foundation
import Observation

/// Home's shelves, loaded together: the server's album lists, favourites, the forgotten
/// favourites, this month's chart from the local history, a genre to explore, and the
/// shelves cut from the whole album list. Moved here from `HomeView` so the Linux build's
/// Home is the same model.
@MainActor
@Observable
final class HomeModel {
    var recentlyPlayed: [Album] = []
    var recentlyAdded: [Album] = []
    var mostPlayed: [Album] = []
    var favoriteSongs: [Song] = []
    var forgotten = Rediscovery.Forgotten()
    var onThisDay: [(album: Album, years: Int)] = []
    var bestOfLastYear: [Album] = []
    var notPlayedLately: [Album] = []
    var moreInGenre: (name: String, albums: [Album])?
    var mostPlayedThisMonth: [Album] = []
    var hasLoaded = false
    /// Both libraries' most played albums, as the server lists them: `mostPlayed` is cut
    /// from them for the chosen library, and again when its albums come in (`cut`).
    @ObservationIgnored private var frequent: [Album] = []

    /// Plexamp's "Most Played in October": whichever month the chart opens on.
    var monthTitle: String {
        let period = ChartPeriod.current(.month)
        return "Most Played in \(period.start.formatted(.dateTime.month(.wide)))"
    }

    var lastYear: Int { Calendar.current.component(.year, from: .now) - 1 }

    /// The month's chart, from the play log. Again after `HistoryRepair` gives plays new
    /// ids, which is after Home first loads.
    func loadMonth(appState: AppState) async {
        // Worked out off the main actor: it is the whole log, up to 20,000 plays, at the
        // moment Home is first drawn and being scrolled. Which, at launch, may be before
        // the log has been read.
        await appState.history.loaded()
        let history = appState.history.shown
        let month = ChartPeriod.current(.month)
        let monthRows = await Task.detached(priority: .userInitiated) {
            Charts.topAlbums(history.map { $0.chartPlay }, in: month, limit: 12)
        }.value
        mostPlayedThisMonth = monthRows.compactMap { row in
            guard let id = row.albumID else { return nil }
            var album = Album(id: id, name: row.title)
            album.artist = row.subtitle
            album.coverArt = row.coverArt
            return album
        }
    }

    /// Most Played for the chosen library (`LibraryFilter.mostPlayed`), or both.
    func cut(to filter: LibraryFilter?) {
        mostPlayed = Array(LibraryFilter.mostPlayed(frequent, in: filter).prefix(12))
    }

    var isEmpty: Bool {
        recentlyPlayed.isEmpty && recentlyAdded.isEmpty
            && mostPlayed.isEmpty && favoriteSongs.isEmpty && forgotten.songs.isEmpty
            && onThisDay.isEmpty && bestOfLastYear.isEmpty && notPlayedLately.isEmpty
            && mostPlayedThisMonth.isEmpty
    }

    /// Shelves load concurrently and a failing shelf is simply dropped: one dead
    /// endpoint should not replace the whole screen with an error.
    ///
    /// Each goes through `appState.cached`, so Home is the same screen offline as on --
    /// which it was not before: every shelf simply came back empty, and an empty Home
    /// reads as a broken app rather than an offline one.
    ///
    /// `settled`, from a pull to refresh, is waited for between fetching the shelves and
    /// showing them: shelves changing height while the page springs back left it stuck
    /// pulled down. At rest at the top they can change all they like.
    func load(appState: AppState, scope: LibraryScope,
              settled: (@MainActor @Sendable () async -> Void)? = nil) async {
        appState.beginLoadPass()
        let began = Date.now
        var steps: [String] = []
        func step(_ name: String, since: inout Date) {
            steps.append("\(name) \(String(format: "%.2f", Date.now.timeIntervalSince(since)))s")
            since = .now
        }
        var mark = began
        defer {
            let line = "loaded in \(String(format: "%.2f", Date.now.timeIntervalSince(began)))s: "
                + steps.joined(separator: ", ") + (Task.isCancelled ? " (cancelled)" : "")
            Task { await Diagnostics.shared.record("home", line) }
        }

        let client = appState.client
        let key = scope.cacheKey

        async let played: [Album]? = appState.cached(CacheKey.shelf("recent", key)) {
            try await client.albums(type: .recent, size: 12, scope: scope)
        }
        async let added: [Album]? = appState.cached(CacheKey.shelf("newest", key)) {
            try await client.albums(type: .newest, size: 12, scope: scope)
        }
        // Forty, merged down to twelve: an album in both folders has its plays split
        // between two rows, and only both together say where it belongs. Both libraries'
        // with one chosen too, for the plays of its copies, and the most the server gives,
        // since its albums may be few among both libraries' top forty.
        let frequentSize = scope.folderID == nil ? 40 : 500
        async let frequent: [Album]? = appState.cached(CacheKey.shelf("frequent-\(frequentSize)", LibraryScope.all.cacheKey)) {
            try await client.albums(type: .frequent, size: frequentSize)
        }
        async let starred: Starred2? = appState.cached(CacheKey.starred(key)) {
            try await client.starred(scope: scope)
        }
        // Not cached: it is derived from two calls, and offline the starred list it is
        // built from is already served from the cache above.
        // A few spare: the shelf shows three, and drops each one as it is played.
        async let neglected = Rediscovery.forgottenFavourites(appState: appState, scope: scope, limit: 12)

        let fetched = (played: await played, added: await added, frequent: await frequent,
                       starred: await starred, forgotten: await neglected)
        step("shelves", since: &mark)
        if let settled {
            await settled()
            step("page settled", since: &mark)
        }

        // One of each: the two library folders hold many albums twice.
        recentlyPlayed = SearchRanking.oneOfEach(fetched.played ?? [])
        recentlyAdded = SearchRanking.oneOfEach(fetched.added ?? [])
        self.frequent = fetched.frequent ?? []
        cut(to: appState.history.filter)
        favoriteSongs = Array((fetched.starred?.songs ?? []).prefix(4))
        forgotten = fetched.forgotten
        hasLoaded = true

        // From this phone's own history: the server counts plays but never dates them.
        await loadMonth(appState: appState)
        step("month", since: &mark)

        // The shelves cut from the whole album list. After the rest, so they never hold
        // Home up; the list itself is kept on disk and only refetched every few hours.
        if let genre = recentlyPlayed.lazy.compactMap(\.mainGenre).first(where: { !$0.isEmpty }) {
            let seen = Set(recentlyPlayed.map(\.id))
            let albums = (try? await client.albums(type: .random, size: 20, scope: scope, genre: genre)) ?? []
            let fresh = SearchRanking.oneOfEach(albums.filter { !seen.contains($0.id) })
            moreInGenre = fresh.isEmpty ? nil : (genre, fresh)
            step("genre", since: &mark)
        }

        let index = appState.libraryIndex
        await index.ensureLoaded(scope: scope)
        step("all albums", since: &mark)
        // The same, for a few thousand albums run through the calendar.
        let albums = index.albums
        let year = lastYear
        let sixMonthsAgo = Calendar.current.date(byAdding: .month, value: -6, to: .now) ?? .now
        let facets = await Task.detached(priority: .userInitiated) {
            (
                onThisDay: LibraryFacets.onThisDay(albums, on: .now),
                bestOf: LibraryFacets.bestOf(year: year, in: albums),
                notPlayed: LibraryFacets.notPlayedSince(sixMonthsAgo, in: albums)
            )
        }.value
        onThisDay = facets.onThisDay
        bestOfLastYear = facets.bestOf
        notPlayedLately = facets.notPlayed
        step("calendar", since: &mark)
    }
}
