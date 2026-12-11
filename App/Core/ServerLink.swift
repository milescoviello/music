import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Observation
#if canImport(UIKit)
import UIKit
#endif

/// This device's link to the home server (docs/CONNECT.md): how a device on any network
/// that reaches home is found and played to, and how integrations see what plays here.
///
/// - **Signing in.** The app's own music-server sign-in buys a key once
///   (`POST /v2/auth/app`), kept in the keychain: an admin's key, so Settings' Server API
///   page can make keys for everything else.
/// - **The link.** `GET /v2/link`, an event stream that stays open: `linked` with every
///   device and the shared queue, `devices` whenever one links or drops, and `rpc` for
///   what another device or an integration asks of this one, answered with
///   `POST /v2/link/reply`. What this device tells its followers goes up too
///   (`POST /v2/link/frames`): the server is one more follower (`RemoteControlServer.uplink`).
/// - **Without it** everything still works device to device; the link adds reach.
///
/// A server without the music API (an older sonic) is asked again every ten minutes.
@MainActor
@Observable
final class ServerLink {
    static let shared = ServerLink()

    enum Status: Equatable {
        case off
        case linking
        case linked
        case unavailable(String)
    }

    /// A device the server knows of, as `GET /v2/devices` lists it.
    struct Device: Codable, Equatable, Identifiable, Sendable {
        var id: String
        var name: String
        var kind: String?
        var version: String?
        var addresses: [String]?
        var port: Int?
        var online: Bool
        var playing: Bool?
        var lastSeen: Double?
    }

    /// An API key, as `GET /v2/keys` lists it (never its token).
    struct APIKey: Codable, Equatable, Identifiable, Sendable {
        var id: String
        var name: String
        var scopes: [String]
        var created: Double
        var lastUsed: Double?
        var kind: String
        var device: String?
    }

    static let scopes = ["read", "play", "library", "get", "admin"]

    private(set) var status: Status = .off
    /// Every device the server knows, this one excepted.
    private(set) var devices: [Device] = []
    private(set) var keyScopes: [String] = []
    /// The shared queue as the server last heard it from the device playing it.
    private(set) var session: SharedSession?
    /// When the link last opened, and when the server last told the shared queue: one told
    /// since the link opened is as it is now, where one kept from before this device slept
    /// may have moved on.
    @ObservationIgnored private var linkedAt: Date?
    @ObservationIgnored private var sessionToldAt: Date?
    var isSessionCurrent: Bool {
        guard status == .linked, let linkedAt, let sessionToldAt else { return false }
        return sessionToldAt >= linkedAt
    }
    /// Told when the server tells the shared queue, for `Handoff`.
    @ObservationIgnored var onSession: (@MainActor () -> Void)?
    var isAdmin: Bool { keyScopes.contains("admin") }
    /// Told when the devices change, for `RemotePlayers`.
    @ObservationIgnored var onDevices: (@MainActor ([Device]) -> Void)?
    /// The app's version, as the server's device list shows it. The desktop sets its own.
    @ObservationIgnored var version: String = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
        ?? ProcessInfo.processInfo.environment["MUSIC_VERSION"] ?? ""

    private struct Stored: Codable {
        var key: String
        var scopes: [String]
        var user: String
        var device: String
    }

    @ObservationIgnored private var stored: Stored?
    @ObservationIgnored private weak var app: AppState?
    @ObservationIgnored private var loop: Task<Void, Never>?
    @ObservationIgnored private var outbox: [(name: String, data: String)] = []
    @ObservationIgnored private var flushing: Task<Void, Never>?
    @ObservationIgnored private let requests: URLSession
    @ObservationIgnored private let streaming: URLSessionConfiguration
    @ObservationIgnored private var lastBase: URL?

    private init() {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 12
        #if !canImport(FoundationNetworking)
        configuration.waitsForConnectivity = false
        #endif
        requests = URLSession(configuration: configuration)
        let stream = URLSessionConfiguration.ephemeral
        // Pings come every 15 s: silence past 40 is a dead link.
        stream.timeoutIntervalForRequest = RemoteControl.silence
        #if !canImport(FoundationNetworking)
        stream.waitsForConnectivity = false
        #endif
        streaming = stream
        if let data = Keychain.loadServerLink(), let saved = try? JSONDecoder().decode(Stored.self, from: data) {
            stored = saved
            keyScopes = saved.scopes
        }
    }

    // MARK: - Running

    /// From `RemoteControlServer.start`. A test copy (the simulator, a desktop copy) links only
    /// when told to, so it never shows up among the real devices.
    func start(app: AppState) {
        self.app = app
        if TestCopy.isOn, ProcessInfo.processInfo.environment["MUSIC_LINK"] != "1" { return }
        guard loop == nil else { return }
        loop = Task { [weak self] in await self?.run() }
    }

    func stop() {
        loop?.cancel()
        loop = nil
        RemoteControlServer.shared.uplink = nil
        status = .off
    }

    /// Back in front on the phone: iOS lets the stream die while the app is suspended.
    func appBecameActive() {
        guard app != nil, !(TestCopy.isOn && ProcessInfo.processInfo.environment["MUSIC_LINK"] != "1") else { return }
        if status != .linked {
            loop?.cancel()
            loop = Task { [weak self] in await self?.run() }
        }
    }

    /// Signed out, or signed in as someone else: the old key goes with the old sign-in.
    func forget() {
        stored = nil
        keyScopes = []
        Keychain.saveServerLink(nil)
        loop?.cancel()
        loop = nil
        if let app, app.credentials != nil { start(app: app) }
    }

    /// The server's address now, as `ServerRoute` would reach it.
    var base: URL? {
        guard let app else { return nil }
        return ServerRoute.shared.resolve(app.sonic.configuration.baseURL)
    }

    /// Where another device is reached through the server, and the key to use, while it is
    /// linked: `RemotePlayers` tries it after the device's own addresses.
    func relay(for deviceID: String) -> (base: URL, token: String)? {
        guard status == .linked, let base, let key = stored?.key,
              devices.contains(where: { $0.id == deviceID && $0.online })
        else { return nil }
        return (base.appendingPathComponent("v2/devices/\(deviceID)/"), key)
    }

    /// Whether `url` is one of this server's relayed device addresses.
    func isRelay(_ url: URL) -> Bool {
        guard let base else { return false }
        return url.absoluteString.hasPrefix(base.appendingPathComponent("v2/devices").absoluteString)
    }

    var key: String? { stored?.key }

    private func run() async {
        var failures = 0
        while !Task.isCancelled {
            guard let app, let credentials = app.credentials else {
                status = .off
                try? await Task.sleep(for: .seconds(5))
                continue
            }
            let device = RemoteControlServer.shared.serverID
            if stored == nil || stored?.user != credentials.username || stored?.device != device {
                status = .linking
                switch await signIn(credentials, device: device) {
                case .linked:
                    break
                case .noApi:
                    status = .unavailable("The server has no music API yet")
                    try? await Task.sleep(for: .seconds(600))
                    continue
                case .failed(let why):
                    status = .unavailable(why)
                    failures += 1
                    try? await Task.sleep(for: .seconds(min(Double(failures) * 5, 120)))
                    continue
                }
            }
            guard let key = stored?.key, let base else { continue }
            status = .linking
            let opened = await follow(base: base, key: key, device: device)
            RemoteControlServer.shared.uplink = nil
            if Task.isCancelled { return }
            switch opened {
            case .refused:
                // The key was revoked: a fresh one from the sign-in.
                stored = nil
                Keychain.saveServerLink(nil)
                failures = 0
            case .lasted:
                failures = 0
                status = .linking
                await Diagnostics.shared.record("link", "the link ended: linking again")
                try? await Task.sleep(for: .seconds(1))
            case .failed(let why):
                failures += 1
                status = .unavailable(why)
                let wait = min(Double(failures) * 3, 60)
                // The first failure, and then one in ten: a server down for hours says so once an hour or so.
                if failures == 1 || failures % 10 == 0 {
                    await Diagnostics.shared.record("link", "couldn't link (\(why)), \(failures) in a row: again in \(Int(wait)) s")
                }
                try? await Task.sleep(for: .seconds(wait))
            }
        }
    }

    private enum SignIn { case linked, noApi, failed(String) }

    private func signIn(_ credentials: SubsonicClient.Credentials, device: String) async -> SignIn {
        guard let base else { return .failed("No server address") }
        var request = URLRequest(url: base.appendingPathComponent("v2/auth/app"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let body: [String: String] = [
            "device": device, "name": RemoteControlServer.shared.name, "kind": Self.kind, "version": version,
            "u": credentials.username, "p": credentials.password,
        ]
        request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        guard let (data, response) = try? await requests.loggedData(for: request),
              let code = (response as? HTTPURLResponse)?.statusCode
        else { return .failed("The server isn't answering") }
        if code == 404 || code == 405 { return .noApi }
        guard code == 200,
              let answer = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let key = answer["key"] as? String
        else { return .failed(Self.error(data) ?? "The server said \(code)") }
        let scopes = answer["scopes"] as? [String] ?? []
        let saved = Stored(key: key, scopes: scopes, user: credentials.username, device: device)
        stored = saved
        keyScopes = scopes
        Keychain.saveServerLink(try? JSONEncoder().encode(saved))
        await Diagnostics.shared.record("link", "signed in to the server: \(scopes.joined(separator: ", "))")
        return .linked
    }

    private enum Opened { case refused, lasted, failed(String) }

    private func follow(base: URL, key: String, device: String) async -> Opened {
        guard var components = URLComponents(url: base.appendingPathComponent("v2/link"), resolvingAgainstBaseURL: false) else {
            return .failed("Bad server address")
        }
        let server = RemoteControlServer.shared
        components.queryItems = [
            URLQueryItem(name: "device", value: device),
            URLQueryItem(name: "name", value: server.name),
            URLQueryItem(name: "kind", value: Self.kind),
            URLQueryItem(name: "version", value: version),
            URLQueryItem(name: "addresses", value: HTTPServer.localAddresses().joined(separator: ",")),
        ] + (server.port.map { [URLQueryItem(name: "port", value: String($0))] } ?? [])
        guard let url = components.url else { return .failed("Bad server address") }
        var request = URLRequest(url: url)
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = RemoteControl.silence
        let started = Date.now
        do {
            let (code, lines) = try await RemoteLines.open(request, configuration: streaming)
            if code == 401 || code == 403 { return .refused }
            guard code == 200 else { return .failed("The server said \(code)") }
            lastBase = base
            linkedAt = .now
            status = .linked
            await Diagnostics.shared.record("link", "linked to the server")
            server.uplink = { [weak self] name, data in self?.enqueue(name, data) }
            var parser = EventStream.Parser()
            for try await line in lines {
                guard let event = parser.feed(line) else { continue }
                receive(event, base: base, key: key)
            }
        } catch {
            if Task.isCancelled { return .lasted }
            return Date.now.timeIntervalSince(started) > 30 ? .lasted : .failed("The link dropped")
        }
        return .lasted
    }

    private func receive(_ event: EventStream.Event, base: URL, key: String) {
        let data = Data(event.data.utf8)
        switch event.name {
        case "session":
            if let session = try? JSONDecoder().decode(SharedSession.self, from: data) {
                let song = session.queue.songs.indices.contains(session.queue.position)
                    ? "“\(session.queue.songs[session.queue.position].title)”" : "nothing"
                RequestLog.shared.repeating("link", key: "session \(session.device) \(song) \(session.isPlaying)",
                    "shared queue from \(session.deviceName): \(song), \(session.isPlaying ? "playing" : "paused"), \(session.queue.songs.count) songs")
                take(session)
            }
        case "linked", "devices":
            if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
               let raw = object["session"], !(raw is NSNull),
               let sessionData = try? JSONSerialization.data(withJSONObject: raw),
               let session = try? JSONDecoder().decode(SharedSession.self, from: sessionData) {
                take(session)
            }
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let list = object["devices"],
                  let listData = try? JSONSerialization.data(withJSONObject: list),
                  let decoded = try? JSONDecoder().decode([Device].self, from: listData)
            else { return }
            let me = RemoteControlServer.shared.serverID
            devices = decoded.filter { $0.id != me }
            let listed = devices.map { "\($0.name) (\($0.online ? "linked" : "away"))" }.joined(separator: ", ")
            RequestLog.shared.repeating("link", key: "devices \(listed)", "devices: \(listed.isEmpty ? "none" : listed)")
            onDevices?(devices)
        case "rpc":
            guard let rpc = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let rid = rpc["rid"] as? String
            else { return }
            let answer: (status: Int, body: Data?)
            let started = Date.now
            switch rpc["op"] as? String {
            case "command":
                let command = rpc["command"].flatMap { try? JSONSerialization.data(withJSONObject: $0) }
                answer = RemoteControlServer.shared.relayed(method: "POST", path: "/v1/command", body: command)
            case "http":
                let body = rpc["body"].flatMap { $0 is NSNull ? nil : try? JSONSerialization.data(withJSONObject: $0) }
                answer = RemoteControlServer.shared.relayed(
                    method: rpc["method"] as? String ?? "GET", path: rpc["path"] as? String ?? "", body: body)
            default:
                answer = (404, nil)
            }
            let op = rpc["op"] as? String ?? "?"
            RequestLog.shared.served(op == "command" ? "POST" : rpc["method"] as? String ?? "GET",
                                     op == "command" ? "/v1/command" : rpc["path"] as? String ?? "?",
                                     status: answer.status, to: "the server relay", took: Date.now.timeIntervalSince(started))
            reply(rid, answer, base: base, key: key)
        default:
            return
        }
    }

    private func take(_ session: SharedSession) {
        guard session.device != RemoteControlServer.shared.serverID else { return }
        if let current = self.session,
           (current.version.counter, current.version.device) > (session.version.counter, session.version.device) { return }
        // The same one again (as the link opens) says it is still the shared queue.
        if self.session != session { self.session = session }
        sessionToldAt = .now
        onSession?()
    }

    /// The shared queue as a saved queue, for `Handoff` to weigh against the music server's:
    /// where it will have got to by now if it was playing.
    var sessionQueue: QueueSync.Remote? {
        guard let session, session.queue.songs.indices.contains(session.queue.position) else { return nil }
        var elapsed = session.elapsed
        if session.isPlaying { elapsed += max(0, Date.now.timeIntervalSince1970 - session.at) }
        return QueueSync.Remote(
            songs: session.queue.songs,
            currentID: session.queue.songs[session.queue.position].id,
            positionSeconds: elapsed,
            changedBy: "Music (\(session.deviceName))",
            changedAt: Date(timeIntervalSince1970: session.at)
        )
    }

    private func reply(_ rid: String, _ answer: (status: Int, body: Data?), base: URL, key: String) {
        var text = "{\"rid\":\"\(rid)\",\"status\":\(answer.status)"
        if let body = answer.body, !body.isEmpty { text += ",\"body\":" + String(decoding: body, as: UTF8.self) }
        text += "}"
        var request = URLRequest(url: base.appendingPathComponent("v2/link/reply"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        request.httpBody = Data(text.utf8)
        let requests = requests
        Task.detached { _ = try? await requests.loggedData(for: request) }
    }

    // MARK: - Frames up

    /// One frame for the server, sent with whatever else comes within a tick. A newer state
    /// replaces one not yet sent: only the latest is news.
    private func enqueue(_ name: String, _ data: String) {
        if name == "state" || name == "now" || name == "session", let index = outbox.lastIndex(where: { $0.name == name }) {
            outbox[index] = (name, data)
        } else {
            outbox.append((name, data))
        }
        guard flushing == nil else { return }
        flushing = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(60))
            await self?.flush()
        }
    }

    private func flush() async {
        flushing = nil
        guard !outbox.isEmpty, let base = lastBase, let key = stored?.key else {
            outbox = []
            return
        }
        let frames = outbox
        outbox = []
        // Each frame's data is JSON text already, sent as a string, as the server keeps it.
        guard let body = try? JSONSerialization.data(withJSONObject: frames.map { ["name": $0.name, "data": $0.data] }) else { return }
        guard var components = URLComponents(url: base.appendingPathComponent("v2/link/frames"), resolvingAgainstBaseURL: false) else { return }
        components.queryItems = [URLQueryItem(name: "device", value: RemoteControlServer.shared.serverID)]
        guard let url = components.url else { return }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        request.httpBody = body
        _ = try? await requests.loggedData(for: request)
    }

    // MARK: - Keys (Settings' Server API page)

    struct Failure: LocalizedError {
        var message: String
        var errorDescription: String? { message }
    }

    func keys() async throws -> [APIKey] {
        let data = try await call("GET", "v2/keys")
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any], let items = object["items"] else {
            throw Failure(message: "The server's answer made no sense")
        }
        return try JSONDecoder().decode([APIKey].self, from: JSONSerialization.data(withJSONObject: items))
    }

    /// A new key and its token, which the server shows only this once.
    func makeKey(name: String, scopes: [String]) async throws -> (key: APIKey, token: String) {
        let body = try JSONSerialization.data(withJSONObject: ["name": name, "scopes": scopes])
        let data = try await call("POST", "v2/keys", body: body)
        let key = try JSONDecoder().decode(APIKey.self, from: data)
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any], let token = object["key"] as? String else {
            throw Failure(message: "The server made the key but didn't send it")
        }
        return (key, token)
    }

    func revokeKey(_ id: String) async throws {
        _ = try await call("DELETE", "v2/keys/\(id)")
    }

    private func call(_ method: String, _ path: String, body: Data? = nil) async throws -> Data {
        guard let base, let key = stored?.key else { throw Failure(message: "Not linked to the server yet") }
        var request = URLRequest(url: base.appendingPathComponent(path))
        request.httpMethod = method
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let (data, response) = try await requests.loggedData(for: request)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(code) else { throw Failure(message: Self.error(data) ?? "The server said \(code)") }
        return data
    }

    private static func error(_ data: Data) -> String? {
        (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
    }

    static var kind: String {
        #if canImport(UIKit)
        "ios"
        #else
        "linux"
        #endif
    }
}
