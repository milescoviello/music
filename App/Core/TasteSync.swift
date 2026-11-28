import Foundation

/// The phone and the desktop learning together: each device's plays and skips, shared
/// through the sonic service on the server.
///
/// Every device kept its own play log and its own skips, and the mixes, radio, shuffle
/// and stats read only those, so a song skipped twice on the desktop was still served on
/// the phone. Now each device sends what it recorded and takes in what the others did.
/// Records keep their own ids, so the same one arriving twice is recognised, and sending
/// looks from a day before the last send, so nothing is missed at the edges -- a play is
/// stamped with when it started, which can be before a send it is recorded after. Of
/// those, only the ones the server does not have yet go: every record sent or taken in is
/// remembered by id for as long as the look-back can reach it. Before, the whole last day
/// went again on every foreground ("sent 71 plays and 15 skips" each time), the other
/// devices' plays included, sent back to the server they came from.
@MainActor
final class TasteSync {
    private enum Key {
        static let device = "taste.device"
        static let seq = "taste.seq"
        static let pushed = "taste.pushedThrough"
        /// Ids the server has, sent or taken in, to when each happened (seconds since 1970).
        static let known = "taste.knownIDs"
        /// How far into the music server's own play log this install has read.
        static let serverRow = "taste.serverLogRow"
        /// The last `readAgainVersion` this install read both logs again from the start for.
        static let readAgain = "taste.readAgainVersion"
    }

    /// Raised when every install should read the other devices' plays and the server's log
    /// again from the start, once. 1: the copy here held at most 20,000 plays until 11-27, and
    /// a build from before then that took in an imported history dropped its oldest plays to
    /// fit. Both cursors were past them by then, so nothing brought them back, not even the
    /// build with room for them. `merge` keeps every play once, so reading again only fills gaps.
    private static let readAgainVersion = 1

    /// This install's own name on the server.
    let device: String
    private weak var appState: AppState?
    private var isSyncing = false
    private var timer: Task<Void, Never>?

    init() {
        let defaults = UserDefaults.standard
        if let saved = defaults.string(forKey: Key.device) {
            device = saved
        } else {
            device = UUID().uuidString
            defaults.set(device, forKey: Key.device)
        }
    }

    func attach(_ appState: AppState) {
        self.appState = appState
        // Besides launch and coming back: a desktop app stays open for days.
        timer = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15 * 60 * 1_000_000_000)
                await self?.sync()
            }
        }
    }

    /// After the history was cleared: the server's own play log is read again from its
    /// first row at the next sync, so clearing loses only the plays the server never got,
    /// and the statistics stay all time.
    func readServerLogAgain() {
        UserDefaults.standard.removeObject(forKey: Key.serverRow)
    }

    func sync() async {
        guard let appState, !isSyncing, appState.reachability.network != .offline else { return }
        isSyncing = true
        defer { isSyncing = false }
        await appState.history.loaded()
        let client = SonicClient(configuration: appState.sonic.configuration)
        let defaults = UserDefaults.standard

        // Out: what this device recorded since a day before the last send, less what the
        // server already has.
        let started = Date.now
        let since = (defaults.object(forKey: Key.pushed) as? Date)?.addingTimeInterval(-86_400) ?? .distantPast
        // Values through NSNumber as well: Linux's defaults hand numbers back that way.
        var known = (defaults.dictionary(forKey: Key.known) ?? [:]).compactMapValues {
            ($0 as? Double) ?? ($0 as? NSNumber)?.doubleValue
        }
        let plays = appState.history.plays.filter { $0.at >= since }.map(Self.event).filter { known[$0.id] == nil }
        let skips = appState.skips.skips.filter { $0.at >= since }.map(Self.event).filter { known[$0.id] == nil }
        let outgoing = plays + skips
        do {
            for start in stride(from: 0, to: outgoing.count, by: 2_000) {
                try await client.pushTaste(device: device, events: Array(outgoing[start..<min(start + 2_000, outgoing.count)]))
            }
            defaults.set(started, forKey: Key.pushed)
            for event in outgoing { known[event.id] = event.at }
        } catch {
            await Diagnostics.shared.record("taste", "could not send \(outgoing.count): \(Diagnostics.describe(error))")
            return
        }

        // In: the other devices', a page at a time.
        let readsAgain = defaults.integer(forKey: Key.readAgain) < Self.readAgainVersion
        if readsAgain { readServerLogAgain() }
        var seq = readsAgain ? 0 : defaults.integer(forKey: Key.seq)
        var newPlays: [ListeningHistory.Play] = []
        var newSkips: [SkipMemory.Skip] = []
        do {
            while true {
                let page = try await client.pullTaste(device: device, since: seq)
                for event in page.events {
                    known[event.id] = event.at
                    switch event.kind {
                    case "play": if let play = Self.play(event) { newPlays.append(play) }
                    case "skip": if let skip = Self.skip(event) { newSkips.append(skip) }
                    default: break
                    }
                }
                let advanced = page.seq > seq
                seq = page.seq
                if page.events.isEmpty || !advanced { break }
            }
        } catch {
            await Diagnostics.shared.record("taste", "could not read the other devices': \(Diagnostics.describe(error))")
        }
        let addedPlays = appState.history.merge(newPlays)
        let addedSkips = appState.skips.merge(newSkips)
        let fromServer = await takeInServerLog(client, user: appState.credentials?.username ?? "", into: appState.history)
        await checkAgainstServer(client, user: appState.credentials?.username ?? "", history: appState.history)
        defaults.set(seq, forKey: Key.seq)
        // Set with the cursor, not before: a launch that ends first reads again next time.
        if readsAgain {
            defaults.set(Self.readAgainVersion, forKey: Key.readAgain)
            await Diagnostics.shared.record("taste", "read every device's plays and the server's log again from the start")
        }
        // Only as far back as the next send can look: a day before this one, and a day of
        // slack for a clock that moved.
        let horizon = started.addingTimeInterval(-2 * 86_400).timeIntervalSince1970
        defaults.set(known.filter { $0.value >= horizon }, forKey: Key.known)
        if !outgoing.isEmpty || addedPlays + addedSkips + fromServer > 0 {
            await Diagnostics.shared.record(
                "taste", "sent \(plays.count) plays and \(skips.count) skips; took in \(addedPlays) plays and \(addedSkips) skips from other devices"
                    + (fromServer > 0 ? ", and \(fromServer) plays from the server's own log" : "")
            )
        }
    }

    private var checkedAgainstServer = false

    /// Once a launch, the copy of the history held here against the server's own count of its log,
    /// both said in the log -- so a report says at once whether an all-time figure is short because the
    /// copy is, or because that is all the server has. A copy short by more than a little reads the
    /// server's log again from its first row: `merge` keeps every play once, so that only fills gaps.
    private func checkAgainstServer(_ client: SonicClient, user: String, history: ListeningHistory) async {
        guard !checkedAgainstServer else { return }
        let server: SonicClient.ServerPlaysSummary?
        do {
            server = try await client.serverPlaysSummary(user: user)
        } catch {
            await Diagnostics.shared.record("history", "could not count the server's play log: \(Diagnostics.describe(error))")
            return
        }
        guard let server else { return }
        checkedAgainstServer = true
        func day(_ date: Date?) -> String { date.map { $0.formatted(date: .abbreviated, time: .omitted) } ?? "none" }
        let plays = history.plays
        let seconds = plays.reduce(0) { $0 + $1.duration }
        let unmeasured = plays.reduce(0) { $0 + ($1.duration > 0 ? 0 : 1) }
        await Diagnostics.shared.record(
            "history",
            "here: \(plays.count) plays, \(seconds / 3600) h (\(seconds / 60) min), since \(day(plays.first?.at)), "
                + "\(unmeasured) with no length; the server's log: \(server.plays) plays, \(server.seconds / 3600) h, "
                + "since \(day(server.first.map(Date.init(timeIntervalSince1970:)))), read here to row "
                + "\(UserDefaults.standard.integer(forKey: Key.serverRow)) of \(server.lastRow)"
        )
        guard plays.count + 25 < server.plays * 98 / 100 else { return }
        readServerLogAgain()
        let added = await takeInServerLog(client, user: user, into: history)
        await Diagnostics.shared.record(
            "history",
            "\(server.plays - plays.count) plays short of the server's log: read it again from the start, \(added) added"
        )
    }

    /// The music server's own play log, read through sonic: what other players (desktop
    /// Feishin, the web page) and the Plex import recorded, back to the first play. A play
    /// this app recorded is in it too, scrobbled with the same start time; `merge` keeps
    /// that one once.
    private func takeInServerLog(_ client: SonicClient, user: String, into history: ListeningHistory) async -> Int {
        let defaults = UserDefaults.standard
        var after = defaults.integer(forKey: Key.serverRow)
        var incoming: [ListeningHistory.Play] = []
        do {
            while let page = try await client.serverPlays(after: after, user: user) {
                incoming += page.plays.compactMap(Self.play)
                guard page.after > after else { break }
                after = page.after
                if !page.more { break }
            }
        } catch {
            await Diagnostics.shared.record("taste", "could not read the server's play log: \(Diagnostics.describe(error))")
        }
        let added = history.merge(incoming)
        defaults.set(after, forKey: Key.serverRow)
        return added
    }

    // MARK: - Records to events and back

    private static func event(_ play: ListeningHistory.Play) -> SonicClient.TasteEvent {
        SonicClient.TasteEvent(
            id: play.id.uuidString, kind: "play", at: play.at.timeIntervalSince1970,
            songID: play.songID, title: play.title, artist: play.artist, album: play.album,
            genre: play.genre, duration: play.duration, position: nil,
            albumID: play.albumID, artistID: play.artistID, coverArt: play.coverArt
        )
    }

    private static func event(_ skip: SkipMemory.Skip) -> SonicClient.TasteEvent {
        SonicClient.TasteEvent(
            id: skip.id.uuidString, kind: "skip", at: skip.at.timeIntervalSince1970,
            songID: skip.songID, title: skip.title, artist: skip.artist, position: skip.position
        )
    }

    private static func play(_ event: SonicClient.TasteEvent) -> ListeningHistory.Play? {
        guard let id = UUID(uuidString: event.id) else { return nil }
        var play = ListeningHistory.Play(
            songID: event.songID, title: event.title, artist: event.artist,
            album: event.album ?? "Unknown Album", genre: event.genre, duration: event.duration ?? 0,
            at: Date(timeIntervalSince1970: event.at),
            albumID: event.albumID, artistID: event.artistID, coverArt: event.coverArt
        )
        play.id = id
        return play
    }

    private static func play(_ entry: SonicClient.ServerPlay) -> ListeningHistory.Play? {
        guard let id = UUID(uuidString: entry.id) else { return nil }
        var play = ListeningHistory.Play(
            songID: entry.songID, title: entry.title, artist: entry.artist, album: entry.album,
            genre: MainGenre.pick(entry.genres), duration: entry.duration,
            at: Date(timeIntervalSince1970: entry.at),
            albumID: entry.albumID, artistID: entry.artistID, coverArt: entry.coverArt
        )
        play.id = id
        return play
    }

    private static func skip(_ event: SonicClient.TasteEvent) -> SkipMemory.Skip? {
        guard let id = UUID(uuidString: event.id) else { return nil }
        return SkipMemory.Skip(
            id: id, songID: event.songID, title: event.title, artist: event.artist,
            at: Date(timeIntervalSince1970: event.at), position: event.position ?? 0
        )
    }
}
