import Foundation

/// The engine's pages and actions for its local clients: the terminal (`mcli`) shows every
/// screen of the desktop app from here and does what its menus do, with the window's own
/// models, so the two faces of the one app cannot drift apart. Loopback, with
/// `engine.json`'s token, only (`RemoteControlServer.localRoute`).
///
/// - `POST /v1/local/page {"route": "album/<id>"}`: a page (`LocalPage`), built as the
///   window builds it.
/// - `POST /v1/local/menu {"item": {...}, "list": ..., "index": ...}`: the menu the window
///   shows for that row, as actions.
/// - `POST /v1/local/do {"do": "...", ...}`: one action, as a page or a menu gave it.
/// - `GET /v1/local/art/<coverArt>/<size>`: a cover's pixels, RGB, `size` square.
/// - `GET /v1/local/spectrum`: an event stream of the live levels, while it is held.
///
/// Pages, menus and actions are all plain JSON: the client draws and sends them back, and
/// knows nothing of how a page is made.
@MainActor
enum LocalAPI {
    static var app: AppState?
    /// Opens the window on a route (nil for where it was): set by the desktop app.
    static var openWindow: (@MainActor (String?) -> Void)?

    static func install(_ app: AppState, openWindow: @escaping @MainActor (String?) -> Void) {
        self.app = app
        self.openWindow = openWindow
        RemoteControlServer.shared.localRoute = { request, connection in
            handle(request, on: connection)
        }
        LocalEvents.start(app)
    }

    private static func handle(_ request: HTTPServer.Request, on connection: HTTPConnection) -> Bool {
        guard request.path.hasPrefix("/v1/local/") else { return false }
        guard let app else { connection.respond(503); return true }
        // The downloads' folders follow the catalog only once something shows them.
        app.downloadFolders.activate()
        let rest = request.path.dropFirst("/v1/local/".count).split(separator: "/").map(String.init)
        let body = (try? JSONDecoder().decode(JSON.self, from: request.body)) ?? .object([:])
        switch (request.method, rest.first ?? "") {
        case ("POST", "page"):
            let route = body["route"]?.string ?? "home"
            Task { @MainActor in
                let page = await LocalPages.page(Route(route), app: app, ask: body)
                connection.respond(200, json: encode(page))
            }
        case ("POST", "menu"):
            Task { @MainActor in
                let actions = await LocalMenus.menu(for: body, app: app)
                connection.respond(200, json: encode(actions))
            }
        case ("POST", "do"):
            Task { @MainActor in
                let done = await LocalActions.perform(body, app: app)
                connection.respond(done.ok ? 200 : 409, json: encode(done))
            }
        case ("GET", "art"):
            guard rest.count == 3, let size = Int(rest[2]), (8...600).contains(size) else {
                connection.respond(400)
                return true
            }
            Task { @MainActor in
                guard let pixels = await LocalArt.pixels(app, coverArt: rest[1], size: size) else {
                    return connection.respond(404)
                }
                connection.respond(200, body: pixels, contentType: "application/x-rgb24",
                                   headers: ["X-Width": "\(size)", "X-Height": "\(size)"])
            }
        case ("GET", "spectrum"):
            LocalSpectrum.follow(app, on: connection)
        default:
            connection.respond(404)
        }
        return true
    }

    /// The window's page for a route, for Open in the Window.
    static func destination(_ route: Route) -> Destination? {
        switch route.head {
        case "album": return route.part(1).map { .album(AlbumRef(id: $0, name: "")) }
        case "artist": return route.part(1).map { .artist(ArtistRef(id: $0, name: "")) }
        case "playlist": return route.part(1).map { .playlist(PlaylistRef(id: $0, name: "")) }
        case "genre": return route.part(1).map { .genre($0) }
        case "stats": return .stats
        case "rank": return .rank(.all)
        case "downloads": return .downloads
        case "settings": return .settings
        case "stations": return .stations
        case "mixes": return .dailyMixes
        case "mix": return route.part(1).map { .dailyMix($0) }
        default: return nil
        }
    }

    static func encode<Value: Encodable>(_ value: Value) -> Data {
        (try? JSONEncoder().encode(value)) ?? Data("{}".utf8)
    }

    // MARK: - What pages showed

    /// The songs each list on a page showed, by `LocalRow.list`: what playing from a row,
    /// or a row's menu, acts on. The newest hundred lists are kept.
    private static var lists: [String: [Song]] = [:]
    private static var listOrder: [String] = []
    /// Every song a page has shown, by id, for an action naming one.
    private static var known: [String: Song] = [:]

    static func remember(_ songs: [Song], as key: String) {
        if lists[key] == nil { listOrder.append(key) }
        lists[key] = songs
        for song in songs { known[song.id] = song }
        while listOrder.count > 100 {
            lists[listOrder.removeFirst()] = nil
        }
        if known.count > 20_000 { known = Dictionary(uniqueKeysWithValues: lists.values.joined().map { ($0.id, $0) }) }
    }

    static func remembered(_ key: String) -> [Song]? { lists[key] }

    /// Songs by id: those pages have shown, then the server for the rest.
    static func songs(_ ids: [String], app: AppState) async -> [Song] {
        var found: [Song] = []
        for id in ids {
            if let song = known[id] ?? app.player.queue.tracks.first(where: { $0.id == id }) {
                found.append(song)
            } else if let song = try? await app.client.song(id: id) {
                known[id] = song
                found.append(song)
            }
        }
        return found
    }
}

// MARK: - JSON

/// Any JSON value: requests and actions are read without a type for each.
enum JSON: Codable, Sendable, Equatable {
    case null, bool(Bool), number(Double), string(String), array([JSON]), object([String: JSON])

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() { self = .null }
        else if let value = try? container.decode(Bool.self) { self = .bool(value) }
        else if let value = try? container.decode(Double.self) { self = .number(value) }
        else if let value = try? container.decode(String.self) { self = .string(value) }
        else if let value = try? container.decode([JSON].self) { self = .array(value) }
        else { self = .object(try container.decode([String: JSON].self)) }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .null: try container.encodeNil()
        case let .bool(value): try container.encode(value)
        case let .number(value): try container.encode(value)
        case let .string(value): try container.encode(value)
        case let .array(value): try container.encode(value)
        case let .object(value): try container.encode(value)
        }
    }

    subscript(key: String) -> JSON? {
        if case let .object(fields) = self { return fields[key] }
        return nil
    }

    var string: String? {
        switch self {
        case let .string(value): return value
        case let .number(value): return value == value.rounded() ? String(Int(value)) : String(value)
        default: return nil
        }
    }

    var double: Double? {
        switch self {
        case let .number(value): return value
        case let .string(value): return Double(value)
        case let .bool(value): return value ? 1 : 0
        default: return nil
        }
    }

    var int: Int? { double.map { Int($0) } }

    var bool: Bool? {
        switch self {
        case let .bool(value): return value
        case let .number(value): return value != 0
        case let .string(value): return ["1", "true", "on", "yes"].contains(value.lowercased())
        default: return nil
        }
    }

    var strings: [String]? {
        if case let .array(values) = self { return values.compactMap(\.string) }
        if let single = string { return [single] }
        return nil
    }

    var isNull: Bool { self == .null }
}

extension JSON: ExpressibleByStringLiteral, ExpressibleByBooleanLiteral, ExpressibleByIntegerLiteral,
    ExpressibleByFloatLiteral, ExpressibleByArrayLiteral, ExpressibleByDictionaryLiteral {
    init(stringLiteral value: String) { self = .string(value) }
    init(booleanLiteral value: Bool) { self = .bool(value) }
    init(integerLiteral value: Int) { self = .number(Double(value)) }
    init(floatLiteral value: Double) { self = .number(value) }
    init(arrayLiteral elements: JSON...) { self = .array(elements) }
    init(dictionaryLiteral elements: (String, JSON)...) {
        self = .object(Dictionary(elements, uniquingKeysWith: { _, last in last }))
    }

    static func of(_ value: String?) -> JSON { value.map { .string($0) } ?? .null }
    static func of(_ value: Int?) -> JSON { value.map { .number(Double($0)) } ?? .null }
    static func of(_ value: Double?) -> JSON { value.map { .number($0) } ?? .null }
    static func of(_ values: [String]) -> JSON { .array(values.map { .string($0) }) }
}
