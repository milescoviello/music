import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Observation

/// The stream is retried, sooner at first and every ten seconds after that, so a computer that drops off Wi-Fi
/// for a moment comes back by itself. One silent for longer than `patience`, or one a command cannot reach, or
/// one silent while a command to it times out, is given up on (`onLost`): the phone goes back to playing itself,
/// the command with it, rather than sending every press to a computer whose app was closed or which is asleep.
@MainActor
@Observable
final class RemoteSession: RemotePlayerLink {
    enum Status: Equatable {
        case connecting, connected, reconnecting, unreachable
    }

    let computer: RemotePlayers.Computer
    private(set) var status = Status.connecting
    private(set) var hello: RemoteHello?
    private(set) var mirror = RemoteMirror()

    @ObservationIgnored var onUnauthorized: (@MainActor () -> Void)?
    @ObservationIgnored var onLost: (@MainActor (_ undelivered: RemoteCommand?) -> Void)?

    static let patience: TimeInterval = 20
    @ObservationIgnored private var lastHeard = Date.now
    @ObservationIgnored private var isLost = false

    @ObservationIgnored private let base: URL
    @ObservationIgnored private let token: String
    @ObservationIgnored private weak var player: RustPlaybackController?
    @ObservationIgnored private let connection: URLSession
    @ObservationIgnored private let streaming: URLSessionConfiguration
    @ObservationIgnored private var stream: Task<Void, Never>?
    @ObservationIgnored private var ticker: Task<Void, Never>?
    /// The last command sent; each waits for the one before, so a seek and a play arrive in the order they were
    /// made.
    @ObservationIgnored private var sending: Task<Void, Never>?
    @ObservationIgnored private var pendingVolume: Double?
    @ObservationIgnored private var sendsVolume = false
    @ObservationIgnored private var hearing: Task<Void, Never>?
    @ObservationIgnored var direct: (base: URL, token: String)?
    @ObservationIgnored private var asking: Task<Void, Never>?
    @ObservationIgnored private var askedAt = Date.distantPast

    init(computer: RemotePlayers.Computer, base: URL, token: String, player: RustPlaybackController) {
        self.computer = computer
        self.base = base
        self.token = token
        self.player = player
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = RemoteControl.silence
        #if !canImport(FoundationNetworking)
        configuration.waitsForConnectivity = false
        #endif
        connection = URLSession(configuration: configuration)
        streaming = configuration
    }

    var volume: Double { mirror.state.volume }
    var elapsedNow: Double { mirror.elapsed(at: .now) }

    func start() {
        stream?.cancel()
        stream = Task { [weak self] in await self?.follow() }
        guard ticker == nil else { return }
        ticker = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(250))
                guard let self else { return }
                if mirror.state.isPlaying {
                    player?.mirror(mirror)
                    hearWhileWatched()
                }
            }
        }
    }

    func stop() {
        isLost = true
        stream?.cancel()
        ticker?.cancel()
        hearing?.cancel()
        asking?.cancel()
        stream = nil
        ticker = nil
        connection.invalidateAndCancel()
    }

    func reconnect() {
        guard stream != nil else { return }
        start()
    }

    private func follow() async {
        var failures = 0
        while !Task.isCancelled {
            do {
                var request = URLRequest(url: base.appendingPathComponent("v1/events"))
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
                request.timeoutInterval = RemoteControl.silence
                // Its own line reader rather than `bytes(for:)`, which Linux's Foundation does not have: the
                // desktop plays to other computers too.
                let (code, lines) = try await RemoteLines.open(request, configuration: streaming)
                if code == 401 {
                    onUnauthorized?()
                    return
                }
                guard code == 200 else { throw URLError(.badServerResponse) }
                var parser = EventStream.Parser()
                for try await line in lines {
                    lastHeard = .now
                    guard let event = parser.feed(line) else { continue }
                    if status != .connected {
                        status = .connected
                        failures = 0
                    }
                    receive(event)
                }
            } catch {
                if Task.isCancelled { return }
            }
            failures += 1
            status = failures >= 3 ? .unreachable : .reconnecting
            if failures >= 3, Date.now.timeIntervalSince(lastHeard) >= Self.patience {
                lose(nil)
                return
            }
            try? await Task.sleep(for: .seconds(min(Double(failures) * 2, 10)))
        }
    }

    private func hearWhileWatched() {
        guard hearing == nil, isSoundWatched() else { return }
        hearing = Task { [weak self] in
            await self?.hear()
            self?.hearing = nil
        }
    }

    private func hear() async {
        let route = direct ?? (base, token)
        var request = URLRequest(url: route.base.appendingPathComponent("v1/sound"))
        request.setValue("Bearer \(route.token)", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = Self.patience
        do {
            let (code, lines) = try await RemoteLines.open(request, configuration: streaming)
            guard code == 200 else {
                await Diagnostics.shared.record("remote", "\(computer.name) sends no sound to draw: \(code)")
                try? await Task.sleep(for: .seconds(30))
                return
            }
            var parser = EventStream.Parser()
            for try await line in lines {
                if let event = parser.feed(line), event.name == "sound" { hearFromAfar(frame: event.data) }
                guard isSoundWatched(), !Task.isCancelled else { return }
            }
        } catch {
            try? await Task.sleep(for: .seconds(2))
        }
    }

    /// The computer says where it is only once that is more than a second from what was worked out here: near
    /// enough for a slider, too far for a picture.
    func keepExact() {
        guard asking == nil, Date.now.timeIntervalSince(askedAt) > 10 else { return }
        askedAt = .now
        asking = Task { [weak self] in
            await self?.askWhereItIs()
            self?.asking = nil
        }
    }

    private func askWhereItIs() async {
        let route = direct ?? (base, token)
        var request = URLRequest(url: route.base.appendingPathComponent("v1/now"))
        request.setValue("Bearer \(route.token)", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = 3
        let sent = Date.now
        guard let (data, _) = try? await connection.data(for: request),
              let there = (try? JSONDecoder().decode(RemoteNow.self, from: data))?.state
        else { return }
        let middle = sent.addingTimeInterval(Date.now.timeIntervalSince(sent) / 2)
        // Anything heard or pressed since the question is newer than its answer.
        guard mirror.stateReceivedAt < sent, there.isPlaying, there.position == mirror.state.position else { return }
        mirror.correct(elapsed: there.elapsed, at: middle)
        player?.mirror(mirror)
    }

    private func receive(_ event: EventStream.Event) {
        let data = Data(event.data.utf8)
        let decoder = JSONDecoder()
        switch event.name {
        case "hello":
            hello = try? decoder.decode(RemoteHello.self, from: data)
            return
        case "queue":
            guard let window = try? decoder.decode(RemoteQueue.self, from: data) else { return }
            mirror.apply(window)
        case "state":
            guard let state = try? decoder.decode(RemoteState.self, from: data) else { return }
            mirror.apply(state, at: .now)
        default:
            return
        }
        player?.mirror(mirror)
    }

    func send(_ command: RemoteCommand) {
        if status == .unreachable, Date.now.timeIntervalSince(lastHeard) >= 5 {
            lose(command)
            return
        }
        let translated = mirror.translate(command)
        mirror.anticipate(command, at: .now)
        player?.mirror(mirror)
        let previous = sending
        sending = Task { [weak self] in
            await previous?.value
            guard let self, !isLost else { return }
            let sent = Date.now
            var tries = 0
            while !isLost {
                tries += 1
                let delivery = await post(translated)
                switch Self.next(after: delivery, tries: tries, heardSinceSent: lastHeard >= sent) {
                case .done: return
                case .handBack:
                    lose(command)
                    return
                case .retry:
                    try? await Task.sleep(for: .milliseconds(700))
                }
            }
        }
    }

    enum Next: Equatable { case done, retry, handBack }

    /// One that never left (refused, no network) is tried once more after a moment, a blip not being a computer
    /// gone, then handed back. One that timed out may have arrived: if the computer has been heard from since it
    /// was sent (its stream pings while it is there), it is left to the computer; if not, nothing shows it
    /// arrived and the computer is not answering (asleep, off the network), so it is handed back rather than
    /// lost.
    static func next(after delivery: Delivery, tries: Int, heardSinceSent: Bool) -> Next {
        switch delivery {
        case .delivered: .done
        case .unreachable: tries < 2 ? .retry : .handBack
        case .unknown: heardSinceSent ? .done : .handBack
        }
    }

    private func lose(_ undelivered: RemoteCommand?) {
        guard !isLost else { return }
        isLost = true
        onLost?(undelivered)
    }

    /// Volume follows a finger, so only the latest value is sent once the one before it has gone, rather than
    /// every step of the drag.
    func setVolume(_ value: Double) {
        mirror.anticipate(.volume(value), at: .now)
        pendingVolume = value
        guard !sendsVolume else { return }
        sendsVolume = true
        Task { [weak self] in
            while let value = self?.takePendingVolume() {
                await self?.post(.volume(value))
            }
            self?.sendsVolume = false
        }
    }

    private func takePendingVolume() -> Double? {
        defer { pendingVolume = nil }
        return pendingVolume
    }

    func finishSending() async {
        await sending?.value
    }

    enum Delivery { case delivered, unreachable, unknown }

    @discardableResult
    private func post(_ command: RemoteCommand) async -> Delivery {
        var request = URLRequest(url: base.appendingPathComponent("v1/command"))
        request.httpMethod = "POST"
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONEncoder().encode(command)
        request.timeoutInterval = 10
        do {
            let response = try await connection.loggedData(for: request).1
            lastHeard = .now
            if (response as? HTTPURLResponse)?.statusCode == 401 { onUnauthorized?() }
            return .delivered
        } catch let error as URLError {
            switch error.code {
            case .cannotConnectToHost, .cannotFindHost, .dnsLookupFailed, .notConnectedToInternet,
                 .networkConnectionLost, .resourceUnavailable:
                return .unreachable
            default:
                return .unknown
            }
        } catch {
            return .unknown
        }
    }
}
