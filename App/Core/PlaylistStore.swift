import Foundation
import Observation

/// Playlists, held once for the whole app.
///
/// Not per-view state, for a specific reason: "Add to Playlist" is offered from song
/// rows on six different screens, and each of those would otherwise fetch the playlist
/// list on appear just to populate a menu. One store means the menu is instant, and a
/// playlist created on one screen shows up in the menu on the next.
///
/// Writes go to the server first and the local copy is refreshed from the response.
/// No optimistic editing here, unlike stars: a star is one boolean that is cheap to
/// revert, whereas guessing at playlist contents risks showing a track as added when
/// it was not.
@MainActor
@Observable
final class PlaylistStore {
    private(set) var playlists: [Playlist] = []
    private(set) var isLoading = false
    /// Set after a write so the UI can confirm something happened. Cleared by whoever
    /// shows it.
    var lastMessage: String?

    /// A request to show Add to Playlist. A menu cannot present a sheet of its own, so its
    /// button sets this and the screen on top shows it — the phone only; the desktop's
    /// menu item opens its dialog directly.
    struct Pick: Identifiable, Sendable {
        let id = UUID()
        let songs: [Song]
        let suggestedName: String
        /// Which screen shows it: the tab view, or a sheet with song menus of its own.
        let host: String
    }

    var picking: Pick?

    /// The playlists songs can be added to: not the smart ones, nor anyone else's. Every
    /// library's: adding to one is asked for by name.
    var writable: [Playlist] { playlists.filter { $0.readonly != true } }

    /// The chosen library's playlists: the ones holding one of its songs, and empty ones
    /// (`LibraryFilter.holdsPlaylist`). Every one while every library is chosen.
    var shown: [Playlist] {
        guard let held else { return playlists }
        return playlists.filter { held.contains($0.id) }
    }
    /// Ids of the playlists `shown` keeps, worked out from their songs (`cut`); nil for every
    /// library.
    private(set) var held: Set<String>?
    /// The chosen library's playlists are being worked out.
    private(set) var isCutting = false
    @ObservationIgnored private var cutGeneration = 0
    @ObservationIgnored private var isAwaitingLibrary = false
    /// Each playlist's answer for the chosen library, as of its change stamp and length: a
    /// list loaded again (every minute on the Playlists screens) reads only what changed.
    @ObservationIgnored private var heldAsOf: [String: (changed: String?, songs: Int?, holds: Bool)] = [:]

    private weak var client: SubsonicClient?
    private weak var appState: AppState?

    func configure(client: SubsonicClient, appState: AppState) {
        self.client = client
        self.appState = appState
    }

    func reset() {
        playlists = []
        lastMessage = nil
    }

    func load() async {
        guard let client, let appState else { return }
        isLoading = true
        loadedAt = .now
        // The list as last seen, at once: waiting for the server first meant a blank list
        // for the whole request timeout away from home, where the server never answers.
        if playlists.isEmpty, let saved = await appState.cache.load([Playlist].self, for: CacheKey.playlists) {
            playlists = Self.sorted(saved)
        }
        // Then the server's, saved for next time. The tracks are on the phone too, because
        // playlists are kept downloaded by default.
        if let fetched: [Playlist] = await appState.cached(CacheKey.playlists, {
            try await client.playlists()
        }) {
            playlists = Self.sorted(fetched)
        }
        isLoading = false
        if !isAwaitingLibrary { await cut(to: appState.libraryFilter, afresh: false) }
    }

    /// Another library chosen, its albums not in yet: none of the playlists until `cut`.
    func awaitLibrary() {
        cutGeneration += 1
        held = []
        heldAsOf = [:]
        isCutting = true
        isAwaitingLibrary = true
    }

    /// Works out the chosen library's playlists from each playlist's songs, read through
    /// the cache as a playlist page reads them. `afresh` for another library: nothing of the
    /// last one's shows meanwhile. A later call wins over one still under way; false when
    /// one did.
    @discardableResult
    func cut(to filter: LibraryFilter?, afresh: Bool) async -> Bool {
        cutGeneration += 1
        let generation = cutGeneration
        isAwaitingLibrary = false
        guard let filter, let appState else {
            held = nil
            isCutting = false
            return true
        }
        if afresh {
            held = []
            heldAsOf = [:]
        }
        isCutting = true
        var kept = Set<String>()
        for playlist in playlists {
            if let known = heldAsOf[playlist.id], known.changed == playlist.changed, known.songs == playlist.songCount {
                if known.holds { kept.insert(playlist.id) }
                continue
            }
            let songs = await appState.playlist(playlist.id).detail?.songs
            guard generation == cutGeneration else { return false }
            guard let songs else { continue }
            let holds = filter.holdsPlaylist(of: songs)
            heldAsOf[playlist.id] = (playlist.changed, playlist.songCount, holds)
            if holds { kept.insert(playlist.id) }
        }
        held = kept
        isCutting = false
        return true
    }

    private static func sorted(_ playlists: [Playlist]) -> [Playlist] {
        playlists.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    @ObservationIgnored private var loadedAt: Date?

    /// A download folder's picture: for a playlist, the playlist's own, as the library
    /// shows it, not its first song's cover, which is what Downloads showed instead.
    func cover(for folder: DownloadFolders.Folder) -> String? {
        guard folder.kind == .playlist,
              let playlist = playlists.first(where: { $0.id == folder.key }), let cover = playlist.coverArt
        else { return folder.coverArt }
        return cover
    }

    /// Loads again when the list is more than a minute old: for the Playlists screens and
    /// Add to Playlist. Loaded once only, a playlist made on the other device, or a count
    /// changed there, stayed missing until a pull to refresh or a relaunch.
    func refreshIfStale(after seconds: TimeInterval = 60) async {
        guard !isLoading else { return }
        if let loadedAt, Date.now.timeIntervalSince(loadedAt) < seconds { return }
        await load()
    }

    /// Loads once. Used by menus, which must not re-fetch every time they open.
    func loadIfNeeded() async {
        guard playlists.isEmpty, !isLoading else { return }
        await load()
    }

    @discardableResult
    func create(name: String, songs: [Song] = []) async -> Playlist? {
        await create(name: name, songIDs: songs.map(\.id))
    }

    /// The same, from the songs' ids alone: what Siri hands over.
    @discardableResult
    func create(name: String, songIDs: [String]) async -> Playlist? {
        guard let client, !name.trimmingCharacters(in: .whitespaces).isEmpty else { return nil }

        let created = try? await client.createPlaylist(
            name: name.trimmingCharacters(in: .whitespaces),
            songIDs: songIDs
        )
        await load()

        if created != nil {
            lastMessage = songIDs.isEmpty
                ? "Created “\(name)”"
                : "Created “\(name)” with \(songIDs.count) \(songIDs.count == 1 ? "song" : "songs")"
        } else {
            lastMessage = "Could not create the playlist"
        }
        return created
    }

    /// A playlist's songs, for saying what it already has: the server's, or the copy last
    /// saved when the server does not answer. Nil when there is neither.
    func entries(of playlist: Playlist) async -> [Song]? {
        await appState?.playlist(playlist.id).detail?.songs
    }

    /// Songs already on the playlist are left out, and the message says so. Adding a
    /// song from a long-press menu twice -- or an album that shares a track with it --
    /// used to put a second copy in, found only when it played twice. "Already on it"
    /// includes the other library's copy of the same recording; see `PlaylistMembership`.
    /// If the playlist cannot be read first, everything is added, as before.
    func add(_ songs: [Song], to playlist: Playlist) async {
        guard !songs.isEmpty else { return }
        let outcome = await insert(songs, into: playlist)
        switch outcome {
        case .alreadyThere:
            lastMessage = songs.count == 1
                ? "Already in “\(playlist.name)”"
                : "All \(songs.count) songs are already in “\(playlist.name)”"
        case let .added(count, skipped):
            let added = count == 1
                ? "Added to “\(playlist.name)”"
                : "Added \(count) songs to “\(playlist.name)”"
            lastMessage = skipped == 0 ? added : "\(added) · \(skipped) already there"
        case .failed:
            lastMessage = "Could not add to “\(playlist.name)”"
        case .queued:
            lastMessage = "Adding to “\(playlist.name)” once the server answers"
        }
        if case .added = outcome { await didAdd() }
    }

    /// The same songs into several playlists, each given only what it lacks, with one
    /// message for the lot.
    func add(_ songs: [Song], to chosen: [Playlist]) async {
        guard !songs.isEmpty, !chosen.isEmpty else { return }
        if chosen.count == 1 { return await add(songs, to: chosen[0]) }

        var added: [String] = []
        var failed: [String] = []
        var queued: [String] = []
        for playlist in chosen {
            switch await insert(songs, into: playlist) {
            case .added: added.append(playlist.name)
            case .alreadyThere: break
            case .failed: failed.append(playlist.name)
            case .queued: queued.append(playlist.name)
            }
        }

        var parts: [String] = []
        if !added.isEmpty { parts.append("Added to \(Self.naming(added))") }
        if !queued.isEmpty { parts.append("Adding to \(Self.naming(queued)) once the server answers") }
        if !failed.isEmpty { parts.append("Could not add to \(Self.naming(failed))") }
        lastMessage = parts.isEmpty ? "Already in all of them" : parts.joined(separator: " · ")
        if !added.isEmpty { await didAdd() }
    }

    private enum Outcome {
        case added(Int, skipped: Int)
        case alreadyThere
        case failed
        /// No server to tell: waiting in the outbox, and on the saved copy already.
        case queued
    }

    private func insert(_ songs: [Song], into playlist: Playlist) async -> Outcome {
        guard let client else { return .failed }
        if appState?.isServerUnreachable == true { return await queueAdding(songs, to: playlist) }
        let present: [Song]
        do {
            present = try await client.playlistDetail(id: playlist.id).songs
        } catch let error as SubsonicClient.ClientError where error.isTransport {
            return await queueAdding(songs, to: playlist)
        } catch {
            present = []
        }
        let adding = PlaylistMembership.missing(songs, from: present)
        guard !adding.isEmpty else { return .alreadyThere }
        do {
            try await client.addToPlaylist(id: playlist.id, songIDs: adding.map(\.id))
            return .added(adding.count, skipped: songs.count - adding.count)
        } catch let error as SubsonicClient.ClientError where error.isTransport {
            return await queueAdding(adding, to: playlist)
        } catch {
            return .failed
        }
    }

    /// Songs for a playlist with no server to tell: they wait in the outbox, which adds what
    /// the playlist doesn't have by then once the server answers, and the saved copy -- what
    /// its page shows meanwhile -- has them now.
    private func queueAdding(_ songs: [Song], to playlist: Playlist) async -> Outcome {
        guard let appState else { return .failed }
        let saved = await appState.savedPlaylist(playlist.id)
        let adding = PlaylistMembership.missing(songs, from: saved?.songs ?? [])
        guard !adding.isEmpty else { return .alreadyThere }
        await appState.outbox.enqueuePlaylist(adding: adding.map(\.id), to: playlist.id)
        if var saved {
            saved.entry = saved.songs + adding
            saved.songCount = saved.entry?.count
            await appState.cache.store(saved, for: CacheKey.playlist(playlist.id))
        }
        return .queued
    }

    /// As `queueAdding`, for a song taken off: the saved copy loses the copy nearest where it
    /// was shown, and the outbox takes it off the server's once it answers.
    private func queueRemoving(_ song: Song, shownAt index: Int, from playlistID: String) async -> Bool {
        guard let appState else { return false }
        await appState.outbox.enqueuePlaylist(removing: song.id, shownAt: index, from: playlistID)
        if var saved = await appState.savedPlaylist(playlistID),
           let position = saved.songs.indices.filter({ saved.songs[$0].id == song.id })
               .min(by: { abs($0 - index) < abs($1 - index) }) {
            saved.entry?.remove(at: position)
            saved.songCount = saved.entry?.count
            await appState.cache.store(saved, for: CacheKey.playlist(playlistID))
        }
        lastMessage = "Taking it off once the server answers"
        return true
    }

    private func didAdd() async {
        // A downloaded playlist's download follows: the new songs come down too.
        appState?.playlistSync.syncSoon()
        await load()
    }

    /// “A”, “A” and “B”, or “3 playlists”.
    private static func naming(_ names: [String]) -> String {
        switch names.count {
        case 1: return "“\(names[0])”"
        case 2: return "“\(names[0])” and “\(names[1])”"
        default: return "\(names.count) playlists"
        }
    }

    /// Removals and moves one after another, each waiting for the one before.
    @ObservationIgnored private var editing: Task<Bool, Never>?

    /// Takes `song`, shown at `index`, out of the playlist. Returns true so the detail view
    /// knows to reload.
    ///
    /// The server removes by position, and the position is looked up in the playlist as
    /// the server has it now, one removal at a time. The row's own index went stale as
    /// soon as one removal landed: the list is only reloaded afterwards, so a second song
    /// removed before that, or two removals sent together, took out the song below the one
    /// chosen.
    func remove(_ song: Song, shownAt index: Int, from playlistID: String) async -> Bool {
        let previous = editing
        let task = Task { [weak self] () -> Bool in
            _ = await previous?.value
            guard let self else { return false }
            return await self.removeNow(song, shownAt: index, from: playlistID)
        }
        editing = task
        return await task.value
    }

    /// Moves `song`, shown at `index`, in front of `anchor`, shown at `anchorIndex` -- or to
    /// the end when `anchor` is nil.
    ///
    /// Navidrome moves by position too, so this is done the way removal is: in turn, with
    /// both songs looked up in the playlist as the server has it then. Sent as the rows'
    /// indices, two moves made quickly could reach the server in either order, and the
    /// list re-read after the first could hand the next one stale positions: the wrong
    /// song moved, or the right one to the wrong place.
    func move(
        _ song: Song, shownAt index: Int, before anchor: Song?, shownAt anchorIndex: Int, in playlistID: String
    ) async {
        let previous = editing
        let task = Task { [weak self] () -> Bool in
            _ = await previous?.value
            guard let self else { return false }
            await self.moveNow(song, shownAt: index, before: anchor, shownAt: anchorIndex, in: playlistID)
            return true
        }
        editing = task
        _ = await task.value
    }

    private func moveNow(
        _ song: Song, shownAt index: Int, before anchor: Song?, shownAt anchorIndex: Int, in playlistID: String
    ) async {
        guard let client, let native = appState?.native else { return }
        do {
            let ids = try await client.playlistDetail(id: playlistID).songs.map(\.id)
            guard let position = Self.nearest(song.id, to: index, in: ids) else { return }
            let target: Int
            if let anchor {
                guard let found = Self.nearest(anchor.id, to: anchorIndex, in: ids) else { return }
                target = found
            } else {
                target = ids.count
            }
            // In front of itself or of the song after it: already there.
            guard target != position, target != position + 1 else { return }
            // Both 1-based on the server.
            try await native.movePlaylistTrack(playlistID: playlistID, from: position + 1, insertBefore: target + 1)
            // The downloaded copy's order follows.
            appState?.playlistSync.syncSoon()
        } catch {
            await Diagnostics.shared.record("playlist", "reorder failed: \(error)")
        }
    }

    /// The same song can be on a playlist twice: the copy nearest where it was shown.
    private static func nearest(_ id: String, to index: Int, in ids: [String]) -> Int? {
        ids.indices.filter { ids[$0] == id }.min { abs($0 - index) < abs($1 - index) }
    }

    private func removeNow(_ song: Song, shownAt index: Int, from playlistID: String) async -> Bool {
        guard let client else { return false }
        if appState?.isServerUnreachable == true { return await queueRemoving(song, shownAt: index, from: playlistID) }
        do {
            let ids = try await client.playlistDetail(id: playlistID).songs.map(\.id)
            // The same song can be on a playlist twice: the copy nearest where it was shown.
            guard let position = ids.indices
                .filter({ ids[$0] == song.id })
                .min(by: { abs($0 - index) < abs($1 - index) })
            else { return true }
            try await client.removeFromPlaylist(id: playlistID, indices: [position])
            // And its download: the song leaves it, deleted unless something else has it.
            appState?.playlistSync.syncSoon()
            return true
        } catch let error as SubsonicClient.ClientError where error.isTransport {
            return await queueRemoving(song, shownAt: index, from: playlistID)
        } catch {
            lastMessage = "Could not remove that track"
            return false
        }
    }

    func rename(_ playlist: Playlist, to name: String, comment: String?) async {
        guard let client, !name.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        do {
            try await client.renamePlaylist(
                id: playlist.id,
                name: name.trimmingCharacters(in: .whitespaces),
                comment: comment
            )
            await load()
        } catch {
            lastMessage = "Could not rename “\(playlist.name)”"
        }
    }

    func delete(_ playlist: Playlist) async {
        guard let client else { return }
        do {
            try await client.deletePlaylist(id: playlist.id)
            lastMessage = "Deleted “\(playlist.name)”"
            await load()
        } catch {
            lastMessage = "Could not delete “\(playlist.name)”"
        }
    }
}
