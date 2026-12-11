import Foundation
import Observation

/// Plexamp's Autoplay: when the queue is about to run out, what plays next.
///
/// A few seconds after the end of the queue changes, every choice that makes sense for
/// it is worked out *concretely* — not "Next Album" but the album itself, with its cover —
/// and shown as a carousel at the bottom of Up Next, with the songs the selected one will
/// add listed under it: Up Next says what is coming, rather than ending at the last track.
/// Those songs are added when the last track is nearly over, early enough to fade or run
/// gaplessly into, or at once when next is pressed on it or one of them is tapped.
///
/// The selection is remembered separately for a queue that ended with an album and one
/// that did not, as Plexamp does: after an album you usually want the next one, after a
/// playlist you do not.
@MainActor
@Observable
final class AutoplayService {
    struct Option: Identifiable, Sendable {
        let choice: AutoplayChoice
        let title: String
        let subtitle: String
        var coverArt: String?
        let plan: Plan

        var id: Int { choice.rawValue }
    }

    /// What to fetch when an option is chosen. Worked out with the option, so adding it
    /// is one request rather than the whole chain again.
    enum Plan: Sendable {
        case nothing
        case album(id: String)
        case artistMix(ArtistRef)
        case artistRadio(artistID: String, seed: Song)
        case trackRadio(Song)
        /// The playlist, in play order: a few are drawn from it each time the songs are.
        case playlistRadio(pool: [Song])
        case similarArtists(seed: Song)
        case decade(start: Int)
        case library
    }

    private enum Key {
        static let enabled = "autoplay.enabled"
        static let albumChoice = "autoplay.albumChoice"
        static let otherChoice = "autoplay.otherChoice"
        static let albumDirection = "autoplay.albumDirection"
        static let memory = "autoplay.recentlyAdded"
    }

    private(set) var options: [Option] = []
    private(set) var selected: AutoplayChoice?
    private(set) var endedWithAlbum = false
    private(set) var isAdding = false
    /// What the selection will add, worked out with the options: shown under the
    /// carousel, and added as it is, so what was shown is what plays.
    private(set) var upcoming: [Song] = []
    /// The option `upcoming` is from: the selection, or the next one on offer when that
    /// had nothing new.
    private(set) var upcomingOption: Option?

    var isEnabled: Bool {
        didSet {
            UserDefaults.standard.set(isEnabled, forKey: Key.enabled)
            SettingsLog.changed("Autoplay", from: oldValue, to: isEnabled)
            queueKey = nil
            queueChanged()
        }
    }

    /// Plexamp's Album Direction: after an album, offer the next one or the previous one.
    var albumDirection: AutoplayChoice {
        didSet {
            UserDefaults.standard.set(albumDirection.rawValue, forKey: Key.albumDirection)
            queueKey = nil
            queueChanged()
        }
    }

    @ObservationIgnored private weak var appState: AppState?
    /// What Autoplay added lately, held back from what it adds next.
    @ObservationIgnored private var memory = AutoplayMemory(
        added: (UserDefaults.standard.dictionary(forKey: Key.memory) ?? [:]).compactMapValues {
            ($0 as? Double) ?? ($0 as? NSNumber)?.doubleValue
        }
    )
    @ObservationIgnored private var queueKey: String?
    @ObservationIgnored private var computeTask: Task<Void, Never>?
    @ObservationIgnored private var addTask: Task<[Song]?, Never>?
    @ObservationIgnored private var previewTask: Task<Void, Never>?
    /// The end of the queue `upcoming` was worked out for.
    @ObservationIgnored private var upcomingKey: String?

    init() {
        let defaults = UserDefaults.standard
        isEnabled = defaults.object(forKey: Key.enabled) as? Bool ?? true
        albumDirection = (defaults.object(forKey: Key.albumDirection) as? Int)
            .flatMap(AutoplayChoice.init(rawValue:)) ?? .nextAlbum
    }

    func configure(appState: AppState) {
        self.appState = appState
    }

    /// Whether the carousel applies to the queue as it stands. Not while another device
    /// is being played to: its own Autoplay decides what it plays next.
    var isActive: Bool {
        guard isEnabled, let player = appState?.player, player.remote == nil else { return false }
        return AutoplayRules.isActive(
            repeatMode: player.queue.repeatMode,
            upNextCount: player.queue.upNextCount,
            isSelfExtending: player.isSelfExtending
        )
    }

    var selectedOption: Option? {
        options.first { $0.choice == selected }
    }

    // MARK: - Choosing

    func select(_ choice: AutoplayChoice) {
        let changed = choice != selected
        selected = choice
        // Offline there is one card, which is not a choice to remember.
        if appState?.isServerUnreachable != true {
            UserDefaults.standard.set(choice.rawValue, forKey: endedWithAlbum ? Key.albumChoice : Key.otherChoice)
        }
        if changed { preview() }
    }

    /// The server went silent or came back: the options are worked out again, from this
    /// device or from the server.
    func serverChanged() {
        queueKey = nil
        queueChanged()
    }

    private func preferred(endedWithAlbum: Bool) -> AutoplayChoice {
        let stored = UserDefaults.standard.object(forKey: endedWithAlbum ? Key.albumChoice : Key.otherChoice) as? Int
        return stored.flatMap(AutoplayChoice.init(rawValue:))
            ?? AutoplayRules.defaultChoice(endedWithAlbum: endedWithAlbum, albumDirection: albumDirection)
    }

    // MARK: - Working out the options

    /// Called on every queue change. Cheap unless the end of the queue moved, and even
    /// then it waits three seconds — Plexamp's delay — so a run of edits costs one pass.
    func queueChanged() {
        guard isActive, let queue = appState?.player.queue else {
            computeTask?.cancel()
            options = []
            queueKey = nil
            clearUpcoming()
            return
        }

        let key = queue.order.suffix(2)
            .compactMap { queue.tracks.indices.contains($0) ? queue.tracks[$0].id : nil }
            .joined(separator: "-")
        guard key != queueKey else { return }
        queueKey = key
        options = []
        clearUpcoming()

        computeTask?.cancel()
        computeTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled else { return }
            await self?.compute()
        }
    }

    private func compute() async {
        // Every option asks the server; with none, the one option is the songs on this device,
        // shown under the carousel as any other would be.
        if appState?.isServerUnreachable == true { return offlinePreview() }
        guard let appState else { return }
        let queue = appState.player.queue
        guard let lastIndex = queue.order.last, queue.tracks.indices.contains(lastIndex) else { return }
        let last = queue.tracks[lastIndex]
        let client = appState.client
        let albumEnding = AutoplayRules.endsWithAlbum(queue)

        // The two lookups most options need, made once.
        var artist: ArtistDetail?
        var similar: [Artist] = []
        if let artistID = last.primaryArtistID {
            async let detail = client.artistDetail(id: artistID)
            async let info = client.artistInfo(id: artistID, similarCount: 10)
            if let found = try? await detail {
                artist = await appState.radio.keeping(found, in: appState.scope.scope)
            }
            similar = (try? await info)?.similarArtists ?? []
        }

        var built: [Option] = []
        for choice in AutoplayRules.choices(endedWithAlbum: albumEnding, albumDirection: albumDirection) {
            guard !Task.isCancelled else { return }
            if let option = await option(for: choice, last: last, artist: artist, similar: similar) {
                built.append(option)
            }
        }

        endedWithAlbum = albumEnding
        options = built
        selected = AutoplayRules.selection(
            preferred: preferred(endedWithAlbum: albumEnding),
            available: built.map(\.choice)
        )
        await Diagnostics.shared.record(
            "autoplay",
            "after “\(last.title)”: \(built.map(\.choice.title).joined(separator: ", ")); chose \(selected?.title ?? "nothing")"
        )
        preview()
    }

    // MARK: - What comes next

    /// Works out `upcoming` for the selection, replacing whatever it was.
    /// The option there is with no server: songs on this device (`OfflinePicks`), the last
    /// song's artist and genre first, previewed so Up Next shows what will play.
    private static let offlineOption = Option(
        choice: .libraryRadio, title: "On This Device", subtitle: "Songs downloaded here", plan: .nothing
    )

    private func offlinePreview() {
        guard let appState else { return }
        options = [Self.offlineOption]
        selected = .libraryRadio
        upcoming = offlinePicks(appState)
        upcomingOption = upcoming.isEmpty ? nil : Self.offlineOption
        upcomingKey = queueKey
    }

    private func offlinePicks(_ appState: AppState) -> [Song] {
        var generator = SystemRandomNumberGenerator()
        return OfflinePicks.pick(
            from: appState.downloads.catalog.entries.values.map(\.song), after: appState.player.queue.tracks.last,
            queued: Set(appState.player.queue.tracks.map(\.id)), recent: memory.recent(), limit: 10,
            using: &generator
        )
    }

    private func preview() {
        if appState?.isServerUnreachable == true { return offlinePreview() }
        previewTask?.cancel()
        upcoming = []
        upcomingOption = nil
        upcomingKey = nil
        guard isActive, !options.isEmpty else { return }
        let key = queueKey
        previewTask = Task { [weak self] in
            guard let self, let picked = await self.pick(), !Task.isCancelled, self.queueKey == key else { return }
            self.upcoming = picked.songs
            self.upcomingOption = picked.option
            self.upcomingKey = key
        }
    }

    private func clearUpcoming() {
        previewTask?.cancel()
        previewTask = nil
        upcoming = []
        upcomingOption = nil
        upcomingKey = nil
    }

    /// The selection's songs, or -- when it has nothing new to give -- the next option's,
    /// down to Library Radio. Nil with Silence chosen, or when nothing has anything.
    private func pick() async -> (option: Option, songs: [Song])? {
        guard let appState else { return nil }
        for choice in AutoplayRules.attempts(selected: selected, available: options.map(\.choice)) {
            // The server stopped answering part-way: each option left would wait out its
            // own timeout, one after another.
            guard !Task.isCancelled, !appState.isServerUnreachable else { return nil }
            let option = options.first { $0.choice == choice } ?? Option(
                choice: .libraryRadio, title: AutoplayChoice.libraryRadio.title,
                subtitle: "Anything from your library", plan: .library
            )
            let songs = await songs(for: option)
            guard !Task.isCancelled else { return nil }
            // Songs skipped early lately stay out of radio, when skips shape what plays;
            // an album is kept whole.
            let fresh = AutoplayRules.fresh(
                songs,
                queued: Set(appState.player.queue.tracks.map(\.id)),
                avoided: option.choice.isAlbum ? [] : appState.skips.avoided(),
                recent: option.choice.isAlbum ? [] : memory.recent(),
                queuedRecordings: option.choice.isAlbum ? nil : Set(appState.player.queue.tracks.map(MixEngine.identity)),
                limit: option.choice.trackCount
            )
            if !fresh.isEmpty { return (option, fresh) }
            await Diagnostics.shared.record("autoplay", "\(option.choice.title) had nothing new (\(songs.count) found)")
        }
        return nil
    }

    /// Songs Autoplay put on, remembered for two weeks (`AutoplayMemory`). An album is the
    /// album, not a pick, and is not.
    private func remember(_ songs: [Song], from option: Option) {
        guard !option.choice.isAlbum else { return }
        memory.note(songs)
        UserDefaults.standard.set(memory.added, forKey: Key.memory)
    }

    /// One of the songs under the carousel, tapped: Autoplay's songs go on now, and play
    /// from that one.
    func play(fromUpcoming index: Int) {
        guard let appState, appState.player.remote == nil, upcoming.indices.contains(index),
              let option = upcomingOption
        else { return }
        let songs = upcoming
        let player = appState.player
        let first = player.queue.order.count
        player.append(songs)
        remember(songs, from: option)
        Task { await Diagnostics.shared.record("autoplay", "added \(songs.count) from \(option.title), playing from #\(index + 1)") }
        player.jump(toOrderIndex: first + index)
    }

    private func option(for choice: AutoplayChoice, last: Song, artist: ArtistDetail?, similar: [Artist]) async -> Option? {
        let artistName = artist?.name ?? last.artist ?? "Artist"

        switch choice {
        case .silence:
            return Option(choice: choice, title: "Silence", subtitle: "The party is over.", plan: .nothing)

        case .nextAlbum, .previousAlbum:
            guard let albumID = last.albumId, let artist,
                  let album = AutoplayRules.neighbour(of: albumID, in: artist.album ?? [], direction: choice)
            else { return nil }
            return Option(choice: choice, title: album.name, subtitle: choice.title, coverArt: album.coverArt, plan: .album(id: album.id))

        case .similarAlbum:
            guard let appState else { return nil }
            // The sonically nearest album by someone else, when the analysis has it.
            if let albumID = last.albumId,
               let near = await appState.sonic.similarAlbums(to: albumID, limit: 5),
               let album = await appState.radio.keeping(near, in: appState.scope.scope).first {
                return Option(
                    choice: choice, title: album.name, subtitle: "Similar Album · \(album.artist ?? "")",
                    coverArt: album.coverArt, plan: .album(id: album.id)
                )
            }
            for candidate in similar.prefix(3) {
                guard let found = try? await appState.client.artistDetail(id: candidate.id) else { continue }
                let detail = await appState.radio.keeping(found, in: appState.scope.scope)
                guard let album = (detail.album ?? []).max(by: { $0.allTimePlays < $1.allTimePlays }) else { continue }
                return Option(
                    choice: choice, title: album.name, subtitle: "Similar Album · \(detail.name)",
                    coverArt: album.coverArt, plan: .album(id: album.id)
                )
            }
            return nil

        case .artistMix:
            guard let id = last.primaryArtistID else { return nil }
            return Option(
                choice: choice, title: "\(artistName) Mix", subtitle: choice.title, coverArt: last.coverArt,
                plan: .artistMix(ArtistRef(id: id, name: artistName))
            )

        case .artistRadio:
            guard let id = last.primaryArtistID else { return nil }
            return Option(
                choice: choice, title: "\(artistName) Radio", subtitle: choice.title, coverArt: last.coverArt,
                plan: .artistRadio(artistID: id, seed: last)
            )

        case .trackRadio:
            return Option(choice: choice, title: "\(last.title) Radio", subtitle: choice.title, coverArt: last.coverArt, plan: .trackRadio(last))

        case .playlistRadio:
            guard let queue = appState?.player.queue, let pool = PlaylistRadio.pool(queue) else { return nil }
            let source = queue.sourceDescription
            // Not the last song's cover, which Track Radio's card has.
            let cover = pool.first { $0.coverArt != nil && $0.coverArt != last.coverArt }?.coverArt ?? pool.first?.coverArt
            return Option(
                choice: choice, title: source.isEmpty ? choice.title : "\(source) Radio",
                subtitle: source.isEmpty ? "From the whole queue" : choice.title,
                coverArt: cover, plan: .playlistRadio(pool: pool)
            )

        case .similarArtists:
            let names = similar.prefix(3).map(\.name)
            return Option(
                choice: choice, title: choice.title,
                subtitle: names.isEmpty ? "Like \(artistName)" : names.joined(separator: ", "),
                coverArt: similar.first?.coverArt, plan: .similarArtists(seed: last)
            )

        case .decade:
            guard let year = last.year, year > 0 else { return nil }
            let start = AutoplayRules.decadeStart(of: year)
            return Option(choice: choice, title: "The \(start)s", subtitle: choice.title, plan: .decade(start: start))

        case .libraryRadio:
            return Option(choice: choice, title: choice.title, subtitle: "Anything from your library", plan: .library)
        }
    }

    // MARK: - Adding

    /// Adds tracks to the end of the queue: the songs shown under the carousel, or -- when
    /// those are not ready or no longer fit -- the selected option's, falling back to the
    /// next option's down to Library Radio. Returns whether anything was added; safe to
    /// call repeatedly, as the player does while the last track ends.
    ///
    /// The options are worked out here if they are not ready yet. They are built a few
    /// seconds after the end of the queue changes, from several requests; a last track
    /// that ended first found nothing selected, and the music stopped.
    @discardableResult
    func extend() async -> Bool {
        await endOfQueue(adding: true) != nil
    }

    /// For the Rust engine on the iPhone, which plays the queue and asks as it ends: the
    /// songs `extend()` would add, chosen the same way (what Up Next shows is what goes on),
    /// handed back for the engine to add to the queue it is ending. Empty when Autoplay is
    /// off or has nothing to add.
    func songsForEnd() async -> [Song] {
        await endOfQueue(adding: false) ?? []
    }

    /// The songs for the end of the queue: added here when `adding`, else only handed back.
    /// Nil when nothing was found or the queue changed meanwhile.
    private func endOfQueue(adding: Bool) async -> [Song]? {
        if let addTask { return await addTask.value }
        guard isActive, appState != nil else { return nil }

        isAdding = true
        let task = Task { [weak self] () -> [Song]? in
            guard let self, let appState = self.appState else { return nil }
            // The queue this is for. One put on while the options were worked out or the
            // songs fetched -- an album tapped meanwhile -- gets nothing added to its end.
            let generation = appState.player.playGeneration
            // No server to ask: songs on this device, the last one's artist and genre first,
            // so the music keeps going rather than stopping where the queue ends.
            if appState.isServerUnreachable {
                // What Up Next shows, when it was worked out for this queue end.
                let queued = Set(appState.player.queue.tracks.map(\.id))
                let previewed = self.upcomingOption?.title == Self.offlineOption.title && self.upcomingKey == self.queueKey
                    ? self.upcoming.filter { !queued.contains($0.id) } : []
                let songs = previewed.isEmpty ? self.offlinePicks(appState) : previewed
                guard !songs.isEmpty else {
                    await Diagnostics.shared.record("autoplay", "no server, and nothing on this device to add")
                    return nil
                }
                if adding { appState.player.append(songs) }
                self.memory.note(songs)
                UserDefaults.standard.set(self.memory.added, forKey: Key.memory)
                await Diagnostics.shared.record("autoplay", "no server: \(adding ? "added" : "handed the player") \(songs.count) songs on this device")
                return songs
            }
            if self.options.isEmpty {
                self.computeTask?.cancel()
                await self.compute()
            }
            if AutoplayRules.attempts(selected: self.selected, available: self.options.map(\.choice)).isEmpty {
                await Diagnostics.shared.record("autoplay", "Silence chosen: stopping")
                return nil
            }
            // What Up Next is showing, once it is ready, is what goes on.
            await self.previewTask?.value
            var picked: (option: Option, songs: [Song])?
            if let option = self.upcomingOption, self.upcomingKey == self.queueKey {
                let queued = Set(appState.player.queue.tracks.map(\.id))
                let songs = self.upcoming.filter { !queued.contains($0.id) }
                if !songs.isEmpty { picked = (option, songs) }
            }
            if picked == nil { picked = await self.pick() }
            guard appState.player.playGeneration == generation, appState.player.remote == nil else {
                await Diagnostics.shared.record("autoplay", "another queue was started meanwhile: adding nothing")
                return nil
            }
            guard let picked else {
                await Diagnostics.shared.record("autoplay", "nothing to add from any option")
                return nil
            }
            if adding { appState.player.append(picked.songs) }
            self.remember(picked.songs, from: picked.option)
            await Diagnostics.shared.record("autoplay", "\(adding ? "added" : "handed the player") \(picked.songs.count) from \(picked.option.title)")
            return picked.songs
        }
        addTask = task
        let added = await task.value
        addTask = nil
        isAdding = false
        return added
    }

    /// An option's songs, from the library chosen: most of the server's answers behind them
    /// span every library.
    private func songs(for option: Option) async -> [Song] {
        guard let appState else { return [] }
        return await appState.radio.keeping(await songsAnywhere(for: option), in: appState.scope.scope)
    }

    private func songsAnywhere(for option: Option) async -> [Song] {
        guard let appState else { return [] }
        let client = appState.client
        let scope = appState.scope.scope
        let radio = appState.radio
        let count = option.choice.trackCount

        switch option.plan {
        case .nothing:
            return []
        case let .album(id):
            return (try? await client.albumDetail(id: id))?.songs ?? []
        case let .artistMix(artist):
            return await radio.artistMix(artist, scope: scope, size: count)
        case let .artistRadio(artistID, seed):
            // The artist and those like them, mixed: Navidrome's similar songs for an
            // artist id come back empty, so this is assembled from both halves.
            async let own = client.artistSongs(id: artistID)
            async let like = client.similarSongs(toSongID: seed.id, count: count)
            let mine = ((try? await own) ?? []).shuffled().prefix(count / 3)
            let theirs = (try? await like) ?? []
            return Array((Array(mine) + theirs).shuffled().prefix(count))
        case let .trackRadio(seed):
            let queued = appState.player.queue.tracks.map(\.id)
            if let sonic = await appState.sonic.radio(seeds: [seed.id], excluding: queued, limit: count, varied: true) {
                return sonic
            }
            return Array(await radio.mix(seed: seed, scope: scope, size: count + 1).dropFirst())
        case let .playlistRadio(pool):
            var generator = SystemRandomNumberGenerator()
            let seeds = PlaylistRadio.seeds(from: pool, using: &generator)
            let queued = appState.player.queue.tracks.map(\.id)
            let sonic = appState.sonic
            let radios = await withTaskGroup(of: (Int, [Song]).self) { group in
                for (index, seed) in seeds.enumerated() {
                    group.addTask {
                        if let found = await sonic.radio(seeds: [seed.id], excluding: queued, limit: PlaylistRadio.perSeed, varied: true) {
                            return (index, found)
                        }
                        return (index, Array(await radio.mix(seed: seed, scope: scope, size: PlaylistRadio.perSeed + 1).dropFirst()))
                    }
                }
                var found = [[Song]](repeating: [], count: seeds.count)
                for await (index, songs) in group { found[index] = songs }
                return found
            }
            await Diagnostics.shared.record(
                "autoplay", "Playlist Radio around \(seeds.map { "“\($0.title)”" }.joined(separator: ", ")) of \(pool.count)"
            )
            // Twice the count: the queued and the lately skipped come out after.
            return PlaylistRadio.interleave(radios, limit: count * 2)
        case let .similarArtists(seed):
            // `getSimilarSongs2` is exactly this: tracks by artists similar to the seed's.
            let artist = seed.primaryArtistID
            let similar = (try? await client.similarSongs(toSongID: seed.id, count: count * 2)) ?? []
            let others = similar.filter { $0.primaryArtistID != artist }
            return Array((others.isEmpty ? similar : others).prefix(count))
        case let .decade(start):
            return (try? await client.randomSongs(size: count, fromYear: start, toYear: start + 9, scope: scope)) ?? []
        case .library:
            return (try? await client.randomSongs(size: count, scope: scope)) ?? []
        }
    }
}

/// Plexamp's Guest DJs, run against Navidrome. The rules — when to act, where to insert,
/// what to filter out — are `GuestDJRules`, which is tested; this does the fetching.
@MainActor
@Observable
final class GuestDJService {
    private enum Key {
        static let dj = "guestDJ.mode"
        static let generated = "guestDJ.generated"
        static let processed = "guestDJ.processed"
    }

    private(set) var dj: GuestDJ?
    /// The DJ's picks still in play, by song id: shown with a badge in the queue, and
    /// removed if the DJ is dismissed.
    private(set) var generated: Set<String> = []

    @ObservationIgnored private var processed: Set<String> = []
    @ObservationIgnored private var pool: [Song] = []
    @ObservationIgnored private var poolDrawn = false
    @ObservationIgnored private var isProcessing = false
    /// The last picks put in, and the track they went in after, until the queue shows them.
    @ObservationIgnored private var pending: (picks: Set<String>, after: String)?
    @ObservationIgnored private var debounce: Task<Void, Never>?
    @ObservationIgnored private var artistSongs: [String: [Song]] = [:]
    @ObservationIgnored private weak var appState: AppState?

    init() {
        let defaults = UserDefaults.standard
        dj = defaults.string(forKey: Key.dj).flatMap(GuestDJ.init(rawValue:))
        generated = Set(defaults.stringArray(forKey: Key.generated) ?? [])
        processed = Set(defaults.stringArray(forKey: Key.processed) ?? [])
    }

    func configure(appState: AppState) {
        self.appState = appState
    }

    func isPick(_ song: Song) -> Bool {
        generated.contains(song.id)
    }

    /// Changes DJ. The outgoing one's upcoming picks leave with it, as in Plexamp.
    func setDJ(_ new: GuestDJ?) {
        guard new != dj else { return }
        appState?.player.removeUpcoming(ids: generated)
        dj = new
        UserDefaults.standard.set(new?.rawValue, forKey: Key.dj)
        reset()
        queueChanged()
    }

    /// A new queue: the DJ stays, its memory of the old one goes.
    func queueReplaced() {
        reset()
    }

    func queueChanged() {
        guard dj != nil else { return }
        debounce?.cancel()
        debounce = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled else { return }
            await self?.process()
        }
    }

    private func reset() {
        generated = []
        processed = []
        pool = []
        poolDrawn = false
        pending = nil
        save()
    }

    private func save() {
        UserDefaults.standard.set(Array(generated), forKey: Key.generated)
        UserDefaults.standard.set(Array(processed), forKey: Key.processed)
    }

    private func process() async {
        guard let dj, let appState, !isProcessing else { return }
        let player = appState.player
        guard let current = player.queue.current else { return }
        if let pending {
            // Once the track has changed, those picks are behind or ahead as they are.
            guard pending.after != current.id || !GuestDJRules.awaitingPicks(pending.picks, in: player.queue) else { return }
            self.pending = nil
        }
        guard let point = GuestDJRules.insertionPoint(for: dj, in: player.queue, generated: generated, processed: processed)
        else { return }

        isProcessing = true
        defer { isProcessing = false }

        let next = player.queue.upcoming(1).first
        let picks = await pick(for: dj, current: current, next: next)

        // The queue may have moved on while the server answered.
        guard self.dj == dj, player.queue.current?.id == current.id,
              GuestDJRules.insertionPoint(for: dj, in: player.queue, generated: generated, processed: processed) == point
        else { return }

        processed.insert(current.id)
        if !picks.isEmpty {
            generated.formUnion(picks.map(\.id))
            pending = (Set(picks.map(\.id)), current.id)
            player.insertPicks(picks, afterOrderIndex: point)
        }
        // A pool DJ that has played its whole pool is done, and steps aside.
        if dj.keepsTheNextTwo, poolDrawn, pool.isEmpty, picks.isEmpty {
            self.dj = nil
            UserDefaults.standard.removeObject(forKey: Key.dj)
        }
        save()
    }

    private func pick(for dj: GuestDJ, current: Song, next: Song?) async -> [Song] {
        guard let appState else { return [] }
        let client = appState.client
        let queue = appState.player.queue.tracks
        let filter = { (songs: [Song]) in GuestDJRules.filter(songs, queue: queue, generated: self.generated) }
        // Only songs in the library chosen: none of the answers below keeps to one.
        let radio = appState.radio
        let scope = appState.scope.scope
        let scoped = { (songs: [Song]) async in await radio.keeping(songs, in: scope) }

        let sonic = appState.sonic

        switch dj {
        case .gemini:
            // Plexamp's own query: the ten nearest by other artists within 0.175.
            if let twins = await sonic.similarSongs(to: current, limit: 10, excludingArtist: true, maxDistance: 0.175),
               let twin = filter(await scoped(twins)).first {
                return [twin]
            }
            let similar = await scoped((try? await client.similarSongs(toSongID: current.id, count: 20)) ?? [])
            let others = similar.filter { $0.primaryArtistID != current.primaryArtistID }
            return Array(filter(others).prefix(1))

        case .twofer:
            guard let artist = current.primaryArtistID else { return [] }
            let theirs = await scoped(await songs(byArtist: artist)).filter { $0.id != current.id }
            return Array(filter(theirs.shuffled()).prefix(1))

        case .stretch:
            guard let next else { return [] }
            // Plexamp's: a short sonic adventure from this track to the next, three of its
            // steps at random, kept in order.
            if let path = await sonic.path(from: current, to: next, steps: 8) {
                let steps = filter(await scoped(path))
                if !steps.isEmpty {
                    let chosen = Set(steps.shuffled().prefix(dj.insertCount).map(\.id))
                    return steps.filter { chosen.contains($0.id) }
                }
            }
            async let from = client.similarSongs(toSongID: current.id, count: 20)
            async let to = client.similarSongs(toSongID: next.id, count: 20)
            let outgoing = filter(await scoped((try? await from) ?? []))
            let incoming = filter(await scoped((try? await to) ?? []))
            return GuestDJRules.bridge(fromRelated: outgoing, toRelated: incoming, count: dj.insertCount)

        case .freeze, .contempo, .groupie:
            if !poolDrawn {
                guard let drawn = await drawPool(for: dj, seed: current) else { return [] }
                pool = filter(await scoped(drawn))
                poolDrawn = true
            }
            pool = filter(pool)
            let taken = Array(pool.prefix(dj.insertCount))
            pool.removeFirst(taken.count)
            return taken
        }
    }

    /// Nil when the pool cannot be drawn from this track at all — Contempo with no year —
    /// so the DJ tries again on the next one rather than giving up.
    private func drawPool(for dj: GuestDJ, seed: Song) async -> [Song]? {
        guard let appState else { return nil }
        let client = appState.client
        let scope = appState.scope.scope

        switch dj {
        case .freeze:
            if let sonic = await appState.sonic.radio(seeds: [seed.id], limit: dj.poolSize) {
                return sonic
            }
            return (try? await client.similarSongs(toSongID: seed.id, count: dj.poolSize)) ?? []
        case .contempo:
            guard let year = seed.year, year > 0 else { return nil }
            return (try? await client.randomSongs(size: dj.poolSize, fromYear: year - 2, toYear: year + 2, scope: scope)) ?? []
        case .groupie:
            guard let artist = seed.primaryArtistID else { return nil }
            return Array(await songs(byArtist: artist).filter { $0.id != seed.id }.shuffled().prefix(dj.poolSize))
        case .stretch, .gemini, .twofer:
            return nil
        }
    }

    /// A whole discography is a request per album, so it is fetched once per artist.
    private func songs(byArtist id: String) async -> [Song] {
        if let known = artistSongs[id] { return known }
        let fetched = (try? await appState?.client.artistSongs(id: id)) ?? []
        artistSongs[id] = fetched
        return fetched
    }
}
