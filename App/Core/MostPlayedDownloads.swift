import Foundation
import Observation
#if canImport(UIKit)
import UIKit
#endif

/// Over a slow connection a lossless song takes a minute or two, and a quarter of an hour of a
/// dropping one left ten songs in a row to stream as they came up.
@MainActor
@Observable
final class MostPlayedDownloads {
    static let groupID = "most-played"
    static let groupName = "Most Played"
    static let choices = [0, 100, 300, 500, 1_000]

    private enum Key {
        static let count = "downloads.mostPlayed.count"
        static let wanted = "downloads.mostPlayed.wanted"
        static let refreshed = "downloads.mostPlayed.refreshed"
        static let forCount = "downloads.mostPlayed.forCount"
    }

    /// Queued at a time: enough to keep a charger busy, few enough that a song started
    /// meanwhile is not waiting behind an hour of them.
    private static let batch = 8
    private static let keepFree: Int64 = 8 << 30

    var count: Int {
        didSet {
            guard count != oldValue else { return }
            UserDefaults.standard.set(count, forKey: Key.count)
            SettingsLog.changed("Keep most played downloaded", from: Self.label(oldValue), to: Self.label(count))
            Task { await refresh(force: true) }
        }
    }

    private(set) var wanted: [String]

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var isRefreshing = false
    @ObservationIgnored private var missing: [String] = []
    @ObservationIgnored private var lastHold: String?
    @ObservationIgnored private var observers: [NSObjectProtocol] = []
    @ObservationIgnored private var timer: Task<Void, Never>?

    init() {
        let defaults = UserDefaults.standard
        count = defaults.object(forKey: Key.count) as? Int ?? 300
        wanted = defaults.stringArray(forKey: Key.wanted) ?? []
    }

    static func label(_ count: Int) -> String {
        count == 0 ? "off" : "\(count) songs"
    }

    func attach(_ appState: AppState) {
        self.appState = appState
        #if canImport(UIKit)
        UIDevice.current.isBatteryMonitoringEnabled = true
        observers.append(NotificationCenter.default.addObserver(
            forName: UIDevice.batteryStateDidChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { _ = self?.advance() }
        })
        #else
        // No notification for the charger here: a look every few minutes is plenty.
        timer = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 300 * 1_000_000_000)
                self?.advance()
            }
        }
        #endif
    }

    var downloadedCount: Int {
        guard let catalog = appState?.downloads.catalog else { return 0 }
        return wanted.filter { catalog.entries[$0] != nil }.count
    }

    var downloadedBytes: Int64 {
        guard let catalog = appState?.downloads.catalog else { return 0 }
        return catalog.entries.values.filter { $0.isMember(of: Self.groupID) }.reduce(0) { $0 + $1.byteCount }
    }

    func refresh(force: Bool = false) async {
        guard let appState, !isRefreshing else { return }
        if count == 0 {
            wanted = []
            missing = []
            UserDefaults.standard.removeObject(forKey: Key.wanted)
            if appState.downloads.hasDownload(group: Self.groupID) {
                appState.downloads.removeGroup(Self.groupID)
                await note("off: removing its songs")
            }
            return
        }
        let last = UserDefaults.standard.object(forKey: Key.refreshed) as? Date
        // Today's list stands only for the size it was made for: one changed anywhere but
        // the picker (another build, a settings file) kept the old list of 300.
        let madeFor = UserDefaults.standard.integer(forKey: Key.forCount)
        if !force, let last, Calendar.current.isDateInToday(last), !wanted.isEmpty, madeFor == count {
            reconcile()
            return
        }

        isRefreshing = true
        defer { isRefreshing = false }
        await appState.downloads.catalogLoaded()
        let ranked = await appState.rankPlays()
        // Offline, or the server not answering: what is here stays, and nothing is removed.
        guard !ranked.isEmpty else { return }
        let avoided = appState.skips.avoided()
        wanted = Array(ranked.lazy.filter { !avoided.contains($0.identity) }.compactMap(\.ids.first).prefix(count))
        UserDefaults.standard.set(wanted, forKey: Key.wanted)
        UserDefaults.standard.set(Date.now, forKey: Key.refreshed)
        UserDefaults.standard.set(count, forKey: Key.forCount)
        await note("wants the top \(wanted.count) of \(ranked.count) played songs")
        reconcile()
    }

    private func reconcile() {
        guard let appState else { return }
        let downloads = appState.downloads
        let members = Set(downloads.catalog.songIDs(downloadedAs: Self.groupID))
        let target = Set(wanted)

        let leaving = members.subtracting(target)
        if !leaving.isEmpty {
            downloads.removeGroup(Self.groupID, songIDs: leaving)
            Task { await note("\(leaving.count) fell out of the top, removed unless another download has them") }
        }

        let present = wanted
            .filter { !members.contains($0) && downloads.status(for: $0) != .none }
            .compactMap { downloads.catalog.entries[$0]?.song ?? downloads.catalog.pending[$0]?.song }
        if !present.isEmpty {
            downloads.download(present, groupID: Self.groupID, groupName: Self.groupName)
        }

        missing = wanted.filter { downloads.status(for: $0) == .none }
        advance()
    }

    @discardableResult
    func advance() -> Task<Void, Never>? {
        guard let appState, count > 0 else { return nil }
        let downloads = appState.downloads
        missing.removeAll { downloads.status(for: $0) != .none }
        guard !missing.isEmpty else { hold(nil); return nil }

        let inFlight = downloads.catalog.pending.values.filter { $0.isMember(of: Self.groupID) }.count
        guard inFlight < Self.batch / 2 else { return nil }
        guard PowerSource.isCharging else { hold("waiting for a charger"); return nil }
        guard !appState.player.isStreaming, appState.streamCache.fetchingSongID == nil else {
            hold("waiting while music streams")
            return nil
        }
        let free = Paths.availableBytes
        guard free == 0 || free > Self.keepFree else { hold("stopped: less than 8 GB free"); return nil }
        guard appState.reachability.network != .offline else { hold("waiting for a network"); return nil }

        hold(nil)
        let next = Array(missing.prefix(Self.batch - inFlight))
        missing.removeFirst(next.count)
        let left = missing.count
        return Task { [weak self] in
            guard let songs = try? await appState.client.songs(ids: next) else {
                self?.missing.insert(contentsOf: next, at: 0)
                return
            }
            guard let self, !songs.isEmpty, count > 0 else { return }
            appState.downloads.download(songs, groupID: Self.groupID, groupName: Self.groupName)
            await note("queued \(songs.count), \(left) more to fetch")
        }
    }

    private func hold(_ reason: String?) {
        guard reason != lastHold else { return }
        lastHold = reason
        if let reason {
            let left = missing.count
            Task { await note("\(left) to fetch, \(reason)") }
        }
    }

    private func note(_ line: String) async {
        await Diagnostics.shared.record("most played", line)
    }
}

extension AppState {
    func rankPlays() async -> [MixEngine.Played] {
        async let most = native.mostPlayed(limit: 500)
        async let recent = native.recentlyPlayed(limit: 500)
        let counted = ((try? await most) ?? []) + ((try? await recent) ?? [])
        guard !counted.isEmpty else { return [] }
        await history.loaded()
        let local = history.plays.map {
            MixEngine.Sample(songID: $0.songID, artist: $0.artist, genre: $0.genre, at: $0.at)
        }
        let skipped = skips.penalties()
        let ranked = await Task.detached(priority: .userInitiated) {
            MixEngine.heavyRotation(
                counted: counted.map {
                    MixEngine.Counted(
                        id: $0.id, title: $0.title, artist: $0.artist,
                        plays: $0.allTimePlays, lastPlayed: $0.playDate
                    )
                },
                plays: local,
                skipped: skipped
            )
        }.value
        await Diagnostics.shared.record(
            "mixes", "played: \(counted.count) counted copies, \(ranked.count) songs ranked"
        )
        return ranked
    }
}

@MainActor
enum PowerSource {
    static var isCharging: Bool {
        #if canImport(UIKit)
        let state = UIDevice.current.batteryState
        return state == .charging || state == .full
        #else
        // Any mains supply online. A machine with no battery at all is always on power.
        let base = "/sys/class/power_supply"
        guard let names = try? FileManager.default.contentsOfDirectory(atPath: base) else { return true }
        var sawMains = false
        for name in names {
            func read(_ file: String) -> String? {
                (try? String(contentsOfFile: "\(base)/\(name)/\(file)", encoding: .utf8))?
                    .trimmingCharacters(in: .whitespacesAndNewlines)
            }
            guard read("type") == "Mains" else { continue }
            sawMains = true
            if read("online") == "1" { return true }
        }
        return !sawMains
        #endif
    }
}
