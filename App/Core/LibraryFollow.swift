import Foundation

extension AppState {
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

    func libraryIndexed(_ albums: [Album], scope indexed: LibraryScope) {
        guard indexed.folderID != nil else { return }
        let filter = LibraryFilter(albums: albums)
        libraryFilters[indexed.cacheKey] = filter
        if scope.scope.cacheKey == indexed.cacheKey { adopt(filter) }
    }

    private func adopt(_ filter: LibraryFilter?) {
        history.filter = filter
        downloadFolders.cut(to: filter)
        Task { await playlistStore.cut(to: filter, afresh: true) }
    }
}
