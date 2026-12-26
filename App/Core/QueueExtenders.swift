import Foundation
import Observation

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

    enum Plan: Sendable {
        case nothing
        case album(id: String)
        case artistMix(ArtistRef)
        case artistRadio(artistID: String, seed: Song)
        case trackRadio(Song)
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
    private(set) var upcoming: [Song] = []
    private(set) var upcomingOption: Option?

    var isEnabled: Bool {
        didSet {
            UserDefaults.standard.set(isEnabled, forKey: Key.enabled)
            SettingsLog.changed("Autoplay", from: oldValue, to: isEnabled)
            queueKey = nil
            queueChanged()
        }
    }

    var albumDirection: AutoplayChoice {
        didSet {
            UserDefaults.standard.set(albumDirection.rawValue, forKey: Key.albumDirection)
            queueKey = nil
            queueChanged()
        }
    }

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var memory = AutoplayMemory(
        added: (UserDefaults.standard.dictionary(forKey: Key.memory) ?? [:]).compactMapValues {
            ($0 as? Double) ?? ($0 as? NSNumber)?.doubleValue
        }
    )
    @ObservationIgnored private var queueKey: String?
    @ObservationIgnored private var computeTask: Task<Void, Never>?
    @ObservationIgnored private var addTask: Task<[Song]?, Never>?
    @ObservationIgnored private var previewTask: Task<Void, Never>?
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


    func select(_ choice: AutoplayChoice) {
        let changed = choice != selected
        selected = choice
        // Offline there is one card, which is not a choice to remember.
        if appState?.isServerUnreachable != true {
            UserDefaults.standard.set(choice.rawValue, forKey: endedWithAlbum ? Key.albumChoice : Key.otherChoice)
        }
        if changed { preview() }
    }

    func serverChanged() {
        queueKey = nil
        queueChanged()
    }

    private func preferred(endedWithAlbum: Bool) -> AutoplayChoice {
        let stored = UserDefaults.standard.object(forKey: endedWithAlbum ? Key.albumChoice : Key.otherChoice) as? Int
        return stored.flatMap(AutoplayChoice.init(rawValue:))
            ?? AutoplayRules.defaultChoice(endedWithAlbum: endedWithAlbum, albumDirection: albumDirection)
    }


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
        if appState?.isServerUnreachable == true { return offlinePreview() }
        guard let appState else { return }
        let queue = appState.player.queue
        guard let lastIndex = queue.order.last, queue.tracks.indices.contains(lastIndex) else { return }
        let last = queue.tracks[lastIndex]
        let client = appState.client
        let albumEnding = AutoplayRules.endsWithAlbum(queue)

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

    private func pick() async -> (option: Option, songs: [Song])? {
        guard let appState else { return nil }
        for choice in AutoplayRules.attempts(selected: selected, available: options.map(\.choice)) {
            // Each option left would wait out its own timeout, one after another.
            guard !Task.isCancelled, !appState.isServerUnreachable else { return nil }
            let option = options.first { $0.choice == choice } ?? Option(
                choice: .libraryRadio, title: AutoplayChoice.libraryRadio.title,
                subtitle: "Anything from your library", plan: .library
            )
            let songs = await songs(for: option)
            guard !Task.isCancelled else { return nil }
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

    private func remember(_ songs: [Song], from option: Option) {
        guard !option.choice.isAlbum else { return }
        memory.note(songs)
        UserDefaults.standard.set(memory.added, forKey: Key.memory)
    }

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


    /// The options are worked out seconds after the end of the queue changes: a last track that ended
    /// before then found nothing selected, and the music stopped.
    @discardableResult
    func extend() async -> Bool {
        await endOfQueue(adding: true) != nil
    }

    func songsForEnd() async -> [Song] {
        await endOfQueue(adding: false) ?? []
    }

    private func endOfQueue(adding: Bool) async -> [Song]? {
        if let addTask { return await addTask.value }
        guard isActive, appState != nil else { return nil }

        isAdding = true
        let task = Task { [weak self] () -> [Song]? in
            guard let self, let appState = self.appState else { return nil }
            let generation = appState.player.playGeneration
            if appState.isServerUnreachable {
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

    /// Most of the server's answers span every library.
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
            // The server's similar songs for an artist id come back empty.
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
