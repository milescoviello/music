import AppIntents
import CoreSpotlight
import Foundation

/// The whole library in Spotlight, as `LibraryItemEntity`: Siri looks there first, without
/// opening the app, and its tools find music nowhere else; its search goes by meaning as well
/// as by name, so "that sad album" can be found. Put there again only when a name in the
/// library changed (`LibraryListing.digest`), as the app comes forward.
@MainActor
enum SpotlightLibrary {
    private nonisolated static let indexName = "library"

    private static let digestKey = "siri.libraryIndexDigest"
    /// Spotlight takes the entities a few hundred at a time.
    private nonisolated static let batch = 500
    private static var running = false

    static func refreshIfChanged() {
        Task { try? await refresh(force: false) }
    }

    static func refresh(force: Bool) async throws {
        guard !running, let appState = await MusicIntentBridge.state(), appState.phase == .ready else { return }
        running = true
        defer { running = false }
        guard let listing = await LibraryListingStore.shared.listing() else {
            MusicIntentBridge.log("Spotlight: the library's listing isn't on the phone yet")
            return
        }
        await appState.playlistStore.loadIfNeeded()
        let playlists = appState.playlistStore.playlists
        let digest = await Task.detached(priority: .utility) { listing.digest(playlists: playlists) }.value
        guard force || UserDefaults.standard.string(forKey: digestKey) != digest else { return }

        let started = Date.now
        do {
            try await replace(with: [
                listing.artists.map { LibraryItemEntity(Artist(id: $0.id, name: $0.name)) },
                listing.albums.map(LibraryItemEntity.init),
                playlists.map(LibraryItemEntity.init),
                listing.songs.map(LibraryItemEntity.init),
            ])
        } catch {
            MusicIntentBridge.log("Spotlight: the library was not put in: \(error.localizedDescription)")
            throw error
        }
        UserDefaults.standard.set(digest, forKey: digestKey)
        let took = Diagnostics.duration(Date.now.timeIntervalSince(started))
        MusicIntentBridge.log(
            "Spotlight: \(listing.songs.count) songs, \(listing.albums.count) albums, \(listing.artists.count) artists, \(playlists.count) playlists in \(took)"
        )
    }

    /// The ones Spotlight asked for again.
    static func put(_ identifiers: [String]) async throws {
        try await put(LibraryItemQuery().entities(for: identifiers), in: CSSearchableIndex(name: indexName))
    }

    private nonisolated static func replace(with groups: [[LibraryItemEntity]]) async throws {
        let index = CSSearchableIndex(name: indexName)
        try await index.deleteAllSearchableItems()
        for entities in groups {
            try await put(entities, in: index)
        }
    }

    private nonisolated static func put(_ entities: [LibraryItemEntity], in index: CSSearchableIndex) async throws {
        var start = 0
        while start < entities.count {
            let end = min(start + batch, entities.count)
            try await index.indexAppEntities(Array(entities[start..<end]))
            start = end
        }
    }
}
