import Foundation
import Observation

@MainActor
@Observable
final class HomeModel {
    var recentlyPlayed: [Album] = []
    var recentlyAdded: [Album] = []
    var mostPlayed: [Album] = []
    var favoriteSongs: [Song] = []
    var forgotten = ForgottenFavourites()
    var onThisDay: [(album: Album, years: Int)] = []
    var bestOfLastYear: [Album] = []
    var notPlayedLately: [Album] = []
    var moreInGenre: (name: String, albums: [Album])?
    var mostPlayedThisMonth: [Album] = []
    var hasLoaded = false
    @ObservationIgnored private var frequent: [Album] = []
    @ObservationIgnored private var starred: [Song] = []
    @ObservationIgnored private var lastPlays: [LastPlay]?
    @ObservationIgnored private var shelvesLeft = 0
    @ObservationIgnored private var loading: (library: String, task: Task<Void, Never>)?
    @ObservationIgnored private var askedAgain = false
    @ObservationIgnored private var arrived: [String] = []

    var monthTitle: String {
        let period = ChartPeriod.current(.month)
        return "Most Played in \(period.start.formatted(.dateTime.month(.wide)))"
    }

    var lastYear: Int { Calendar.current.component(.year, from: .now) - 1 }

    func cut(to filter: LibraryFilter?) {
        mostPlayed = Array(LibraryFilter.mostPlayed(frequent, in: filter).prefix(12))
    }

    var isEmpty: Bool {
        recentlyPlayed.isEmpty && recentlyAdded.isEmpty
            && mostPlayed.isEmpty && favoriteSongs.isEmpty && forgotten.songs.isEmpty
            && onThisDay.isEmpty && bestOfLastYear.isEmpty && notPlayedLately.isEmpty
            && mostPlayedThisMonth.isEmpty
    }

    /// One load at a time for a library: on a weak connection the server comes back again and
    /// again, and a load for each return put their requests in each other's way.
    ///
    /// `settled`, from a pull to refresh, is waited for before anything is shown: shelves
    /// changing height while the page springs back left it stuck pulled down.
    func load(from source: HomeSource, library: String,
              settled: (@MainActor @Sendable () async -> Void)? = nil) async {
        if let loading, loading.library == library {
            askedAgain = true
            await loading.task.value
            return
        }
        loading?.task.cancel()
        askedAgain = false
        let task = Task {
            repeat {
                askedAgain = false
                await run(source, settled: settled)
            } while askedAgain && !Task.isCancelled
            if !Task.isCancelled { loading = nil }
        }
        loading = (library, task)
        await task.value
    }

    private func run(_ source: HomeSource, settled: (@MainActor @Sendable () async -> Void)?) async {
        let pass = Pass(began: .now, settled: settled)
        arrived = []
        shelvesLeft = 4
        if isEmpty { await showSaved(source) }

        let parts = [
            Task {
                let albums = await source.played()
                await self.show("played", pass) { self.showPlayed(albums); self.shelfArrived() }
                guard albums != nil, !Task.isCancelled else { return }
                await self.loadGenre(source, pass)
            },
            Task {
                let albums = await source.added()
                await self.show("added", pass) { self.showAdded(albums); self.shelfArrived() }
            },
            Task {
                let albums = await source.frequent()
                await self.show("most played", pass) { self.showFrequent(albums, source.filter()); self.shelfArrived() }
            },
            Task {
                let songs = await source.starred()
                await self.show("favourites", pass) { self.showStarred(songs); self.shelfArrived() }
            },
            Task {
                let plays = await source.lastPlays()
                await self.show("last plays", pass) { self.lastPlays = plays; self.showForgotten() }
            },
            Task {
                let albums = await source.month()
                await self.show("month", pass) { self.mostPlayedThisMonth = albums }
            },
            Task {
                guard let shelves = await self.calendar(source.savedLibrary()) else { return }
                await self.show("saved library", pass) { self.show(shelves) }
            },
            Task {
                guard let shelves = await self.calendar(source.library()) else { return }
                await self.show("all albums", pass) { self.show(shelves) }
            },
        ]
        await withTaskCancellationHandler {
            for part in parts { await part.value }
        } onCancel: {
            parts.forEach { $0.cancel() }
        }
        let line = "loaded in \(String(format: "%.2f", Date.now.timeIntervalSince(pass.began)))s: "
            + arrived.joined(separator: ", ") + (Task.isCancelled ? " (cancelled)" : "")
        await Diagnostics.shared.record("home", line)
    }

    private struct Pass: Sendable {
        let began: Date
        let settled: (@MainActor @Sendable () async -> Void)?
    }

    private func show(_ name: String, _ pass: Pass, _ change: () -> Void) async {
        await pass.settled?()
        guard !Task.isCancelled else { return }
        change()
        arrived.append("\(name) \(String(format: "%.2f", Date.now.timeIntervalSince(pass.began)))s")
    }

    private func showSaved(_ source: HomeSource) async {
        let saved = await source.saved()
        guard !Task.isCancelled else { return }
        showPlayed(saved.played)
        showAdded(saved.added)
        showFrequent(saved.frequent, source.filter())
        showStarred(saved.starred)
        hasLoaded = !isEmpty
    }

    private func shelfArrived() {
        shelvesLeft -= 1
        if shelvesLeft == 0 { hasLoaded = true }
    }

    private func showPlayed(_ albums: [Album]?) {
        if let albums { recentlyPlayed = SearchRanking.oneOfEach(albums) }
    }

    private func showAdded(_ albums: [Album]?) {
        if let albums { recentlyAdded = SearchRanking.oneOfEach(albums) }
    }

    private func showFrequent(_ albums: [Album]?, _ filter: LibraryFilter?) {
        guard let albums else { return }
        frequent = albums
        cut(to: filter)
    }

    private func showStarred(_ songs: [Song]?) {
        guard let songs else { return }
        starred = songs
        favoriteSongs = Array(songs.prefix(4))
        showForgotten()
    }

    private func showForgotten() {
        if let lastPlays { forgotten = ForgottenFavourites(starred: starred, lastPlays: lastPlays, limit: 12) }
    }

    private func loadGenre(_ source: HomeSource, _ pass: Pass) async {
        guard let genre = recentlyPlayed.lazy.compactMap(\.mainGenre).first(where: { !$0.isEmpty }),
              let albums = await source.genre(genre) else { return }
        let seen = Set(recentlyPlayed.map(\.id))
        let fresh = SearchRanking.oneOfEach(albums.filter { !seen.contains($0.id) })
        await show("genre", pass) { self.moreInGenre = fresh.isEmpty ? nil : (genre, fresh) }
    }

    private struct Calendars: Sendable {
        let onThisDay: [(album: Album, years: Int)]
        let bestOf: [Album]
        let notPlayed: [Album]
    }

    private func calendar(_ albums: [Album]?) async -> Calendars? {
        guard let albums else { return nil }
        let year = lastYear
        let sixMonthsAgo = Calendar.current.date(byAdding: .month, value: -6, to: .now) ?? .now
        return await Task.detached(priority: .userInitiated) {
            Calendars(
                onThisDay: LibraryFacets.onThisDay(albums, on: .now),
                bestOf: LibraryFacets.bestOf(year: year, in: albums),
                notPlayed: LibraryFacets.notPlayedSince(sixMonthsAgo, in: albums)
            )
        }.value
    }

    private func show(_ shelves: Calendars) {
        onThisDay = shelves.onThisDay
        bestOfLastYear = shelves.bestOf
        notPlayedLately = shelves.notPlayed
    }
}
