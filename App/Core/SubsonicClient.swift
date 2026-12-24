import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

actor SubsonicClient {
    struct Credentials: Codable, Equatable, Sendable {
        var baseURL: URL
        var username: String
        var password: String
    }

    enum ClientError: LocalizedError {
        case notConfigured
        case server(String)
        /// The server answered, with a Subsonic error: this request was refused -- an id
        /// it no longer has, say -- not the network or the server being down. Kept apart
        /// from `server`, which also covers a reply that is not the server's at all (a
        /// captive portal's page), so the outbox can tell one bad item from no server.
        case rejected(String)
        case transport(String)
        /// Sent, but no answer came back: a timeout, or the connection dropped. Unlike
        /// `transport`, the server may have acted on it, so a play sent again could count
        /// twice.
        case unanswered(String)

        var errorDescription: String? {
            switch self {
            case .notConfigured: return "No server configured."
            case let .server(message), let .rejected(message): return message
            case let .transport(message), let .unanswered(message): return message
            }
        }

        /// Transport failures mean "the server was unreachable", which is what
        /// offline detection keys on. A server *error* means we reached it fine.
        var isTransport: Bool {
            switch self {
            case .transport, .unanswered: return true
            default: return false
            }
        }

        var isUnanswered: Bool {
            if case .unanswered = self { return true }
            return false
        }

        static func network(_ error: any Error) -> ClientError {
            let code = (error as NSError).code
            let unanswered = code == NSURLErrorTimedOut || code == NSURLErrorNetworkConnectionLost
            return unanswered ? .unanswered(error.localizedDescription) : .transport(error.localizedDescription)
        }
    }

    private let session: URLSession
    private let decoder = JSONDecoder()
    private var onAnswer: (@Sendable (Date) -> Void)?

    func setOnAnswer(_ hook: @escaping @Sendable (Date) -> Void) {
        onAnswer = hook
    }

    /// `confirmed`: the quick question itself went unanswered (`ping(timeout:)`). Any other request
    /// can go unanswered on its own -- one song whose file the server hangs reading -- while the
    /// server answers everything else: only a reason to ask the quick question.
    private var onSilence: (@Sendable (_ confirmed: Bool) -> Void)?

    func setOnSilence(_ hook: @escaping @Sendable (_ confirmed: Bool) -> Void) {
        onSilence = hook
    }
    private var credentials: Credentials?

    init() {
        let configuration = URLSessionConfiguration.default
        // The default 60s timeout is why offline apps feel broken: every tap hangs
        // for a minute before falling back. Offline detection is only as fast as
        // the failure, and this server is on the LAN.
        configuration.timeoutIntervalForRequest = 8
        #if canImport(Darwin)
        configuration.waitsForConnectivity = false
        #endif
        session = URLSession(configuration: configuration)
    }

    func configure(_ credentials: Credentials?) {
        self.credentials = credentials
    }

    func makeSigner() -> SubsonicSigner? {
        credentials.map(SubsonicSigner.init(credentials:))
    }

    private func dataURL(
        _ endpoint: String,
        _ query: [String: String?] = [:],
        _ repeated: [URLQueryItem] = []
    ) throws -> URL {
        guard let credentials else { throw ClientError.notConfigured }

        let salt = SubsonicAuth.makeSalt()
        let url = SubsonicAuth.buildURL(
            baseURL: credentials.baseURL,
            endpoint: endpoint,
            username: credentials.username,
            token: SubsonicAuth.token(password: credentials.password, salt: salt),
            salt: salt,
            query: query,
            repeated: repeated
        )

        guard let url else { throw ClientError.notConfigured }
        return url
    }

    private func fetch(
        _ endpoint: String,
        _ query: [String: String?],
        _ repeated: [URLQueryItem] = []
    ) async throws -> Data {
        let url = try dataURL(endpoint, query, repeated)
        let started = Date.now
        do {
            let (data, _) = try await session.fetch(from: url)
            await Self.recordIfSlow(endpoint, bytes: data.count, since: started)
            onAnswer?(started)
            return data
        } catch {
            // Recorded rather than only thrown: most callers use `try?` so the screen
            // can fall back to cache, which means the reason would otherwise vanish.
            await Self.recordFailure(endpoint, error, since: started)
            if !Self.isCancellation(error) { onSilence?(false) }
            throw ClientError.network(error)
        }
    }

    private static func recordFailure(_ endpoint: String, _ error: any Error, since started: Date) async {
        guard !isCancellation(error) else { return }
        let elapsed = Diagnostics.duration(Date.now.timeIntervalSince(started))
        await Diagnostics.shared.record(endpoint, "\(Diagnostics.describe(error)) after \(elapsed)")
    }

    static let slowRequest: TimeInterval = 3

    static func recordIfSlow(_ endpoint: String, bytes: Int, since started: Date) async {
        let elapsed = Date.now.timeIntervalSince(started)
        guard elapsed > slowRequest else { return }
        let size = bytes >= 1_000_000 ? "\(bytes / 1_000_000) MB" : "\(max(1, bytes / 1_000)) KB"
        await Diagnostics.shared.record(endpoint, "slow: answered after \(Diagnostics.duration(elapsed)), \(size)")
    }

    /// Not a failure, so not logged as one: every queue edit made within a few seconds of the last
    /// was logged as "savePlayQueue.view: cancelled", burying the failures that matter.
    static func isCancellation(_ error: any Error) -> Bool {
        error is CancellationError || (error as NSError).code == NSURLErrorCancelled
    }

    /// Needed because `savePlayQueue` for a 292-track playlist is ~7 KB of repeated
    /// `id=` parameters, and a URL that long is not something to rely on. The server
    /// advertises the `formPost` extension, which is exactly this.
    private func post(
        _ endpoint: String,
        _ query: [String: String?],
        _ repeated: [URLQueryItem] = [],
        client: String = SubsonicAuth.clientName
    ) async throws -> Data {
        guard let credentials else { throw ClientError.notConfigured }

        let salt = SubsonicAuth.makeSalt()
        var items = [
            URLQueryItem(name: "u", value: credentials.username),
            URLQueryItem(name: "t", value: SubsonicAuth.token(
                password: credentials.password, salt: salt
            )),
            URLQueryItem(name: "s", value: salt),
            URLQueryItem(name: "v", value: SubsonicAuth.apiVersion),
            URLQueryItem(name: "c", value: client),
            URLQueryItem(name: "f", value: "json"),
        ]
        items.append(contentsOf: query.compactMap { key, value in
            value.map { URLQueryItem(name: key, value: $0) }
        })
        items.append(contentsOf: repeated)

        var components = URLComponents()
        components.queryItems = items
        guard let body = components.percentEncodedQuery.map(SubsonicAuth.encodingPlus),
              let url = URL(string: ServerRoute.shared.resolve(credentials.baseURL).absoluteString)?
                  .appendingPathComponent("rest/\(endpoint)")
        else { throw ClientError.notConfigured }

        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data(body.utf8)

        let started = Date.now
        do {
            let (data, _) = try await session.fetch(request)
            await Self.recordIfSlow(endpoint, bytes: data.count, since: started)
            onAnswer?(started)
            return data
        } catch {
            await Self.recordFailure(endpoint, error, since: started)
            if !Self.isCancellation(error) { onSilence?(false) }
            throw ClientError.network(error)
        }
    }

    func get<T: Decodable & PayloadKeyed>(
        _ endpoint: String,
        query: [String: String?] = [:],
        repeated: [URLQueryItem] = [],
        as _: T.Type
    ) async throws -> T {
        let data = try await fetch(endpoint, query, repeated)

        let envelope: SubsonicEnvelope<T>
        do {
            envelope = try decoder.decode(SubsonicEnvelope<T>.self, from: data)
        } catch {
            await Diagnostics.shared.record(endpoint, "unreadable answer, \(data.count) bytes: \(String(describing: error).prefix(300))")
            throw ClientError.server("Unexpected response from server.")
        }

        if let error = envelope.subsonicResponse.error {
            await Diagnostics.shared.record(endpoint, "refused: \(error.message)")
            throw ClientError.rejected(error.message)
        }
        guard let payload = envelope.subsonicResponse.payload else {
            throw ClientError.server("Server returned no data.")
        }
        return payload
    }

    private func status(of data: Data, from endpoint: String) async throws -> SubsonicStatus {
        guard let decoded = try? decoder.decode(SubsonicStatus.self, from: data) else {
            await Diagnostics.shared.record(endpoint, "unreadable answer, \(data.count) bytes")
            throw ClientError.server("Unexpected response from server.")
        }
        if let error = decoded.subsonicResponse.error {
            await Diagnostics.shared.record(endpoint, "refused: \(error.message)")
            throw ClientError.rejected(error.message)
        }
        return decoded
    }

    private func perform(
        _ endpoint: String,
        query: [String: String?] = [:],
        repeated: [URLQueryItem] = []
    ) async throws {
        let data = try await fetch(endpoint, query, repeated)

        let decoded = try await status(of: data, from: endpoint)
        guard decoded.subsonicResponse.status == "ok" else {
            throw ClientError.server("Server rejected the request.")
        }
    }

    func ping() async throws {
        try await perform("ping.view")
    }

    func ping(timeout: TimeInterval) async throws {
        var request = URLRequest(url: try dataURL("ping.view"))
        request.timeoutInterval = timeout
        let started = Date.now
        do {
            _ = try await session.fetch(request)
            onAnswer?(started)
        } catch {
            if !Self.isCancellation(error) { onSilence?(true) }
            throw ClientError.network(error)
        }
    }

    /// A Subsonic answer, not just any: on a stranger's network the address set up can belong to
    /// something else.
    func answers(at host: String, timeout: TimeInterval) async -> Bool {
        guard let credentials else { return false }
        let salt = SubsonicAuth.makeSalt()
        guard let url = SubsonicAuth.buildURL(
            baseURL: ServerRoute.url(credentials.baseURL, at: host), endpoint: "ping.view",
            username: credentials.username, token: SubsonicAuth.token(password: credentials.password, salt: salt),
            salt: salt, query: [:], routed: false
        ) else { return false }
        var request = URLRequest(url: url)
        request.timeoutInterval = timeout
        guard let answer = try? await session.fetch(request) else { return false }
        return String(decoding: answer.0.prefix(200), as: UTF8.self).contains("subsonic-response")
    }

    func musicFolders() async throws -> [MusicFolder] {
        try await get("getMusicFolders.view", as: MusicFolders.self).musicFolder ?? []
    }

    func star(id: String, kind: StarKind = .song) async throws {
        try await perform("star.view", query: [kind.parameter: id])
    }

    func unstar(id: String, kind: StarKind = .song) async throws {
        try await perform("unstar.view", query: [kind.parameter: id])
    }

    func setRating(id: String, rating: Int) async throws {
        try await perform("setRating.view", query: ["id": id, "rating": String(rating)])
    }

    /// `time` is epoch milliseconds of the *listen*, not of the request, so a
    /// scrobble flushed from the outbox days later is still recorded correctly.
    func scrobble(id: String, submission: Bool, at listenedAt: Date? = nil) async throws {
        guard !TestCopy.isOn else { return }
        try await perform(
            "scrobble.view",
            query: [
                "id": id,
                "submission": submission ? "true" : "false",
                "time": listenedAt.map { String(Int($0.timeIntervalSince1970 * 1000)) },
            ]
        )
    }

    func createPlaylist(name: String, songIDs: [String] = []) async throws -> Playlist {
        try await get(
            "createPlaylist.view",
            query: ["name": name],
            repeated: songIDs.map { URLQueryItem(name: "songId", value: $0) },
            as: CreatedPlaylist.self
        ).playlist
    }

    func addToPlaylist(id: String, songIDs: [String]) async throws {
        guard !songIDs.isEmpty else { return }
        try await perform(
            "updatePlaylist.view",
            query: ["playlistId": id],
            repeated: songIDs.map { URLQueryItem(name: "songIdToAdd", value: $0) }
        )
    }

    /// Indices are positions in the playlist as the server currently has it, so they
    /// are only valid against a freshly fetched copy.
    func removeFromPlaylist(id: String, indices: [Int]) async throws {
        guard !indices.isEmpty else { return }
        try await perform(
            "updatePlaylist.view",
            query: ["playlistId": id],
            repeated: indices.map {
                URLQueryItem(name: "songIndexToRemove", value: String($0))
            }
        )
    }

    func renamePlaylist(id: String, name: String, comment: String? = nil) async throws {
        try await perform(
            "updatePlaylist.view",
            query: ["playlistId": id, "name": name, "comment": comment]
        )
    }

    func deletePlaylist(id: String) async throws {
        try await perform("deletePlaylist.view", query: ["id": id])
    }

    func savedQueue() async throws -> SavedQueue {
        try await get("getPlayQueue.view", as: SavedQueue.self)
    }

    /// `position` is milliseconds into the current track, which is the unit Subsonic
    /// uses here even though `scrobble` uses seconds.
    func saveQueue(songIDs: [String], currentID: String?, positionMilliseconds: Int, client: String) async throws {
        guard !songIDs.isEmpty else { return }

        let data = try await post(
            "savePlayQueue.view",
            [
                "current": currentID,
                "position": String(max(0, positionMilliseconds)),
            ],
            songIDs.map { URLQueryItem(name: "id", value: $0) },
            client: client
        )
        _ = try await status(of: data, from: "savePlayQueue.view")
    }

    func bookmarks() async throws -> [Bookmark] {
        try await get("getBookmarks.view", as: BookmarkList.self).bookmark ?? []
    }

    func createBookmark(
        id: String,
        positionMilliseconds: Int,
        comment: String? = nil
    ) async throws {
        guard !TestCopy.isOn else { return }
        try await perform(
            "createBookmark.view",
            query: [
                "comment": comment,
                "id": id,
                "position": String(max(0, positionMilliseconds)),
            ]
        )
    }

    func deleteBookmark(id: String) async throws {
        guard !TestCopy.isOn else { return }
        try await perform("deleteBookmark.view", query: ["id": id])
    }

    func nowPlaying() async throws -> [NowPlayingEntry] {
        try await get("getNowPlaying.view", as: NowPlayingList.self).entry ?? []
    }

    func scanStatus() async throws -> ScanStatus {
        try await get("getScanStatus.view", as: ScanStatus.self)
    }

    @discardableResult
    func startScan() async throws -> ScanStatus {
        try await get("startScan.view", as: ScanStatus.self)
    }

    enum StarKind: Sendable {
        case song, album, artist

        /// Stable name for persistence. Distinct from `parameter`, which is the query
        /// key the API wants -- those must not be conflated, because renaming one to
        /// suit the other would silently break stored outbox entries.
        var parameterName: String {
            switch self {
            case .song: return "song"
            case .album: return "album"
            case .artist: return "artist"
            }
        }

        var parameter: String {
            switch self {
            case .song: return "id"
            case .album: return "albumId"
            case .artist: return "artistId"
            }
        }
    }
}
