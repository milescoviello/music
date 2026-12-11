import Foundation
import Observation

/// Every album in the library, in memory: what Plexamp's library categories and several
/// of its home hubs are cut from.
///
/// Navidrome can list albums by name, year, genre and play count, but not by record label,
/// mood or release type, and it cannot say which albums came out on this day. Those need
/// the whole list. A library of a few thousand albums is a few requests of 500 and a
/// couple of megabytes, so it is fetched whole, kept on disk for the next launch and for
/// offline, and refreshed at most every few hours.
@MainActor
@Observable
final class LibraryIndex {
    private(set) var albums: [Album] = []
    private(set) var isLoading = false

    /// Which library `albums` are, and the last one a load finished for, found or not:
    /// observed, so a screen can tell "not loaded yet" from "loaded, and none". Without
    /// them a facet said "No Albums" on its first frame, before its load had begun.
    private(set) var loadedScope: String?
    private(set) var attemptedScope: String?
    @ObservationIgnored private var loadedAt: Date?
    @ObservationIgnored private weak var appState: AppState?
    /// The load under way, and which library's.
    @ObservationIgnored private var loading: (key: String, task: Task<Void, Never>)?

    /// Long enough that browsing never waits, short enough that a new album shows up the
    /// same evening.
    private let freshFor: TimeInterval = 6 * 3_600
    private let pageSize = 500

    func configure(appState: AppState) {
        self.appState = appState
    }

    /// Loads the index for a scope if it is not already fresh. Cheap to call from every
    /// screen that needs it. A caller during a load waits for it, and one for another
    /// library then loads that one: a load under way for the library switched away from
    /// left the new one unloaded, and what follows the switch (`followLibrary`) waiting.
    func ensureLoaded(scope: LibraryScope) async {
        let key = CacheKey.albumList("all", scope.cacheKey)
        while let loading {
            await loading.task.value
            if loading.key == key { return }
        }
        if loadedScope == key, let loadedAt, Date.now.timeIntervalSince(loadedAt) < freshFor { return }

        // Cleared by the load itself, so whoever waited on it finds it gone.
        let task = Task {
            await load(scope: scope, key: key)
            loading = nil
        }
        loading = (key, task)
        await task.value
    }

    private func load(scope: LibraryScope, key: String) async {
        guard let appState else { return }
        isLoading = true
        defer {
            isLoading = false
            attemptedScope = key
        }

        // Last launch's copy first, so the screen is never empty while the fresh one loads.
        // Fetched within `freshFor`, even by an earlier launch, it is the index: every
        // launch fetched the whole library again, and then checked every cover on disk.
        let fetchedKey = "libraryIndex.fetchedAt.\(key)"
        if loadedScope != key, let stored = await appState.cache.load([Album].self, for: key) {
            albums = SearchRanking.oneOfEach(stored)
            loadedScope = key
            appState.libraryIndexed(stored, scope: scope)
            let fetchedAt = Date(timeIntervalSince1970: UserDefaults.standard.double(forKey: fetchedKey))
            if Date.now.timeIntervalSince(fetchedAt) < freshFor {
                loadedAt = fetchedAt
                return
            }
        }

        var fetched: [Album] = []
        var offset = 0
        while true {
            guard let page = try? await appState.client.albums(
                type: .alphabeticalByName, size: pageSize, offset: offset, scope: scope
            ) else {
                // Offline or failing: keep whatever there is, and try again next time.
                return
            }
            fetched += page
            guard page.count == pageSize else { break }
            offset += pageSize
        }

        // One of each for the shelves cut from it, as in every other album list.
        albums = SearchRanking.oneOfEach(fetched)
        loadedScope = key
        loadedAt = .now
        appState.libraryIndexed(fetched, scope: scope)
        await appState.cache.store(fetched, for: key)
        UserDefaults.standard.set(Date.now.timeIntervalSince1970, forKey: fetchedKey)

        // Every album's cover to disk, at the sizes grids and rows draw, so no cover is
        // ever first seen from the network: on cellular as on Wi-Fi, as a couple of hundred
        // megabytes is nothing next to a cover missing offline. Only the missing ones are
        // fetched, so later runs are file checks.
        if appState.reachability.network != .offline {
            appState.artwork.warm(fetched.compactMap(\.coverArt), sizes: [.thumb, .card])
        }
    }

    /// What a screen cut from the index should show for `scope`.
    enum Readiness { case ready, loading, unavailable }

    func readiness(for scope: LibraryScope) -> Readiness {
        let key = CacheKey.albumList("all", scope.cacheKey)
        if loadedScope == key { return .ready }
        return attemptedScope == key && !isLoading ? .unavailable : .loading
    }

    var compilations: [Album] { LibraryFacets.ofKind(.compilation, in: albums) }
    var soundtracks: [Album] { LibraryFacets.ofKind(.soundtrack, in: albums) }
    var live: [Album] { LibraryFacets.ofKind(.live, in: albums) }
    var singles: [Album] { LibraryFacets.ofKind(.singleOrEP, in: albums) }
    var labels: [LibraryFacets.Group] { LibraryFacets.labels(albums) }
    var moods: [LibraryFacets.Group] { LibraryFacets.moods(albums) }
}
