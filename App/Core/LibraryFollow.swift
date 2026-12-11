import Foundation

/// The chosen library, followed by what spans both: the play log's screens and answers
/// (`ListeningHistory.shown`), recent plays and the most played lists. Cut by what the
/// library holds (`LibraryFilter`), from its album index (`LibraryIndex`).
extension AppState {
    /// At launch and on every switch. Until the chosen library's albums are in, the log
    /// shows none of its plays rather than both libraries'.
    func followLibrary() async {
        let chosen = scope.scope
        guard chosen.folderID != nil else {
            history.filter = nil
            return
        }
        history.filter = libraryFilters[chosen.cacheKey] ?? LibraryFilter(albums: [])
        await libraryIndex.ensureLoaded(scope: chosen)
    }

    /// A library's albums, read or fetched by `LibraryIndex`: every one, copies included.
    func libraryIndexed(_ albums: [Album], scope indexed: LibraryScope) {
        guard indexed.folderID != nil else { return }
        let filter = LibraryFilter(albums: albums)
        libraryFilters[indexed.cacheKey] = filter
        if scope.scope.cacheKey == indexed.cacheKey { history.filter = filter }
    }
}
