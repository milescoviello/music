import Foundation
import Observation

/// Every method returns nil when the service cannot answer, and callers fall back to what the
/// music server offers: nothing in the app depends on the service.
@MainActor
@Observable
final class SonicService {
    private static let configurationKey = "sonic.configuration"

    private(set) var status: SonicClient.Status?
    private(set) var lastError: String?

    private var chosen: SonicClient.Configuration?

    var configuration: SonicClient.Configuration {
        get {
            if let chosen { return chosen }
            return appState?.credentials.flatMap { .beside($0.baseURL) } ?? .unconfigured
        }
        set {
            chosen = newValue
            if let data = try? JSONEncoder().encode(newValue) {
                UserDefaults.standard.set(data, forKey: Self.configurationKey)
            }
            Task { await refreshStatus() }
        }
    }

    var isAvailable: Bool { (status?.analysed ?? 0) > 0 }

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var songs: [String: Song] = [:]
    @ObservationIgnored private var shapes: [String: TrackShape] = [:]
    @ObservationIgnored private var fetchingShapes: Set<String> = []
    @ObservationIgnored private var lastCheck: Date?

    init() {
        if let data = UserDefaults.standard.data(forKey: Self.configurationKey),
           let stored = try? JSONDecoder().decode(SonicClient.Configuration.self, from: data) {
            chosen = stored
        }
        #if targetEnvironment(simulator)
        if let address = ProcessInfo.processInfo.environment["MUSIC_SONIC"], let url = URL(string: address) {
            chosen = SonicClient.Configuration(baseURL: url)
        }
        #endif
    }

    func configure(appState: AppState) {
        self.appState = appState
    }

    private var client: SonicClient { SonicClient(configuration: configuration) }

    func refreshStatus(force: Bool = false) async {
        if !force, let lastCheck, Date.now.timeIntervalSince(lastCheck) < 60 { return }
        lastCheck = .now
        do {
            status = try await client.status()
            lastError = nil
            // The machine's other addresses, for when the one set up answers nothing: only for a
            // music server on the same machine as this service.
            if let host = configuration.baseURL.host, let others = status?.alsoAt, !others.isEmpty,
               appState?.credentials?.baseURL.host == host {
                ServerRoute.shared.learn(home: host, others: others)
            }
        } catch {
            status = nil
            lastError = error.localizedDescription
        }
    }

    enum AboutAnswer: Equatable, Sendable {
        case about(SongAbout)
        case unknown
        case unreachable
    }

    func about(_ song: Song, refresh: Bool = false) async -> AboutAnswer {
        await answer(keptAs: CacheKey.about(.song, song.id)) { try await client.about(songID: song.id, refresh: refresh) }
    }

    func about(album id: String, name: String, artist: String?) async -> AboutAnswer {
        await answer(keptAs: CacheKey.about(.album, id)) { try await client.about(albumID: id, name: name, artist: artist) }
    }

    func about(artist id: String, name: String) async -> AboutAnswer {
        await answer { try await client.about(artistID: id, name: name) }
    }

    private func answer(keptAs key: String? = nil, _ ask: () async throws -> SongAbout?) async -> AboutAnswer {
        let cache = appState?.cache
        do {
            guard let about = try await ask() else { return .unknown }
            if let key, let cache { await cache.store(about, for: key) }
            return .about(about)
        } catch {
            if let key, let kept = await cache?.load(SongAbout.self, for: key) { return .about(kept) }
            return .unreachable
        }
    }

    /// Flags sent or taken back here since the answers were fetched, by "kind/id": `.some(nil)` is taken back. So
    /// a page and its Sources sheet agree before either asks again.
    private(set) var sentFlags: [String: SongAbout.Flag?] = [:]

    func flag(on about: SongAbout, kind: AboutKind) -> SongAbout.Flag? {
        if let sent = sentFlags["\(kind.rawValue)/\(about.id)"] { return sent }
        return about.flagged
    }

    func flagAbout(_ about: SongAbout, kind: AboutKind, title: String, artist: String?, note: String = "",
                   clear: Bool = false) async -> Bool {
        let note = note.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            try await client.flagAbout(kind: kind, id: about.id, note: note.isEmpty ? nil : note, title: title,
                                       artist: artist, clear: clear)
        } catch {
            return false
        }
        sentFlags["\(kind.rawValue)/\(about.id)"] = .some(clear ? nil : SongAbout.Flag(at: Date.now.timeIntervalSince1970,
                                                                                         note: note))
        return true
    }

    func similarSongs(to song: Song, limit: Int = 50, excludingArtist: Bool = false, maxDistance: Double? = nil) async -> [Song]? {
        guard isAvailable else { return nil }
        guard var hits = try? await client.similarTracks(to: song.id, limit: limit, excludingArtist: excludingArtist),
              !hits.isEmpty
        else { return nil }
        if let maxDistance { hits = hits.filter { $0.distance <= maxDistance } }
        return await hydrate(hits.map(\.id))
    }

    func similarInTurn(to songIDs: [String], ofEach limit: Int) async -> [Song]? {
        guard isAvailable else { return nil }
        let client = client
        let lists = await ordered(songIDs) { id in
            (try? await client.similarTracks(to: id, limit: limit))?.map(\.id)
        }
        let ids = PlaylistSuggestions.takingTurns(lists)
        return ids.isEmpty ? nil : await hydrate(ids)
    }

    func distantSongs(from song: Song, limit: Int = 50) async -> [Song]? {
        guard isAvailable, let hits = try? await client.distantTracks(from: song.id, limit: limit), !hits.isEmpty
        else { return nil }
        return await hydrate(hits.map(\.id))
    }

    /// Ids are 22 characters and a separator: this many is under 40 KiB of address.
    static let maximumExcluded = 1500

    /// Only the last `maximumExcluded` of `excluding` go to the service: they go in the
    /// address, and a queue of the whole library would make one longer than the service
    /// reads (64 KiB). The rest are left to the caller, which drops what is queued anyway.
    func radio(
        seeds: [String], excluding: [String] = [], limit: Int = 25, varied: Bool = false, inBackground: Bool = false
    ) async -> [Song]? {
        let asked = varied ? RadioVariety.poolSize(for: limit) : limit
        guard isAvailable, !seeds.isEmpty,
              let hits = try? await client.radio(seeds: seeds, excluding: Array(excluding.suffix(Self.maximumExcluded)), limit: asked),
              !hits.isEmpty
        else { return nil }
        var ids = hits.map(\.id)
        if varied {
            var generator = SystemRandomNumberGenerator()
            ids = RadioVariety.draw(ids, count: limit, using: &generator)
        }
        return await hydrate(ids, inBackground: inBackground)
    }

    func path(from start: Song, to end: Song, steps: Int = 10) async -> [Song]? {
        guard isAvailable, let hits = try? await client.path(from: start.id, to: end.id, steps: steps), !hits.isEmpty
        else { return nil }
        return await hydrate(hits.map(\.id))
    }

    func tagged(_ tag: String, limit: Int = 100) async -> [Song]? {
        guard isAvailable, let hits = try? await client.tagged(tag, limit: limit), !hits.isEmpty else { return nil }
        return await hydrate(hits.map(\.id))
    }

    struct LyricMatch: Sendable, Identifiable {
        let song: Song
        let line: String
        var id: String { song.id }
    }

    func lyricMatches(for query: String, limit: Int = 5) async -> [LyricMatch]? {
        guard let hits = await lyricHits(for: query, limit: limit) else { return nil }
        guard !hits.isEmpty else { return [] }
        let songs = await hydrate(hits.map(\.id)) ?? []
        let byID = Dictionary(songs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return hits.compactMap { hit in byID[hit.id].map { LyricMatch(song: $0, line: hit.line) } }
    }

    func lyricHits(for query: String, limit: Int = 25) async -> [SonicClient.LyricHit]? {
        guard isAvailable else { return nil }
        return try? await client.lyricSearch(query, limit: limit)
    }

    func similarAlbums(to albumID: String, limit: Int = 12) async -> [Album]? {
        await similarAlbumsWithSingles(to: albumID, limit: limit)?.map(\.album)
    }

    /// A single's card plays its song rather than opening an album page with one track on it; the
    /// details are fetched for the cards anyway.
    func similarAlbumsWithSingles(to albumID: String, limit: Int = 12) async -> [(album: Album, single: Song?)]? {
        guard isAvailable, let appState,
              let hits = try? await client.similarAlbums(to: albumID, limit: limit), !hits.isEmpty
        else { return nil }
        let api = appState.client
        let found = await ordered(hits.map(\.id)) { id -> SimilarAlbum? in
            guard let detail = try? await api.albumDetail(id: id) else { return nil }
            let songs = detail.song ?? []
            return SimilarAlbum(album: detail.summary, single: songs.count == 1 ? songs.first : nil)
        }
        return found.isEmpty ? nil : found.map { ($0.album, $0.single) }
    }

    private struct SimilarAlbum: Sendable {
        let album: Album
        let single: Song?
    }

    func similarArtists(to artistID: String, limit: Int = 15) async -> [Artist]? {
        guard isAvailable, let appState,
              let hits = try? await client.similarArtists(to: artistID, limit: limit), !hits.isEmpty
        else { return nil }
        let api = appState.client
        let found = await ordered(hits.map(\.id)) { id -> Artist? in
            guard let detail = try? await api.artistDetail(id: id) else { return nil }
            var artist = Artist(id: detail.id, name: detail.name)
            artist.coverArt = detail.coverArt
            artist.albumCount = detail.albumCount
            return artist
        }
        return found.isEmpty ? nil : found
    }

    func shape(for songID: String) -> TrackShape? {
        shapes[songID]
    }

    func prefetchShapes(
        for songs: [Song],
        onShape: @escaping @MainActor (String) -> Void,
        onMissing: @escaping @MainActor (String) -> Void = { _ in }
    ) {
        guard isAvailable else {
            for song in songs where shapes[song.id] == nil { onMissing(song.id) }
            return
        }
        let client = client
        for song in songs where shapes[song.id] == nil && !fetchingShapes.contains(song.id) {
            fetchingShapes.insert(song.id)
            let id = song.id
            Task {
                defer { fetchingShapes.remove(id) }
                guard let levels = try? await client.allLevels(songID: id),
                      let shape = TrackShape.fromLevels(levels.levels, hop: levels.hop)
                else {
                    onMissing(id)
                    return
                }
                shapes[id] = shape
                onShape(id)
            }
        }
    }

    private func hydrate(_ ids: [String], inBackground: Bool = false) async -> [Song]? {
        guard let appState else { return nil }
        let api = appState.client
        let missing = ids.filter { songs[$0] == nil }
        let fetched: [Song]?
        if inBackground {
            fetched = await RequestLane.background.run { try? await api.songs(ids: missing) }
        } else {
            fetched = try? await api.songs(ids: missing)
        }
        for song in fetched ?? [] { songs[song.id] = song }
        let result = ids.compactMap { songs[$0] }
        return result.isEmpty ? nil : result
    }

    private func ordered<T: Sendable>(_ ids: [String], _ fetch: @escaping @Sendable (String) async -> T?) async -> [T] {
        var found: [Int: T] = [:]
        await withTaskGroup(of: (Int, T?).self) { group in
            for (offset, id) in ids.enumerated() {
                group.addTask { (offset, await fetch(id)) }
            }
            for await (offset, value) in group {
                if let value { found[offset] = value }
            }
        }
        return ids.indices.compactMap { found[$0] }
    }
}
