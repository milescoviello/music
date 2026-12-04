import Foundation

/// Downloads to the rescue (docs/CONNECT.md): with the music server out of reach, a song this
/// device hasn't got is played from another of the account's devices that has it downloaded,
/// over the local network or Tailscale (`GET /v1/media/<token>/<song id>`).
///
/// Which device has what comes from each one's `GET /v1/media/index`, asked when the server
/// goes quiet and every five minutes while it stays so. The player asks `url(for:)`
/// synchronously on every track; a song nobody is known to have is simply not offered.
@MainActor
final class PeerMedia {
    static let shared = PeerMedia()

    weak var players: RemotePlayers?
    private var holders: [String: [String]] = [:]          // song id -> device ids
    private var bases: [String: URL] = [:]                 // device id -> where it answered
    private var refreshedAt: Date?
    private var refreshing: Task<Void, Never>?

    private init() {}

    /// Where to stream `song` from another device, if one is known to have it.
    func url(for song: Song) -> URL? {
        if refreshedAt.map({ Date.now.timeIntervalSince($0) > 300 }) ?? true { refresh() }
        guard let players, let holder = holders[song.id]?.first(where: { bases[$0] != nil }),
              let computer = players.paired.first(where: { $0.id == holder }),
              let base = bases[holder], let token = players.token(for: computer, at: base)
        else { return nil }
        let suffix = song.suffix.map { ".\($0)" } ?? ""
        return base.appendingPathComponent("v1/media/\(token)/\(song.id)\(suffix)")
    }

    /// Asks every device what it has downloaded. Called when the server goes quiet.
    func refresh() {
        guard refreshing == nil, let players else { return }
        refreshing = Task { [weak self] in
            var holders: [String: [String]] = [:]
            var bases: [String: URL] = [:]
            for computer in players.paired {
                guard let reply = await players.ask(computer, "v1/media/index", as: RemoteMediaIndex.self, within: 3),
                      !ServerLink.shared.isRelay(reply.base)
                else { continue }
                bases[computer.id] = reply.base
                for id in reply.answer.ids { holders[id, default: []].append(computer.id) }
            }
            guard let self else { return }
            self.holders = holders
            self.bases = bases
            self.refreshedAt = .now
            self.refreshing = nil
            let songs = holders.count
            await Diagnostics.shared.record("peers", "downloads on other devices: \(songs) songs on \(bases.count) devices")
        }
    }
}
