import AppIntents
import CoreSpotlight
import Foundation

/// Siri looks in Spotlight first, without opening the app, and its tools find music nowhere
/// else; that search goes by meaning as well as by name, so "that sad album" can be found.
@MainActor
enum SpotlightLibrary {
    private nonisolated static let indexName = "library"
    private nonisolated static let batch = 500
    private nonisolated static let batchesPerSave = 10
    private nonisolated static let contentsFile = Paths.metadata.appendingPathComponent("spotlight-contents.json")

    private static var running = false
    private static var askedAgain = false

    static func refreshIfChanged() {
        Task { try? await refresh(force: false) }
    }

    static func refresh(force: Bool) async throws {
        guard !running else {
            askedAgain = true
            return
        }
        guard let appState = await MusicIntentBridge.state(), appState.phase == .ready else { return }
        running = true
        defer {
            running = false
            if askedAgain {
                askedAgain = false
                refreshIfChanged()
            }
        }
        guard let whole = await LibraryListingStore.shared.listing() else {
            MusicIntentBridge.log("Spotlight: the library's listing isn't on the phone yet")
            return
        }
        await appState.playlistStore.loadIfNeeded()
        // Until then `shown` is empty, and every playlist was taken out and put back.
        guard appState.playlistStore.isSettled else { return }
        let filter = appState.libraryFilter
        let playlists = appState.playlistStore.shown
        let started = Date.now
        do {
            let changes = try await Task.detached(priority: .utility) {
                try await update(to: whole.kept(by: filter), playlists: playlists, force: force)
            }.value
            guard !changes.isEmpty else { return }
            let took = Diagnostics.duration(Date.now.timeIntervalSince(started))
            MusicIntentBridge.log("Spotlight: \(changes.put.count) put in, \(changes.removed.count) taken out in \(took)")
        } catch {
            MusicIntentBridge.log("Spotlight: the library was not put in: \(error.localizedDescription)")
            throw error
        }
    }

    static func put(_ identifiers: [String]) async throws {
        let index = CSSearchableIndex(name: indexName)
        for some in batches(try await LibraryItemQuery().entities(for: identifiers)) {
            try await index.indexAppEntities(some)
        }
    }

    private nonisolated static func update(
        to listing: LibraryListing, playlists: [Playlist], force: Bool
    ) async throws -> SpotlightContents.Changes {
        let index = CSSearchableIndex(name: indexName)
        let wanted = listing.spotlightItems(playlists: playlists)
        var contents = SpotlightContents()
        if !force, let saved = SpotlightContents.saved(at: contentsFile) {
            contents = saved
        } else {
            try? FileManager.default.removeItem(at: contentsFile)
            try await index.deleteAllSearchableItems()
        }
        let changes = contents.changes(to: wanted)
        guard !changes.isEmpty else { return changes }

        for ids in batches(Array(changes.removed)) {
            try await index.deleteAppEntities(identifiedBy: ids, ofType: LibraryItemEntity.self)
            contents.remove(ids)
        }
        var entities: [LibraryItemEntity] = listing.artists.map { .init(Artist(id: $0.id, name: $0.name)) }
        entities += listing.albums.map { .init($0) }
        entities += playlists.map { .init($0) }
        entities += listing.songs.map { .init($0) }
        // Saved on the way: iOS suspends or ends the app part way through a long update.
        for (number, some) in batches(entities.filter { changes.put.contains($0.id) }).enumerated() {
            try await index.indexAppEntities(some)
            contents.put(some.map(\.id), from: wanted)
            if number % batchesPerSave == batchesPerSave - 1 { try contents.save(to: contentsFile) }
        }
        try contents.save(to: contentsFile)
        return changes
    }

    private nonisolated static func batches<T>(_ items: [T]) -> [[T]] {
        stride(from: 0, to: items.count, by: batch).map { Array(items[$0..<min($0 + batch, items.count)]) }
    }
}
