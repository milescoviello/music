import Foundation
import Observation

@MainActor
@Observable
final class DailyMixes {
    struct Mix: Codable, Sendable, Identifiable {
        let id: String
        var title: String
        var subtitle: String
        var songs: [Song]
        /// Optional: mixes cached before extending existed have none.
        var recipeIndex: Int?
        var isExhausted: Bool?

        var covers: [String] { MixEngine.covers(of: songs) }
    }

    /// Below this a "mix" is a short playlist. Twelve rather than fifteen because the
    /// original figure was silently dropping mixes that were perfectly usable: eight
    /// favourite artists at three tracks each is 24 candidates *before* de-duplication and
    /// the excluded week, and this library's twin copies eat a lot of that.
    static let minimumTracks = 12

    static let maximumMixes = 40

    /// The wait is the round trips, not the size of the answer.
    private static let extensionSize = 50

    private static let firstPageSize = 4
    private static let pageSize = 2

    private static let whileListeningTarget = 10

    private(set) var mixes: [Mix] = []
    private(set) var isBuilding = false
    private(set) var canLoadMore = true

    private var builtDay: Date?
    private var builtScope: String?
    private var buildTask: Task<Void, Never>?
    /// The build `forgetToday` stopped, which the next one waits out: a stopped build ran
    /// on, every request it made cancelled, found nothing for any recipe, and said there
    /// were no more to find -- while the build for the library just chosen, seeing one
    /// still under way, never started. Home was left with no mixes at all (2026-11-08).
    private var stoppedBuild: Task<Void, Never>?
    private var generation = 0
    private var extendTask: Task<Void, Never>?
    private(set) var isExtending = false

    var onExtended: ((Mix, [Song]) -> Void)?

    struct Context {
        var samples: [MixEngine.Sample]
        var artists: [String]
        var genres: [String]
        var recent: Set<String>
        var artistCandidates: [Song]
        var played: [MixEngine.Played]
        var affinity: [String: Double]
    }

    private var context: Context?
    @ObservationIgnored private var requestedScope: LibraryScope?
    private var used: Set<String> = []
    private var identities: Set<String> = []
    private var nextRecipe = 0

    private struct Stored: Codable, Sendable {
        var day: Date
        var scope: String
        var mixes: [Mix]
        /// Optional: files written before paging existed have none.
        var nextRecipe: Int?
    }

    func mix(id: String) -> Mix? { mixes.first { $0.id == id } }

    func forgetToday() {
        buildTask?.cancel()
        if let buildTask { stoppedBuild = buildTask }
        buildTask = nil
        generation += 1
        builtDay = nil
        builtScope = nil
        context = nil
        used = []
        identities = []
        nextRecipe = 0
        canLoadMore = true
        mixes = []
    }

    /// Not `async`: SwiftUI cancels Home's `.task` when that view goes away, so opening a mix or
    /// switching tabs stopped the build part-way, and the day kept what it had by then.
    func load(appState: AppState, scope: LibraryScope) {
        start(appState: appState, scope: scope, wanted: Self.firstPageSize)
    }

    func loadMore(appState: AppState, scope: LibraryScope) {
        guard canLoadMore else { return }
        start(appState: appState, scope: scope, wanted: Self.pageSize)
    }

    func topUpWhileListening(appState: AppState, scope: LibraryScope) {
        guard canLoadMore, mixes.count < Self.whileListeningTarget else { return }
        start(appState: appState, scope: scope, wanted: Self.pageSize)
    }

    func loadAndWait(appState: AppState, scope: LibraryScope) async {
        load(appState: appState, scope: scope)
        await buildTask?.value
    }

    private func start(appState: AppState, scope: LibraryScope, wanted: Int) {
        let today = Calendar.current.startOfDay(for: .now)

        if let previous = requestedScope, previous.cacheKey != scope.cacheKey {
            SettingsLog.changed("Made for You", from: previous.logName, to: scope.logName)
        }
        requestedScope = scope

        if builtDay != nil, builtDay != today || builtScope != scope.cacheKey {
            forgetToday()
        }
        guard buildTask == nil, mixes.count < Self.maximumMixes else { return }

        let generation = generation
        let stopped = stoppedBuild
        stoppedBuild = nil
        buildTask = Task { [weak self] in
            await stopped?.value
            await self?.page(appState: appState, scope: scope, day: today, wanted: wanted, generation: generation)
            guard let self, self.generation == generation else { return }
            buildTask = nil
        }
    }

    /// The second version: Heavy Rotation changed from the top artists' charts to the
    /// songs actually played, and a day's mixes kept from before would hide that until
    /// tomorrow.
    private static func cacheKey(_ scopeKey: String) -> String {
        "daily-mixes-2-\(scopeKey)"
    }

    private func page(appState: AppState, scope: LibraryScope, day: Date, wanted: Int, generation: Int) async {
        let scopeKey = scope.cacheKey
        let key = Self.cacheKey(scopeKey)
        func isCurrent() -> Bool { self.generation == generation && !Task.isCancelled }

        if mixes.isEmpty, builtDay == nil,
           let stored: Stored = await appState.cache.load(Stored.self, for: key),
           isCurrent(), stored.day == day, stored.scope == scopeKey {
            mixes = stored.mixes
            nextRecipe = stored.nextRecipe ?? stored.mixes.count
            builtDay = stored.day
            builtScope = stored.scope
            for mix in stored.mixes { record(mix.songs) }
            if mixes.count >= wanted { return }
        }

        guard !isBuilding else { return }
        isBuilding = true
        defer { isBuilding = false }

        guard let context = await ensureContext(appState: appState, scope: scope, generation: generation),
              isCurrent()
        else { return }

        var added = 0
        var attempts = 0

        while added < wanted, attempts < 10, mixes.count < Self.maximumMixes, isCurrent() {
            let index = nextRecipe
            nextRecipe += 1
            attempts += 1

            guard let mix = await build(
                Self.recipe(at: index),
                index: index,
                appState: appState,
                context: context,
                scope: scope,
                day: day
            ), isCurrent() else { continue }

            var built = mix
            built.recipeIndex = index
            record(built.songs)
            mixes.append(built)
            added += 1
            attempts = 0
        }

        guard isCurrent() else { return }
        if added == 0, attempts >= 10 {
            canLoadMore = false
            await Diagnostics.shared.record("mixes", "no more recipes could be filled")
        }
        if mixes.count >= Self.maximumMixes { canLoadMore = false }

        guard !mixes.isEmpty else {
            await Diagnostics.shared.record("mixes", "built nothing — see the stage lines above")
            return
        }

        builtDay = day
        builtScope = scopeKey
        await appState.cache.store(
            Stored(day: day, scope: scopeKey, mixes: mixes, nextRecipe: nextRecipe), for: key
        )
    }

    func extend(mixID: String, appState: AppState, scope: LibraryScope) {
        guard let position = mixes.firstIndex(where: { $0.id == mixID }),
              mixes[position].isExhausted != true,
              extendTask == nil
        else { return }

        extendTask = Task { [weak self] in
            await self?.runExtension(of: mixID, appState: appState, scope: scope)
            self?.extendTask = nil
        }
    }

    private func runExtension(of mixID: String, appState: AppState, scope: LibraryScope) async {
        guard let start = mixes.firstIndex(where: { $0.id == mixID }) else { return }
        let mix = mixes[start]
        let before = mix.songs.count
        isExtending = true
        defer { isExtending = false }

        // The generator keys on the *day*, so extending within the same day would shuffle
        // identically. Nudging the seed forward one notional day per batch gives each
        // extension its own order while keeping the whole thing reproducible.
        let seedDay = Calendar.current.date(
            byAdding: .day, value: before / Self.extensionSize, to: builtDay ?? .now
        ) ?? .now
        // Not Heavy Rotation: it is the songs actually played, and padding it out with
        // radio is how it came to be full of things never listened to. It ends when the
        // played songs do.
        let seeds = mix.id == "heavy" ? [] : Array(mix.songs.suffix(8).shuffled().prefix(3))
        let seedIDs = Set(seeds.map(\.id))

        async let fromRecipe = recipeExtension(
            mix: mix, appState: appState, scope: scope, day: seedDay
        )
        async let fromRadio = radioExtension(seeds: seeds, appState: appState, scope: scope)

        var addition = await fromRecipe
        let radio = await fromRadio

        if addition.count < Self.extensionSize, !radio.isEmpty {
            var generator = MixEngine.DayRandom(day: seedDay, salt: UInt64(before))
            addition += MixEngine.pickRadio(
                radio.filter { !seedIDs.contains($0.id) },
                affinity: context?.affinity ?? [:],
                limit: Self.extensionSize - addition.count,
                perArtist: 3,
                excluding: used.union(addition.map(\.id)),
                usedIdentities: identities.union(addition.map(MixEngine.identity)).union(appState.skips.avoided()),
                using: &generator
            )
        }

        // Found again by id after the waits above, not kept as a place: the shelf may have
        // been rebuilt meanwhile -- a new day, another folder -- and that place then held
        // another mix, which got these tracks, or nothing at all, and writing there crashed.
        guard let position = mixes.firstIndex(where: { $0.id == mixID }) else { return }

        guard !addition.isEmpty else {
            mixes[position].isExhausted = true
            await Diagnostics.shared.record("mixes", "“\(mix.title)” had nothing more to add")
            return
        }

        record(addition)
        mixes[position].songs += addition
        let grown = mixes[position]
        onExtended?(grown, addition)
        await Diagnostics.shared.record(
            "mixes", "“\(mix.title)” grew from \(before) to \(grown.songs.count)"
        )
        await persist(appState: appState, scope: scope)
    }

    private func recipeExtension(
        mix: Mix,
        appState: AppState,
        scope: LibraryScope,
        day: Date
    ) async -> [Song] {
        guard let index = mix.recipeIndex, let context else { return [] }
        let built = await build(
            Self.recipe(at: index), index: index, appState: appState,
            context: context, scope: scope, day: day
        )
        return built?.songs ?? []
    }

    private func radioExtension(
        seeds: [Song],
        appState: AppState,
        scope: LibraryScope
    ) async -> [Song] {
        guard let first = seeds.first else { return [] }
        if let sonic = await appState.sonic.radio(seeds: seeds.map(\.id), limit: 150, inBackground: true) {
            return await appState.radio.keeping(sonic, in: scope)
        }
        return await appState.radio.mix(seed: first, scope: scope, size: 80)
    }

    private func persist(appState: AppState, scope: LibraryScope) async {
        guard let day = builtDay else { return }
        await appState.cache.store(
            Stored(day: day, scope: scope.cacheKey, mixes: mixes, nextRecipe: nextRecipe),
            for: Self.cacheKey(scope.cacheKey)
        )
    }

    private enum Recipe {
        case heavy
        case deepCuts
        case newToYou
        case fresh
        case genre(Int)
        case artistRadio(Int)
        case decade(Int)
        case unheardGenre(Int)
    }

    private static func recipe(at index: Int) -> Recipe {
        switch index {
        case 0: return .heavy
        case 1: return .genre(0)
        case 2: return .deepCuts
        case 3: return .newToYou
        case 4: return .genre(1)
        case 5: return .fresh
        default:
            let step = index - 6
            let round = step / 4
            switch step % 4 {
            case 0: return .artistRadio(round)
            case 1: return .genre(2 + round)
            case 2: return .decade(round)
            default: return .unheardGenre(round)
            }
        }
    }

    private func build(
        _ recipe: Recipe,
        index: Int,
        appState: AppState,
        context: Context,
        scope: LibraryScope,
        day: Date
    ) async -> Mix? {
        let identities = identities.union(appState.skips.avoided())
        switch recipe {
        case .heavy:
            if context.played.count >= Self.playedForHeavy {
                return await heavyRotation(
                    appState: appState, played: context.played, scope: scope, day: day,
                    used: used, identities: identities
                )
            }
            return await chartRotation(
                appState: appState, artists: context.artists, recent: context.recent,
                candidates: context.artistCandidates, day: day,
                used: used, identities: identities
            )

        case .deepCuts:
            return await deepCuts(
                appState: appState, artists: context.artists, scope: scope, day: day,
                used: used, identities: identities
            )

        case .newToYou:
            return await newToYou(
                appState: appState, samples: context.samples, scope: scope, day: day,
                used: used, identities: identities
            )

        case .fresh:
            return await freshAdditions(
                appState: appState, scope: scope, day: day,
                used: used, identities: identities
            )

        case let .genre(position):
            guard context.genres.indices.contains(position) else { return nil }
            return await genreMix(
                appState: appState, genre: context.genres[position], index: index,
                unplayedOnly: false, scope: scope, day: day,
                used: used, identities: identities
            )

        case let .unheardGenre(position):
            guard context.genres.indices.contains(position) else { return nil }
            return await genreMix(
                appState: appState, genre: context.genres[position], index: index,
                unplayedOnly: true, scope: scope, day: day,
                used: used, identities: identities
            )

        case let .artistRadio(position):
            guard context.artists.indices.contains(position) else { return nil }
            return await artistRadio(
                appState: appState, artist: context.artists[position], index: index,
                context: context, scope: scope, day: day, used: used, identities: identities
            )

        case let .decade(position):
            let decades = [2020, 2010, 2000, 1990, 1980, 1970, 1960]
            guard decades.indices.contains(position) else { return nil }
            return await decadeMix(
                appState: appState, decade: decades[position], index: index,
                scope: scope, day: day, used: used, identities: identities
            )
        }
    }

    private func ensureContext(appState: AppState, scope: LibraryScope, generation: Int) async -> Context? {
        if let context { return context }

        let samples = await samples(appState: appState)
        guard !samples.isEmpty else {
            await Diagnostics.shared.record(
                "mixes", "no history and no server play counts — nothing to build from"
            )
            return nil
        }
        await Diagnostics.shared.record(
            "mixes",
            "\(samples.count) samples (\(appState.history.plays.count) local plays), from \(scope.logName)"
        )

        // Off the main actor: every sample through the calendar, up to 20,000 of them, and
        // this runs as Home first appears after launch.
        let (artists, recent) = await Task.detached(priority: .userInitiated) {
            (
                MixEngine.ranked(MixEngine.artistScores(samples), limit: 16),
                MixEngine.songIDs(samples, playedWithin: 7)
            )
        }.value
        let candidates = await artistCandidates(
            appState: appState, artists: Array(artists.prefix(8)), scope: scope
        )
        let genres = await topGenres(
            appState: appState, samples: samples, candidates: candidates,
            scope: scope, limit: 16
        )
        let played = await appState.rankPlays()
        let affinity = MixEngine.affinity(samples: samples, played: played, skipped: appState.skips.penalties())

        let built = Context(
            samples: samples,
            artists: artists,
            genres: genres,
            recent: recent,
            artistCandidates: candidates,
            played: played,
            affinity: affinity
        )
        // Kept only for the mixes it was worked out for: from a stopped build, it is the
        // other library's, or made of cancelled requests.
        guard self.generation == generation, !Task.isCancelled else { return nil }
        context = built
        return built
    }

    private func record(_ songs: [Song]) {
        for song in songs {
            used.insert(song.id)
            identities.insert(MixEngine.identity(song))
        }
    }
}
