import Foundation
import Observation

@MainActor
@Observable
final class GuestDJService {
    private enum Key {
        static let dj = "guestDJ.mode"
        static let generated = "guestDJ.generated"
        static let processed = "guestDJ.processed"
    }

    private(set) var dj: GuestDJ?
    private(set) var generated: Set<String> = []

    @ObservationIgnored private var processed: Set<String> = []
    @ObservationIgnored private var pool: [Song] = []
    @ObservationIgnored private var poolDrawn = false
    @ObservationIgnored private var isProcessing = false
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

    func setDJ(_ new: GuestDJ?) {
        guard new != dj else { return }
        let former = dj
        appState?.player.removeUpcoming(ids: generated)
        dj = new
        UserDefaults.standard.set(new?.rawValue, forKey: Key.dj)
        if former == .flow || new == .flow { flowSwitched() }
        reset()
        queueChanged()
    }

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
            guard pending.after != current.id || !GuestDJRules.awaitingPicks(pending.picks, in: player.queue) else { return }
            self.pending = nil
        }
        guard let point = GuestDJRules.insertionPoint(for: dj, in: player.queue, generated: generated, processed: processed)
        else { return }

        isProcessing = true
        defer { isProcessing = false }

        let next = player.queue.upcoming(1).first
        let picks = await pick(for: dj, current: current, next: next)

        guard self.dj == dj, player.queue.current?.id == current.id,
              GuestDJRules.insertionPoint(for: dj, in: player.queue, generated: generated, processed: processed) == point
        else { return }

        processed.insert(current.id)
        if !picks.isEmpty {
            generated.formUnion(picks.map(\.id))
            pending = (Set(picks.map(\.id)), current.id)
            player.insertPicks(picks, afterOrderIndex: point)
        }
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
            // Plexamp's: three steps at random of a short path from this track to the next, in order.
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

        case .flow:
            return []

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
        case .stretch, .gemini, .twofer, .flow:
            return nil
        }
    }

    /// A discography is a request per album.
    private func songs(byArtist id: String) async -> [Song] {
        if let known = artistSongs[id] { return known }
        let fetched = (try? await appState?.client.artistSongs(id: id)) ?? []
        artistSongs[id] = fetched
        return fetched
    }
}
