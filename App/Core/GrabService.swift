import Foundation
import Observation

/// Music asked for from the app (`GrabClient`): sent, watched until it is in the library or
/// has failed, and picked a copy for when that was wanted.
///
/// Watched closely -- every few seconds -- while the Requests screen or a copy picker is
/// open; while anything is still under way, every half minute at first and less often the
/// longer nothing changes (`GrabWatchPace`); not at all otherwise, and never while the app
/// is in the background, where nothing shows what a look finds.
@MainActor
@Observable
final class GrabService {
    private static let libraryKey = "grab.lastLibrary"

    /// The server can take requests: sonic answers, and relays to music-grab.
    private(set) var isAvailable = false
    private(set) var requests: [SonicClient.GrabRequest] = []
    /// What has just landed, for a moment's notice on screen.
    private(set) var landed: SonicClient.GrabRequest?
    /// slskd, its downloads and the imports (`SlskdMonitor`): read every few seconds while
    /// a screen showing it is open, and not at all otherwise.
    private(set) var monitor: SonicClient.SlskdMonitor?
    /// The last look at it failed: the request service or sonic didn't answer.
    private(set) var monitorFailed = false

    /// What a menu asked to get, and which screen shows the Add sheet for it: the one on
    /// top, as with Add to Playlist (`PlaylistStore.picking`).
    struct Adding: Identifiable, Equatable {
        let item: AddMusicItem
        let host: String

        var id: String { item.id }
    }

    var adding: Adding?

    /// The library chosen last in the Add sheet, which it starts on next time.
    var lastLibrary: SonicClient.Library {
        didSet { UserDefaults.standard.set(lastLibrary.rawValue, forKey: Self.libraryKey) }
    }

    /// Asked for and not finished: under way, or waiting for a copy to be picked.
    var openCount: Int { requests.filter { $0.state.isActive || $0.state == .choosing }.count }

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var watcher: Task<Void, Never>?
    @ObservationIgnored private var closeWatchers = 0
    @ObservationIgnored private var monitorWatchers = 0
    @ObservationIgnored private var monitorTask: Task<Void, Never>?
    @ObservationIgnored private var lastCheck: Date?
    @ObservationIgnored private var pace = SonicClient.GrabWatchPace()
    /// On screen (the phone in front, the desktop window shown): the only time anything is watched.
    @ObservationIgnored private var isInFront = true
    /// Which watch and monitor loops are current, so one cancelled while asleep cannot clear
    /// the one that replaced it as it ends.
    @ObservationIgnored private var watchGeneration = 0
    @ObservationIgnored private var monitorGeneration = 0
    /// Requests already known to be over, so a landing is noticed once.
    @ObservationIgnored private var over: Set<String> = []

    init() {
        lastLibrary = UserDefaults.standard.string(forKey: Self.libraryKey)
            .flatMap(SonicClient.Library.init(rawValue:)) ?? .music
    }

    func configure(appState: AppState) {
        self.appState = appState
    }

    private var client: SonicClient {
        SonicClient(configuration: appState?.sonic.configuration ?? .unconfigured)
    }

    /// At most once a minute unless forced, on launch and foreground like sonic's status; a
    /// failed check is tried again after ten seconds, as launch can come before the network.
    func refreshAvailability(force: Bool = false) async {
        if !force, let lastCheck, Date.now.timeIntervalSince(lastCheck) < (isAvailable ? 60 : 10) { return }
        lastCheck = .now
        isAvailable = await client.grabAvailable()
        if isAvailable { await refresh() }
    }

    func refresh() async {
        guard let fresh = try? await client.grabRequests() else { return }
        pace.looked(changed: fresh != requests)
        let firstLook = requests.isEmpty && over.isEmpty
        for request in fresh where !request.state.isActive && request.state != .choosing {
            guard over.insert(request.id).inserted, !firstLook else { continue }
            await note(request)
        }
        requests = fresh
        keepWatching()
    }

    /// One request with every copy found, for the picker.
    func details(_ id: String) async -> SonicClient.GrabRequest? {
        let found = try? await client.grabRequest(id)
        if let found { replace(found) }
        return found
    }

    @discardableResult
    func ask(_ ask: SonicClient.GrabAsk) async throws -> SonicClient.GrabRequest {
        let request = try await client.ask(ask)
        if ask.replace == nil { lastLibrary = ask.library }
        requests.insert(request, at: 0)
        pace = SonicClient.GrabWatchPace()
        await Diagnostics.shared.record("requests", "asked for the \(ask.kind.rawValue) “\(ask.title)” by \(ask.artist)"
            + (ask.albumToo ? ", then its album" : "") + (ask.replace != nil ? ", lossless in place" : "")
            + " into \(ask.library == .music ? "Music" : "My Music")" + (ask.choose ? ", to pick the copy" : ""))
        keepWatching()
        return request
    }

    @discardableResult
    func choose(_ request: SonicClient.GrabRequest, target: String, copy: Int) async throws -> SonicClient.GrabRequest {
        let fresh = try await client.choose(request: request.id, target: target, copy: copy)
        replace(fresh)
        pace = SonicClient.GrabWatchPace()
        keepWatching()
        return fresh
    }

    func retry(_ request: SonicClient.GrabRequest) async throws {
        replace(try await client.retry(request: request.id))
        over.remove(request.id)
        pace = SonicClient.GrabWatchPace()
        keepWatching()
    }

    func cancel(_ request: SonicClient.GrabRequest) async throws {
        replace(try await client.cancel(request: request.id))
        over.insert(request.id)
    }

    func dismissLanded() {
        landed = nil
    }

    /// The Requests screen and the copy picker watch closely while they are open.
    func beginWatchingClosely() {
        closeWatchers += 1
        keepWatching()
    }

    func endWatchingClosely() {
        closeWatchers = max(0, closeWatchers - 1)
    }

    /// The Soulseek monitor and the summary on Requests watch slskd while they are open.
    func beginMonitoring() {
        monitorWatchers += 1
        keepMonitoring()
    }

    private func keepMonitoring() {
        guard monitorTask == nil, isInFront, monitorWatchers > 0 else { return }
        monitorGeneration += 1
        let generation = monitorGeneration
        monitorTask = Task { [weak self] in
            while let self, self.isInFront, self.monitorWatchers > 0, !Task.isCancelled {
                await self.refreshMonitor()
                try? await Task.sleep(for: .seconds(4))
            }
            if self?.monitorGeneration == generation { self?.monitorTask = nil }
        }
    }

    /// The phone going to the background or coming back, the desktop window hidden or shown.
    /// A screen of requests left open stays open in the background, and its few-second looks
    /// went on under a locked screen; now every look stops there and starts again on return,
    /// where `AppState.cameBack` looks once at once.
    func setInFront(_ front: Bool) {
        guard front != isInFront else { return }
        isInFront = front
        if front {
            keepWatching()
            keepMonitoring()
        } else {
            watcher?.cancel()
            watcher = nil
            monitorTask?.cancel()
            monitorTask = nil
        }
    }

    func endMonitoring() {
        monitorWatchers = max(0, monitorWatchers - 1)
    }

    func refreshMonitor() async {
        let fresh: SonicClient.SlskdMonitor?
        do {
            fresh = try await client.slskdMonitor()
        } catch {
            fresh = nil
        }
        if monitorFailed != (fresh == nil) {
            monitorFailed = fresh == nil
            await Diagnostics.shared.record("requests", fresh == nil
                ? "the Soulseek monitor got no answer from the request service"
                : "the Soulseek monitor is answering again")
        }
        // Only a change redraws: the same answer every four seconds would redraw the
        // whole list each time.
        if let fresh, fresh != monitor { monitor = fresh }
    }

    private func replace(_ request: SonicClient.GrabRequest) {
        if let index = requests.firstIndex(where: { $0.id == request.id }) {
            requests[index] = request
        } else {
            requests.insert(request, at: 0)
        }
    }

    private func note(_ request: SonicClient.GrabRequest) async {
        let name = "“\(request.title ?? "")” by \(request.artist ?? "")"
        switch request.state {
        case .done:
            landed = request
            await Diagnostics.shared.record("requests", "\(name): \(request.detail.lowercased())")
        case .failed:
            await Diagnostics.shared.record("requests", "\(name): \(request.detail.lowercased())")
        default:
            break
        }
    }

    private func keepWatching() {
        let busy = requests.contains { $0.state.isActive }
        guard watcher == nil, isInFront, busy || closeWatchers > 0 else { return }
        watchGeneration += 1
        let generation = watchGeneration
        watcher = Task { [weak self] in
            while let self, self.isInFront, !Task.isCancelled {
                let close = self.closeWatchers > 0
                guard close || self.requests.contains(where: { $0.state.isActive }) else { break }
                try? await Task.sleep(for: .seconds(close ? 3 : self.pace.wait))
                guard !Task.isCancelled else { break }
                await self.refresh()
            }
            if self?.watchGeneration == generation { self?.watcher = nil }
        }
    }
}
