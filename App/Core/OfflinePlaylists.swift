import Foundation

extension AppState {
    func savedPlaylist(_ id: String) async -> PlaylistDetail? {
        await cache.load(PlaylistDetail.self, for: CacheKey.playlist(id))
    }

    func playlist(_ id: String) async -> (detail: PlaylistDetail?, isSaved: Bool) {
        if reachability.network == .offline {
            return (await savedPlaylist(id), true)
        }
        let client = client
        let result = await latest(CacheKey.playlist(id)) { try await client.playlistDetail(id: id) }
        return (result.value, result.isStale)
    }

    func playlistSongsToPlay(_ id: String) async -> [Song] {
        let (detail, isSaved) = await playlist(id)
        guard let detail else { return [] }
        let songs = playlistArrangement.songOrder(of: id).songs(of: detail)
        return isSaved ? playableHere(songs) : songs
    }

    /// A queue of songs the server would have to send stops at the first one when there is no server: the
    /// player holds a track it can't reach. All of them when none is here, so a tap still says why it can't play.
    func playableHere(_ songs: [Song]) -> [Song] {
        let here = songs.filter { downloads.localURL(for: $0) != nil || streamCache.anyFile(for: $0.id) != nil }
        return here.isEmpty ? songs : here
    }
}
