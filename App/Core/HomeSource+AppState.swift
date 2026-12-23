import Foundation

extension HomeModel {
    func load(appState: AppState, scope: LibraryScope,
              settled: (@MainActor @Sendable () async -> Void)? = nil) async {
        appState.beginLoadPass()
        await load(from: HomeSource(appState: appState, scope: scope), library: scope.cacheKey, settled: settled)
    }

    func loadMonth(appState: AppState) async {
        mostPlayedThisMonth = await HomeSource.month(appState: appState)
    }
}

extension HomeSource {
    init(appState: AppState, scope: LibraryScope) {
        let client = appState.client
        let native = appState.native
        let index = appState.libraryIndex
        let recentKey = CacheKey.shelf("recent", scope.cacheKey)
        let newestKey = CacheKey.shelf("newest", scope.cacheKey)
        let starredKey = CacheKey.starred(scope.cacheKey)
        // Forty, merged down to twelve: an album in both folders has its plays split
        // between two rows, and only both together say where it belongs. Both libraries'
        // with one chosen too, for the plays of its copies, and the most the server gives,
        // since its albums may be few among both libraries' top forty.
        let frequentSize = scope.folderID == nil ? 40 : 500
        let frequentKey = CacheKey.shelf("frequent-\(frequentSize)", LibraryScope.all.cacheKey)

        saved = {
            Saved(
                played: await appState.cache.load([Album].self, for: recentKey),
                added: await appState.cache.load([Album].self, for: newestKey),
                frequent: await appState.cache.load([Album].self, for: frequentKey),
                starred: await appState.cache.load(Starred2.self, for: starredKey)?.songs
            )
        }
        played = {
            await appState.cached(recentKey) { try await client.albums(type: .recent, size: 12, scope: scope) }
        }
        added = {
            await appState.cached(newestKey) { try await client.albums(type: .newest, size: 12, scope: scope) }
        }
        frequent = {
            await appState.cached(frequentKey) { try await client.albums(type: .frequent, size: frequentSize) }
        }
        starred = {
            let answer: Starred2? = await appState.cached(starredKey) { try await client.starred(scope: scope) }
            return answer.map { $0.songs }
        }
        lastPlays = {
            try? await native.forgottenFavourites(limit: 200).map { LastPlay(id: $0.id, at: $0.playDate) }
        }
        month = { await Self.month(appState: appState) }
        genre = { try? await client.albums(type: .random, size: 20, scope: scope, genre: $0) }
        savedLibrary = {
            await index.firstCopy(for: scope)
            return index.readiness(for: scope) == .ready ? index.albums : nil
        }
        library = {
            await index.ensureLoaded(scope: scope)
            return index.readiness(for: scope) == .ready ? index.albums : nil
        }
        filter = { appState.history.filter }
    }

    /// Off the main actor: the whole log, up to 20,000 plays, while Home is first scrolled.
    static func month(appState: AppState) async -> [Album] {
        await appState.history.loaded()
        let history = appState.history.shown
        let month = ChartPeriod.current(.month)
        let rows = await Task.detached(priority: .userInitiated) {
            Charts.topAlbums(history.map { $0.chartPlay }, in: month, limit: 12)
        }.value
        return rows.compactMap { row in
            guard let id = row.albumID else { return nil }
            var album = Album(id: id, name: row.title)
            album.artist = row.subtitle
            album.coverArt = row.coverArt
            return album
        }
    }
}
