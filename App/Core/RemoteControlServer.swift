import Foundation
import Observation
#if canImport(UIKit)
import UIKit
#endif

/// What announces this player on the network: Avahi on the desktop, Bonjour on the phone.
protocol RemoteAdvertising: AnyObject, Sendable {
    func publish(name: String, type: String, port: UInt16, txt: [String])
    func withdraw()
}

/// The played-to half of remote players: another device's commands played here, and what
/// plays here told to it. The desktop's from the start; the phone's too, so the desktop
/// can play to it. The protocol is `RemoteControl`'s, in the shared core.
///
/// Every command is a call the desktop's own screens make, on the same
/// `RustPlaybackController`, so a phone playing an album does exactly what a click on it
/// would -- Sweet Fades, Autoplay, the recently played shelf and all.
@MainActor
@Observable
final class RemoteControlServer {
    static let shared = RemoteControlServer()

    /// A phone that may control this computer.
    struct Device: Codable, Equatable, Identifiable, Sendable {
        var id: UUID
        var name: String
        var token: String
        var pairedAt: Date
        var lastSeenAt: Date?
        /// The device's own id as a player (`RemoteInfo.id`), when it is one too: the
        /// token it was given for a handoff's way back. Nil for a pairing older than that.
        var peerID: String?
    }

    /// A pairing waiting for its code.
    struct Pairing: Equatable {
        var device: String
        var code: String
        var expiresAt: Date
        var triesLeft = 5
    }

    var isEnabled: Bool {
        didSet {
            guard isEnabled != oldValue else { return }
            UserDefaults.standard.set(isEnabled, forKey: Keys.enabled)
            isEnabled ? listen() : stopListening()
        }
    }

    /// What phones see this computer called.
    var name: String {
        didSet {
            guard name != oldValue else { return }
            UserDefaults.standard.set(name, forKey: Keys.name)
            advertise()
        }
    }

    private(set) var devices: [Device] = []
    private(set) var pairing: Pairing?
    /// The port being listened on, while listening.
    private(set) var port: UInt16?
    /// How many phones are following along right now.
    private(set) var listenerCount = 0
    /// The local client's token, written to `engine.json` for anything on this computer
    /// (the TUI, tests): a peer on loopback carrying it is a client of this engine,
    /// paired with nothing. New for every start, so an old one dies with the engine.
    private(set) var localToken: String?
    /// Local clients holding `GET /v1/events` open right now: the engine's keep-alive
    /// while the window is closed.
    @ObservationIgnored private var localStreams: Set<ObjectIdentifier> = []

    /// True while a local client follows the engine over its event stream.
    var hasLocalClient: Bool { !localStreams.isEmpty }

    /// What the local client's `quit` asks for, when no window is open (set by the
    /// desktop app's entry point).
    @ObservationIgnored var onLocalQuit: (@MainActor () -> Void)?
    /// The engine's own pages and actions for its local clients (the terminal's
    /// `/v1/local/...`), set by the desktop app: asked for a local client's request this
    /// server has no route for, answering true when it took it.
    @ObservationIgnored var localRoute: (@MainActor (HTTPServer.Request, HTTPConnection) -> Bool)?

    /// Shows a new pairing's code, and takes it away again when it is nil.
    @ObservationIgnored var onPairing: (@MainActor (Pairing?) -> Void)?
    /// The devices this one plays to, which a device pairing here becomes one of, so
    /// either can hand playback to the other.
    @ObservationIgnored weak var players: RemotePlayers?
    /// Someone paired by scanning the code: for the window to say so.
    @ObservationIgnored var onPaired: (@MainActor (String) -> Void)?
    /// The key in the QR code now on show, good for ten minutes (`PairingLink`).
    @ObservationIgnored private var linkKey: (key: String, expiresAt: Date)?

    @ObservationIgnored let id: String
    @ObservationIgnored weak var app: AppState?
    @ObservationIgnored private var server: HTTPServer?
    @ObservationIgnored private var advertiser: (any RemoteAdvertising)?
    @ObservationIgnored private var streams: [ObjectIdentifier: HTTPConnection] = [:]
    /// Paired devices following what plays here for a handoff (`/v1/now/events`).
    @ObservationIgnored private var watchers: [ObjectIdentifier: HTTPConnection] = [:]
    @ObservationIgnored private var observer: ChangeTracker?
    /// The app's own volume, 0...1, as the other device's slider sets it: the sound
    /// server's stream on the desktop (set in `MusicApplication`). The phone's volume is
    /// the system's, set by its buttons, so there it says full and leaves it.
    @ObservationIgnored var volume: (read: @MainActor () -> Double, write: @MainActor (Double) -> Void) = ({ 1 }, { _ in })
    @ObservationIgnored private var pinger: Task<Void, Never>?
    /// What only the iPhone app can serve a car (`RemoteCarProvider`); nil on the desktop.
    @ObservationIgnored var carProvider: (any RemoteCarProvider)?
    /// Turn-by-turn for the car (`RemoteCarNav`); the iPhone's is `CarNavigation`.
    @ObservationIgnored var carNavigator: (any RemoteCarNavigator)?
    /// Cars following the spectrum, and what feeds them while any do.
    @ObservationIgnored var spectrumStreams: [ObjectIdentifier: HTTPConnection] = [:]
    @ObservationIgnored var spectrumFeed: Task<Void, Never>?
    @ObservationIgnored private var expiry: Task<Void, Never>?
    /// What the phones were last told, to say only what they could not work out.
    @ObservationIgnored private var sentState: (state: RemoteState, at: Date)?
    @ObservationIgnored private var sentWindow: (list: UUID, range: Range<Int>)?
    @ObservationIgnored private var sentNow: (now: RemoteNow, at: Date)?
    /// The shared queue last published (`SharedSession`), by what makes it news.
    @ObservationIgnored private var sentSession: (list: UUID, count: Int, position: Int, playing: Bool)?
    /// Where that session put the song, and when: a jump from there is news too.
    @ObservationIgnored private var sentSessionPlace: SharedSession.Place?

    /// The home server, following like any other device would (`ServerLink`): every frame the
    /// streams carry goes to it too, and the shared queue (`session`). Set while linked.
    @ObservationIgnored var uplink: (@MainActor (_ name: String, _ data: String) -> Void)? {
        didSet {
            guard (uplink == nil) != (oldValue == nil) else { return }
            if let uplink {
                uplink("hello", json(RemoteHello(id: id, name: name, server: app?.credentials?.baseURL.absoluteString)))
                sentWindow = nil
                sentState = nil
                sentNow = nil
                sentSession = nil
                sentSessionPlace = nil
                track()
            } else if streams.isEmpty, watchers.isEmpty {
                stopFollowing()
            }
        }
    }

    private enum Keys {
        static let enabled = "remote.enabled"
        static let name = "remote.name"
        static let id = "remote.id"
    }

    private init() {
        let defaults = UserDefaults.standard
        // On by default everywhere: a computer taking over from the phone has to ask it
        // where it has got to and tell it to stop (`Handoff`). The phone listens only while
        // Music is open or playing, and only to devices on its own network or tailnet.
        isEnabled = defaults.object(forKey: Keys.enabled) as? Bool ?? true
        name = defaults.string(forKey: Keys.name) ?? Self.hostName
        if let id = defaults.string(forKey: Keys.id) {
            self.id = id
        } else {
            id = UUID().uuidString
            defaults.set(id, forKey: Keys.id)
        }
        devices = Keychain.loadRemoteDevices()
    }

    /// This installation's id as a player: `RemoteInfo.id`.
    var serverID: String { id }

    /// Who this device is and where it listens, with the token `peerID` is to use: what a
    /// pairing or an introduction tells the other device.
    func introduction(for peerID: String, named peerName: String) -> RemotePeer? {
        guard let port else { return nil }
        return RemotePeer(
            id: id,
            name: name,
            port: port,
            addresses: HTTPServer.localAddresses(),
            token: token(for: peerID, named: peerName)
        )
    }

    /// The token `peerID` may use here, made the first time it is asked for.
    private func token(for peerID: String, named peerName: String) -> String {
        if let device = devices.first(where: { $0.peerID == peerID }) { return device.token }
        let device = Device(id: UUID(), name: peerName, token: Self.randomToken(), pairedAt: .now, peerID: peerID)
        devices.append(device)
        Keychain.saveRemoteDevices(devices)
        return device.token
    }

    /// The pairing link for the QR code: scanning it pairs both ways at once. The same key
    /// while one is on show, a new one once it has expired or been used.
    func pairingLink() -> PairingLink? {
        guard isEnabled, let port else { return nil }
        if linkKey == nil || linkKey!.expiresAt < .now {
            linkKey = (Self.randomToken(), .now.addingTimeInterval(600))
        }
        return PairingLink(id: id, name: name, port: port, addresses: HTTPServer.localAddresses(), key: linkKey!.key)
    }

    private static var hostName: String {
        #if canImport(UIKit)
        return UIDevice.current.name
        #else
        let host = ProcessInfo.processInfo.hostName.split(separator: ".").first.map(String.init) ?? ""
        return host.isEmpty || host == "localhost" ? "Desktop" : host
        #endif
    }

    // MARK: - Running

    func start(app: AppState, advertiser: any RemoteAdvertising) {
        self.app = app
        self.advertiser = advertiser
        localToken = Self.randomToken()
        if isEnabled { listen() }
        ServerLink.shared.start(app: app)
    }

    /// Back in front on the phone: iOS may have closed the listening socket while the app
    /// was suspended, so it is opened afresh.
    func appBecameActive() {
        guard isEnabled, app != nil else { return }
        stopListening()
        listen()
        ServerLink.shared.appBecameActive()
        if uplink != nil { track() }
    }

    private func listen() {
        guard server == nil, app != nil else { return }
        let server = HTTPServer { request, connection in
            RemoteControlServer.shared.handle(request, on: connection)
        }
        guard server.start(port: RemoteControl.defaultPort) else {
            Task { await Diagnostics.shared.record("remote", "could not listen for phones") }
            return
        }
        self.server = server
        port = server.port
        advertise()
    }

    /// The keep-alive, only while some device follows along: with nobody listening it woke
    /// the app every fifteen seconds to say nothing to no one.
    private func startPinging() {
        guard pinger == nil else { return }
        pinger = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(RemoteControl.pingInterval))
                self?.ping()
            }
        }
    }

    private func stopListening() {
        server?.stop()
        server = nil
        port = nil
        advertiser?.withdraw()
        pinger?.cancel()
        pinger = nil
        for connection in streams.values { connection.close() }
        for connection in watchers.values { connection.close() }
        streams = [:]
        watchers = [:]
        localStreams = []
        listenerCount = 0
        stopFollowing()
        cancelPairing()
    }

    private func advertise() {
        guard let port else { return }
        advertiser?.publish(
            name: name,
            type: RemoteControl.serviceType,
            port: port,
            txt: ["id=\(id)", "v=\(RemoteControl.protocolVersion)"]
        )
    }

    // MARK: - Devices

    func forget(_ device: Device) {
        devices.removeAll { $0.id == device.id }
        Keychain.saveRemoteDevices(devices)
    }

    func cancelPairing() {
        expiry?.cancel()
        guard pairing != nil else { return }
        pairing = nil
        onPairing?(nil)
    }

    /// The bearer token a request carries, or "" for none.
    private func token(of request: HTTPServer.Request) -> String {
        guard let header = request.headers["authorization"], header.hasPrefix("Bearer ") else { return "" }
        return String(header.dropFirst(7))
    }

    func device(for request: HTTPServer.Request) -> Device? {
        guard let header = request.headers["authorization"], header.hasPrefix("Bearer ") else { return nil }
        let token = String(header.dropFirst(7))
        if isLocal(token: token, from: request.peer) {
            return Device(id: Self.localDevice, name: "This computer", token: token, pairedAt: .now)
        }
        return device(forToken: token)
    }

    /// The token in `engine.json`, from a loopback peer: the engine's own client (the
    /// TUI, a test), with no pairing.
    private func isLocal(token: String, from peer: String) -> Bool {
        guard let localToken, peer.hasPrefix("127.") else { return false }
        return Self.equal(Array(token.utf8), Array(localToken.utf8))
    }

    /// The id local clients are known by here: none of them is kept.
    private static let localDevice = UUID(uuidString: "00000000-0000-4000-8000-0000000cafe0")!

    /// The paired device a token is; or, for the account's own token (`AccountTrust`), one of
    /// its owner's devices, which needs no pairing.
    func device(forToken given: String) -> Device? {
        let token = Array(given.utf8)
        if let index = devices.firstIndex(where: { Self.equal(Array($0.token.utf8), token) }) {
            // Kept for the settings page; written with the next change rather than on every
            // request.
            devices[index].lastSeenAt = .now
            return devices[index]
        }
        if let credentials = app?.credentials,
           Self.equal(Array(AccountTrust.token(for: credentials).utf8), token) {
            return Device(id: Self.accountDevice, name: "One of your devices", token: given, pairedAt: .distantPast)
        }
        return nil
    }

    /// The id every device of the account is known by here: none of them is kept.
    private static let accountDevice = UUID(uuidString: "00000000-0000-4000-8000-0000000acc07")!

    /// This account's own token, for `RemotePlayers` to reach the other devices with.
    var accountToken: String? {
        app?.credentials.map(AccountTrust.token(for:))
    }

    /// Compared in full whatever the first difference, so the time taken says nothing.
    private static func equal(_ a: [UInt8], _ b: [UInt8]) -> Bool {
        guard a.count == b.count else { return false }
        return zip(a, b).reduce(0) { $0 | ($1.0 ^ $1.1) } == 0
    }

    private static func randomToken() -> String {
        var generator = SystemRandomNumberGenerator()
        return (0..<32).map { _ in String(format: "%02x", UInt8.random(in: 0...255, using: &generator)) }.joined()
    }

    // MARK: - Requests

    private func handle(_ request: HTTPServer.Request, on connection: HTTPConnection) {
        switch (request.method, request.path) {
        case ("GET", "/v1/info"):
            connection.respond(200, json: encode(RemoteInfo(id: id, name: name, addresses: HTTPServer.localAddresses())))
        case ("POST", "/v1/peer"):
            guard let device = device(for: request) else { return connection.respond(401) }
            guard let peer = try? JSONDecoder().decode(RemotePeer.self, from: request.body) else {
                return connection.respond(400)
            }
            meet(peer, from: request.peer, device: device.id)
            connection.respond(204)
        case ("GET", "/v1/now"):
            guard device(for: request) != nil else { return connection.respond(401) }
            connection.respond(200, json: encode(now()))
        case ("GET", "/v1/now/events"):
            guard device(for: request) != nil else { return connection.respond(401) }
            watch(on: connection)
        case ("GET", "/v1/queue"):
            guard device(for: request) != nil else { return connection.respond(401) }
            guard let queue = handoffQueue() else { return connection.respond(404) }
            connection.respond(200, json: encode(queue))
        case ("POST", "/v1/release"):
            guard device(for: request) != nil else { return connection.respond(401) }
            let release = try? JSONDecoder().decode(RemoteRelease.self, from: request.body)
            app?.player.release(to: release?.to)
            connection.respond(204)
        case ("POST", "/v1/pair/request"):
            requestPairing(request, on: connection)
        case ("POST", "/v1/pair/confirm"):
            confirmPairing(request, on: connection)
        case ("DELETE", "/v1/pair"):
            guard let device = device(for: request) else { return connection.respond(401) }
            forget(device)
            connection.respond(204)
        case ("GET", "/v1/events"):
            guard device(for: request) != nil else { return connection.respond(401) }
            follow(on: connection, local: isLocal(token: token(of: request), from: request.peer))
        case ("POST", "/v1/command"):
            guard device(for: request) != nil else { return connection.respond(401) }
            guard let command = try? JSONDecoder().decode(RemoteCommand.self, from: request.body) else {
                return connection.respond(400)
            }
            if command.action == .quit {
                // Only the engine's own local client may end it, and only while no
                // window is open (`onLocalQuit` checks that).
                guard isLocal(token: token(of: request), from: request.peer) else { return connection.respond(409) }
                connection.respond(204)
                onLocalQuit?()
                return
            }
            connection.respond(perform(command) ? 204 : 409)
        case ("GET", "/v1/clock"):
            guard device(for: request) != nil else { return connection.respond(401) }
            connection.respond(200, json: encode(RemoteClock(uptime: ProcessInfo.processInfo.systemUptime)))
        case ("GET", "/v1/spectrum"):
            guard device(for: request) != nil else { return connection.respond(401) }
            guard carProvider != nil else { return connection.respond(404) }
            followSpectrum(on: connection)
        case ("GET", "/v1/media/index"):
            guard device(for: request) != nil else { return connection.respond(401) }
            let ids = app?.downloads.catalog.entries.keys.sorted() ?? []
            connection.respond(200, json: encode(RemoteMediaIndex(ids: ids)))
        default:
            if mediaRoute(request, on: connection) { return }
            if let localRoute, isLocal(token: token(of: request), from: request.peer), localRoute(request, connection) { return }
            if !carRoute(request, on: connection) { connection.respond(404) }
        }
    }

    /// An event for the local clients alone (the terminal): what changed, so a page on
    /// screen is asked for again.
    func sendLocal(_ name: String, _ data: String) {
        let frame = EventStream.frame(name, data)
        for key in localStreams { streams[key]?.send(frame) }
    }

    private func requestPairing(_ request: HTTPServer.Request, on connection: HTTPConnection) {
        guard let body = try? JSONDecoder().decode(RemotePairing.Request.self, from: request.body) else {
            return connection.respond(400)
        }
        let device = String(body.device.prefix(60))
        let code = String(format: "%06d", Int.random(in: 0...999_999))
        let pairing = Pairing(device: device.isEmpty ? "A phone" : device, code: code, expiresAt: .now.addingTimeInterval(120))
        self.pairing = pairing
        onPairing?(pairing)
        expiry?.cancel()
        expiry = Task { [weak self] in
            try? await Task.sleep(for: .seconds(120))
            guard !Task.isCancelled, self?.pairing?.code == code else { return }
            self?.cancelPairing()
        }
        connection.respond(202)
    }

    private func confirmPairing(_ request: HTTPServer.Request, on connection: HTTPConnection) {
        guard let body = try? JSONDecoder().decode(RemotePairing.Confirm.self, from: request.body) else {
            return connection.respond(400)
        }
        // The QR code's key: scanned, so nothing was asked for first and nothing to type.
        if let link = linkKey, link.expiresAt > .now,
           Self.equal(Array(body.code.utf8), Array(link.key.utf8)) {
            linkKey = nil
            let name = String(body.device.prefix(60))
            let device = grant(to: name.isEmpty ? "A phone" : name, peer: body.peer, from: request.peer)
            onPaired?(device.name)
            return connection.respond(200, json: encode(RemotePairing.Grant(token: device.token, id: id, name: self.name)))
        }
        guard var pairing, pairing.expiresAt > .now else {
            return connection.respond(410)
        }
        guard Self.equal(Array(body.code.filter(\.isNumber).utf8), Array(pairing.code.utf8)) else {
            pairing.triesLeft -= 1
            if pairing.triesLeft > 0 {
                self.pairing = pairing
            } else {
                cancelPairing()
            }
            return connection.respond(403)
        }
        let device = grant(to: pairing.device, peer: body.peer, from: request.peer)
        cancelPairing()
        connection.respond(200, json: encode(RemotePairing.Grant(token: device.token, id: id, name: name)))
    }

    /// A new token for a device that has just paired, and, if it plays too, it added to
    /// the devices this one plays to, with the token it gave for the way back.
    private func grant(to name: String, peer: RemotePeer?, from address: String) -> Device {
        // Pairing again replaces the old token rather than leaving it to pile up.
        if let peer { devices.removeAll { $0.peerID == peer.id } }
        let device = Device(id: UUID(), name: name, token: Self.randomToken(), pairedAt: .now, peerID: peer?.id)
        devices.append(device)
        Keychain.saveRemoteDevices(devices)
        if let peer { players?.met(peer, at: address) }
        return device
    }

    /// A paired device saying who it is as a player, where, and with what token.
    private func meet(_ peer: RemotePeer, from address: String, device deviceID: UUID) {
        if let index = devices.firstIndex(where: { $0.id == deviceID }), devices[index].peerID != peer.id {
            devices[index].peerID = peer.id
            Keychain.saveRemoteDevices(devices)
        }
        players?.met(peer, at: address)
    }

    // MARK: - Commands

    /// False for a command that cannot apply: a place no longer in the queue.
    func perform(_ command: RemoteCommand) -> Bool {
        // What another device asked for, in its words (the command's own line follows).
        var parts = ["from another device: \(command.action.rawValue)"]
        if let seconds = command.seconds { parts.append("\(seconds) s") }
        if let value = command.value { parts.append("value \(value)") }
        if let index = command.index { parts.append("number \(index + 1)") }
        if let to = command.to { parts.append("to \(to + 1)") }
        if let songs = command.songs { parts.append("\(songs.count) songs") }
        if let source = command.source { parts.append("from \(source)") }
        if command.shuffled == true { parts.append("shuffled") }
        if let kind = command.kind { parts.append("\(kind) \(command.id ?? "")") }
        let line = parts.joined(separator: ", ")
        Task { await Diagnostics.shared.record("remote", line) }
        guard let player = app?.player else { return false }
        let count = player.queue.order.count
        func valid(_ index: Int?) -> Int? {
            guard let index, (0..<count).contains(index) else { return nil }
            return index
        }

        // Another device's own commands: played here as they are, never taken for a press
        // of play here, which would look for a device to take the music from.
        switch command.action {
        case .play: player.play(handingOff: false)
        case .pause: player.pause()
        case .toggle: player.isPlaying ? player.pause() : player.play(handingOff: false)
        case .next: player.next()
        case .previous: player.previous()
        case .seek:
            guard let seconds = command.seconds else { return false }
            player.seek(to: max(0, seconds))
        case .skip:
            guard let seconds = command.seconds else { return false }
            player.skip(by: seconds)
        case .speed:
            guard let value = command.value else { return false }
            player.setSpeed(Float(value))
        case .volume:
            guard let value = command.value else { return false }
            volume.write(min(max(value, 0), 1))
        case .startOver:
            player.startOver()
        case .playSongs:
            guard let songs = command.songs, !songs.isEmpty else { return false }
            let index = min(max(command.index ?? 0, 0), songs.count - 1)
            let source = command.source ?? "Queue"
            if command.paused == true {
                player.adopt(songs: songs, currentID: songs[index].id, positionSeconds: command.seconds ?? 0, source: source)
            } else {
                player.play(
                    songs: songs,
                    startingAt: index,
                    source: source,
                    shuffled: command.shuffled ?? false,
                    startAt: command.seconds ?? 0,
                    station: command.station
                )
            }
        case .playNext:
            guard let songs = command.songs else { return false }
            player.playNext(songs)
        case .addToUpNext:
            guard let songs = command.songs else { return false }
            player.addToUpNext(songs)
        case .append:
            guard let songs = command.songs else { return false }
            player.append(songs)
        case .jump:
            guard let index = valid(command.index) else { return false }
            player.jump(toOrderIndex: index)
        case .remove:
            guard let index = valid(command.index) else { return false }
            player.removeFromQueue(orderIndex: index)
        case .move:
            guard let index = valid(command.index), let destination = command.to, destination >= 0 else { return false }
            // `count` is the end: the destination is counted before the row is lifted out.
            player.moveInQueue(from: index, to: min(destination, count))
        case .clearQueue:
            player.clearQueue()
        case .shuffle:
            guard let on = command.shuffled else { return false }
            if player.queue.isShuffled != on { player.toggleShuffle() }
        case .repeat:
            guard let mode = command.repeatMode else { return false }
            for _ in RepeatMode.allCases where player.queue.repeatMode != mode {
                player.cycleRepeat()
            }
        case .playItem:
            guard let provider = carProvider, let kind = command.kind, let id = command.id else { return false }
            let index = command.index ?? 0
            let shuffled = command.shuffled ?? false
            Task { _ = await provider.playItem(kind: kind, id: id, index: index, shuffled: shuffled) }
        case .quit:
            // Handled in `handle`, for the local client only; anyone else gets a 409.
            return false
        }
        return true
    }

    // MARK: - Following

    private func follow(on connection: HTTPConnection, local: Bool) {
        let key = ObjectIdentifier(connection)
        connection.onClose = {
            Task { @MainActor in RemoteControlServer.shared.drop(key) }
        }
        streams[key] = connection
        if local { localStreams.insert(key) }
        listenerCount = streams.count
        connection.startEvents()
        connection.send(EventStream.frame("hello", json(RemoteHello(
            id: id, name: name, server: app?.credentials?.baseURL.absoluteString
        ))))
        // A car joining mid-drive picks up the route being followed.
        if var route = carNavigator?.route {
            route.new = false
            connection.send(EventStream.frame("route", json(route)))
        }
        // Everyone is told the whole picture again, which a newcomer needs and the others
        // can take; it keeps one record of what was last said.
        sentWindow = nil
        sentState = nil
        track()
    }

    /// A paired device following what plays here (`Handoff`): told `now` at once, and
    /// again only when it has news.
    private func watch(on connection: HTTPConnection) {
        let key = ObjectIdentifier(connection)
        connection.onClose = {
            Task { @MainActor in RemoteControlServer.shared.drop(key) }
        }
        watchers[key] = connection
        connection.startEvents()
        sentNow = nil
        track()
    }

    /// Follows the player afresh, so that whatever a newcomer is told is read, and so
    /// watched, from now on.
    private func track() {
        startPinging()
        observer?.cancel()
        observer = ChangeTracker { [weak self] in self?.publish() }
    }

    private func drop(_ key: ObjectIdentifier) {
        streams[key] = nil
        watchers[key] = nil
        localStreams.remove(key)
        listenerCount = streams.count
        if streams.isEmpty, watchers.isEmpty, uplink == nil {
            stopFollowing()
            pinger?.cancel()
            pinger = nil
        }
    }

    private func stopFollowing() {
        observer?.cancel()
        observer = nil
        sentState = nil
        sentWindow = nil
        sentNow = nil
    }

    /// Runs whenever anything it reads changes, which while playing is the elapsed time,
    /// four times a second; says something only when that is news.
    private func publish() {
        guard let player = app?.player else { return }
        if !watchers.isEmpty || uplink != nil { publishNow() }
        if uplink != nil { publishSession(player) }
        guard !streams.isEmpty || uplink != nil else { return }
        let queue = player.queue
        let range = RemoteQueue.range(around: queue.position, count: queue.order.count)
        if sentWindow?.list != queue.listID || sentWindow?.range != range {
            sentWindow = (queue.listID, range)
            let window = json(RemoteQueue(queue))
            broadcast(EventStream.frame("queue", window))
            uplink?("queue", window)
        }

        let state = RemoteState(
            song: player.currentSong,
            isPlaying: player.isPlaying,
            isBuffering: player.isBuffering,
            elapsed: player.elapsed,
            duration: player.duration,
            speed: Double(player.speed),
            volume: volume.read(),
            position: queue.position,
            repeatMode: queue.repeatMode,
            canAddToUpNext: player.canAddToUpNext,
            signalPath: localSignalPath()
        )
        let now = Date.now
        if let sent = sentState, !state.differs(from: sent.state, after: now.timeIntervalSince(sent.at)) { return }
        sentState = (state, now)
        let timedState = json(timed(state, player))
        broadcast(EventStream.frame("state", timedState))
        uplink?("state", timedState)
    }

    /// The shared queue, to the home server, when it is this device's to say: playing here,
    /// not to another device. News is a new list, a new place in it, play and pause, or the
    /// song more than five seconds from where the last one said it would be (a seek, a
    /// stall): the server's copy is the place other devices pick up from, and the phone no
    /// longer sends it to the music server every minute while linked (`QueueSync.pushPlace`).
    private func publishSession(_ player: RustPlaybackController) {
        guard player.remote == nil, !player.queue.isEmpty else { return }
        let mark = (player.queue.listID, player.queue.order.count, player.queue.position, player.isPlaying)
        let now = Date.now
        let jumped = sentSessionPlace?.isOff(from: player.elapsedNow, playing: player.isPlaying,
                                             speed: Double(player.speed), at: now) ?? false
        // Before the queue is gathered: this runs at every tick while linked, and gathering
        // it is a pass over the whole queue (a smart playlist of the library, four times a
        // second, for a session that had not changed).
        if let sent = sentSession, sent == mark, !jumped { return }
        guard let queue = handoffQueue() else { return }
        sentSession = mark
        sentSessionPlace = SharedSession.Place(elapsed: player.elapsedNow, at: now)
        let session = SharedSession(
            version: .init(counter: Int64(now.timeIntervalSince1970 * 1000), device: id),
            device: id, deviceName: name, listID: queue.listID, count: queue.songs.count, source: queue.source,
            queue: queue, isPlaying: player.isPlaying, elapsed: player.elapsedNow, at: now.timeIntervalSince1970
        )
        uplink?("session", json(session))
    }

    /// What plays here, to the devices following it, when it is news: closer than the
    /// remote's second, since the lyrics there are lit word by word from it.
    private func publishNow() {
        guard let player = app?.player else { return }
        let now = now()
        let at = Date.now
        // Following another device itself, its time is that one's, which the follower can
        // hear from there: only what changes here is news.
        let tolerance = !player.isPlaying && player.isTimeMoving ? Double.infinity : 0.3
        if let sent = sentNow, sent.now.listID == now.listID, sent.now.count == now.count,
           sent.now.name == now.name,
           !now.state.differs(from: sent.now.state, after: at.timeIntervalSince(sent.at), by: tolerance) {
            return
        }
        sentNow = (now, at)
        let text = json(now)
        let frame = EventStream.frame("now", text)
        for connection in watchers.values { connection.send(frame) }
        uplink?("now", text)
    }

    func broadcast(_ text: String) {
        for connection in streams.values { connection.send(text) }
    }

    private func ping() {
        for connection in streams.values { connection.send(EventStream.ping) }
        for connection in watchers.values { connection.send(EventStream.ping) }
    }

    // MARK: - Encoding

    func encode(_ value: some Encodable) -> Data {
        (try? JSONEncoder().encode(value)) ?? Data("{}".utf8)
    }

    func json(_ value: some Encodable) -> String {
        String(decoding: encode(value), as: UTF8.self)
    }
}
