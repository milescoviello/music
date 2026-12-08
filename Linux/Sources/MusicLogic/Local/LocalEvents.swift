import Foundation
import Observation

/// Tells the local clients when what a page shows has changed, as a `changed` event naming
/// what: the terminal then asks again for the page on screen. Watched with the stores' own
/// observation and sent a fifth of a second apart at most, so nothing is polled.
@MainActor
enum LocalEvents {
    private static var pending: Set<String> = []
    private static var flush: Task<Void, Never>?

    static func start(_ app: AppState) {
        watch("library") {
            _ = app.userState.starsDelivered
            _ = app.scope.generation
            _ = app.playlistStore.playlists.count
            _ = app.playlistArrangement.pinned
            _ = app.playlistArtwork.generation
        }
        watch("opinions") { _ = app.opinions.generation }
        watch("downloads") {
            _ = app.downloadFolders.folders.songs.count
            _ = app.downloadFolders.folders.albums.count
            _ = app.downloadFolders.folders.playlists.count
        }
        watch("home") {
            _ = app.mixes.mixes.count
            _ = app.mixes.isBuilding
            _ = app.recentPlays.recent.origins.count
            _ = app.radar.items.count
            _ = app.radar.requested.count
            _ = app.shows.items.count
        }
        watch("server") {
            _ = app.isServerUnreachable
            _ = app.serverReturns
            _ = app.phase
        }
        watch("lyrics") { _ = LocalLyrics.generation }
    }

    /// Runs `read` under observation, and again after each change it saw.
    private static func watch(_ topic: String, _ read: @escaping @MainActor () -> Void) {
        withObservationTracking(read) {
            Task { @MainActor in
                changed(topic)
                watch(topic, read)
            }
        }
    }

    static func changed(_ topic: String) {
        pending.insert(topic)
        guard flush == nil else { return }
        flush = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 200_000_000)
            let topics = pending.sorted()
            pending = []
            flush = nil
            let data = String(data: LocalAPI.encode(["topics": topics]), encoding: .utf8) ?? "{}"
            RemoteControlServer.shared.sendLocal("changed", data)
        }
    }
}
