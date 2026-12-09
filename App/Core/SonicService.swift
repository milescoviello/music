import Foundation
import Observation

/// The app's view of our sonic analysis service: whether it is there, and its answers as
/// songs, albums and artists rather than ids.
///
/// Every method returns nil when the service cannot answer — not set up, unreachable, or
/// the track not analysed yet — and callers fall back to what Navidrome offers
/// (`getSimilarSongs2`, artist similarity through its agents). So nothing in the app
/// depends on the service; it only gets better when it is there.
@MainActor
@Observable
final class SonicService {
    private static let configurationKey = "sonic.configuration"

    private(set) var status: SonicClient.Status?
    /// Set when the last status check failed, for the settings screen.
    private(set) var lastError: String?

    /// The address Settings names, if any; without one, the service beside the server signed in
    /// to (`Configuration.beside`).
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

    /// Whether the sonic features should ask the service at all. True once a status check
    /// has succeeded and something has been analysed.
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
        // The Duo look check on GitHub: SIMCTL_CHILD_MUSIC_SONIC names its stand-in for the service.
        if let address = ProcessInfo.processInfo.environment["MUSIC_SONIC"], let url = URL(string: address) {
            chosen = SonicClient.Configuration(baseURL: url)
        }
        #endif
    }

    func configure(appState: AppState) {
        self.appState = appState
    }

    private var client: SonicClient { SonicClient(configuration: configuration) }

    // MARK: - Status

    /// Cheap enough to call on launch and on every foreground; it checks at most once a
    /// minute unless forced.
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

    // MARK: - What a song is about

    enum AboutAnswer: Equatable, Sendable {
        case about(SongAbout)
        /// The service doesn't know the song.
        case unknown
        /// The service isn't reachable.
        case unreachable
    }

    /// The About sheet's content. Asks even before the analysis has started: it needs the service, not its index.
    /// Each answer is kept (`LibraryCache`), and shown when the service can't be reached: offline, a song's About is
    /// what it was last time, or what was kept with its download (`DownloadExtras`).
    func about(_ song: Song, refresh: Bool = false) async -> AboutAnswer {
        await answer(keptAs: CacheKey.about(.song, song.id)) { try await client.about(songID: song.id, refresh: refresh) }
    }

    /// An album page's About section.
    func about(album id: String, name: String, artist: String?) async -> AboutAnswer {
        await answer(keptAs: CacheKey.about(.album, id)) { try await client.about(albumID: id, name: name, artist: artist) }
    }

    /// An artist page's About section.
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

    // MARK: - Flags on About summaries

    /// Flags sent or taken back here since the answers were fetched, by "kind/id": `.some(nil)` is taken back. So
    /// a page and its Sources sheet agree before either asks again.
    private(set) var sentFlags: [String: SongAbout.Flag?] = [:]

    /// The flag on an About answer as it stands: one just sent or taken back here, else what the answer said.
    func flag(on about: SongAbout, kind: AboutKind) -> SongAbout.Flag? {
        if let sent = sentFlags["\(kind.rawValue)/\(about.id)"] { return sent }
        return about.flagged
    }

    /// "Flag for a fix" (`note` may be empty), or taken back with `clear`. False when the service didn't take it.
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

    // MARK: - Tracks

    /// Plexamp's Sonically Similar tracks.
    func similarSongs(to song: Song, limit: Int = 50, excludingArtist: Bool = false, maxDistance: Double? = nil) async -> [Song]? {
        guard isAvailable else { return nil }
        guard var hits = try? await client.similarTracks(to: song.id, limit: limit, excludingArtist: excludingArtist),
              !hits.isEmpty
        else { return nil }
        if let maxDistance { hits = hits.filter { $0.distance <= maxDistance } }
        return await hydrate(hits.map(\.id))
    }

    /// Plexamp's Outside Your Comfort Zone.
    func distantSongs(from song: Song, limit: Int = 50) async -> [Song]? {
        guard isAvailable, let hits = try? await client.distantTracks(from: song.id, limit: limit), !hits.isEmpty
        else { return nil }
        return await hydrate(hits.map(\.id))
    }

    /// Ids are 22 characters and a separator: this many is under 40 KiB of address.
    static let maximumExcluded = 1500

    /// A radio around the seeds' shared sound, leaving out what is already queued.
    /// `varied`: drawn from a wider pool each time (`RadioVariety`) rather than the same
    /// nearest few, for a radio someone listens to rather than a pool a mix picks from.
    ///
    /// Only the last `maximumExcluded` of `excluding` go to the service: they go in the
    /// address, and a queue of the whole library would make one longer than the service
    /// reads (64 KiB). The rest are left to the caller, which drops what is queued anyway.
    ///
    /// `inBackground` for a radio nobody is waiting on -- a mix being built -- whose songs
    /// are looked up a few at a time (`RequestLane`).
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

    /// Plexamp's Sonic Adventure: the tracks between two, in order.
    func path(from start: Song, to end: Song, steps: Int = 10) async -> [Song]? {
        guard isAvailable, let hits = try? await client.path(from: start.id, to: end.id, steps: steps), !hits.isEmpty
        else { return nil }
        return await hydrate(hits.map(\.id))
    }

    /// The tracks that sound most like one of the model's tags — a mood station.
    func tagged(_ tag: String, limit: Int = 100) async -> [Song]? {
        guard isAvailable, let hits = try? await client.tagged(tag, limit: limit), !hits.isEmpty else { return nil }
        return await hydrate(hits.map(\.id))
    }

    // MARK: - Lyrics

    struct LyricMatch: Sendable, Identifiable {
        let song: Song
        /// The line that matched, as the lyrics write it.
        let line: String
        var id: String { song.id }
    }

    /// Songs with a line of lyrics like `query`, as songs that can be played. Nil when the
    /// service cannot answer, which a caller treats as no lyric matches.
    func lyricMatches(for query: String, limit: Int = 5) async -> [LyricMatch]? {
        guard let hits = await lyricHits(for: query, limit: limit) else { return nil }
        guard !hits.isEmpty else { return [] }
        let songs = await hydrate(hits.map(\.id)) ?? []
        let byID = Dictionary(songs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return hits.compactMap { hit in byID[hit.id].map { LyricMatch(song: $0, line: hit.line) } }
    }

    /// The service's answers as they are, for a screen that resolves its own songs.
    func lyricHits(for query: String, limit: Int = 25) async -> [SonicClient.LyricHit]? {
        guard isAvailable else { return nil }
        return try? await client.lyricSearch(query, limit: limit)
    }

    // MARK: - Albums and artists

    func similarAlbums(to albumID: String, limit: Int = 12) async -> [Album]? {
        await similarAlbumsWithSingles(to: albumID, limit: limit)?.map(\.album)
    }

    /// The same, each with its one song when it is a single: a single's card plays that
    /// song rather than opening an album page with one track on it (2026-11-03). The
    /// details are fetched for the cards anyway, so the song costs nothing more.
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

    // MARK: - Shapes for Sweet Fades

    /// A streamed track's intro and outro, from the service's loudness readings — so its
    /// fades are measured like a cached track's, without having the file.
    func shape(for songID: String) -> TrackShape? {
        shapes[songID]
    }

    /// Fetches the shapes of tracks that will be faded soon, once each. `onMissing` hears
    /// of each one the service cannot give — not analysed yet, or no service to ask — so
    /// the caller can measure it some other way.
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

    // MARK: - Hydration

    /// Songs for ids, in the service's order, each fetched once and remembered.
    private func hydrate(_ ids: [String], inBackground: Bool = false) async -> [Song]? {
        guard let appState else { return nil }
        let api = appState.client
        let missing = ids.filter { songs[$0] == nil }
        let fetched = await ordered(missing) { id -> Song? in
            if inBackground {
                return await RequestLane.background.run { try? await api.song(id: id) }
            }
            return try? await api.song(id: id)
        }
        for song in fetched { songs[song.id] = song }
        let result = ids.compactMap { songs[$0] }
        return result.isEmpty ? nil : result
    }

    /// Runs `fetch` for every id at once and keeps the answers in the ids' order.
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
