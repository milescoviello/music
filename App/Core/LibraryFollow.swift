import Foundation

/// The chosen library, followed by what spans both: the play log's screens and answers
/// (`ListeningHistory.shown`), recent plays and the most played lists. Cut by what the
/// library holds (`LibraryFilter`), from its album index (`LibraryIndex`).
extension AppState {
    /// What the chosen library holds; nil while every library is chosen.
    var libraryFilter: LibraryFilter? { history.filter }

    /// At launch and on every switch. Until the chosen library's albums are in, none of its
    /// plays or playlists show rather than both libraries'.
    func followLibrary() async {
        let chosen = scope.scope
        guard chosen.folderID != nil else {
            adopt(nil)
            return
        }
        if let known = libraryFilters[chosen.cacheKey] {
            adopt(known)
        } else {
            history.filter = LibraryFilter(albums: [])
            downloadFolders.cut(to: history.filter)
            playlistStore.awaitLibrary()
        }
        await libraryIndex.ensureLoaded(scope: chosen)
    }

    /// A library's albums, read or fetched by `LibraryIndex`: every one, copies included.
    func libraryIndexed(_ albums: [Album], scope indexed: LibraryScope) {
        guard indexed.folderID != nil else { return }
        let filter = LibraryFilter(albums: albums)
        libraryFilters[indexed.cacheKey] = filter
        if scope.scope.cacheKey == indexed.cacheKey { adopt(filter) }
    }

    /// The play log, the playlists, then Spotlight, which holds both, cut to `filter`.
    private func adopt(_ filter: LibraryFilter?) {
        history.filter = filter
        downloadFolders.cut(to: filter)
        Task {
            if await playlistStore.cut(to: filter, afresh: true) { SpotlightLibrary.refreshIfChanged() }
        }
    }
}
