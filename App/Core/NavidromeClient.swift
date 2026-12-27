import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

actor NavidromeClient {
    struct Song: Decodable, Sendable, Identifiable {
        let id: String
        let title: String
        var album: String?
        var albumId: String?
        var artist: String?
        var artistId: String?
        var albumArtistId: String?
        var playCount: Int?
        var playDate: Date?
        var starred: Bool?
        var rating: Int?
        var duration: Double?
        var missing: Bool?
        var genre: String?
        var genres: [NamedItem]?

        var mainGenre: String? { MainGenre.pick(MainGenre.names(genres, first: genre)) }
    }

    struct Page<Element: Sendable>: Sendable {
        var items: [Element]
        var total: Int
    }

    /// The server has no cap of its own: this keeps one response to a few megabytes.
    static let pageSize = 1_000

    private var credentials: SubsonicClient.Credentials?
    private var token: String?
    private let session: URLSession
    private let decoder: JSONDecoder

    init() {
        let configuration = URLSessionConfiguration.default
        configuration.timeoutIntervalForRequest = 10
        session = URLSession(configuration: configuration)

        decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .custom { decoder in
            let text = try decoder.singleValueContainer().decode(String.self)
            guard let date = ServerDate.parse(text) else {
                throw DecodingError.dataCorrupted(.init(
                    codingPath: decoder.codingPath,
                    debugDescription: "Unrecognised date: \(text)"
                ))
            }
            return date
        }
    }

    func configure(_ credentials: SubsonicClient.Credentials?) {
        self.credentials = credentials
        token = nil
    }

    func dropConnections() async {
        await session.flush()
    }

    func songs(
        matching filters: [String: String] = [:],
        sortedBy field: String,
        ascending: Bool = false,
        start: Int = 0,
        limit: Int = 25
    ) async throws -> Page<Song> {
        var query = filters
        query["_sort"] = field
        query["_order"] = ascending ? "ASC" : "DESC"
        query["_start"] = String(start)
        query["_end"] = String(start + limit)

        let (items, response): ([Song], HTTPURLResponse) = try await request(
            path: "api/song", query: query
        )
        return Page(items: items, total: Self.total(from: response) ?? items.count)
    }

    /// A nil date sorts before any other, so favourites never played come first.
    func forgottenFavourites(limit: Int = 50) async throws -> [Song] {
        try await songs(
            matching: ["starred": "true"],
            sortedBy: "playDate",
            ascending: true,
            limit: limit
        ).items
    }

    func recentlyPlayed(limit: Int = 25) async throws -> [Song] {
        try await songs(sortedBy: "playDate", limit: limit).items
            .filter { $0.playDate != nil && ($0.playCount ?? 0) > 0 }
    }

    func mostPlayed(limit: Int = 25) async throws -> [Song] {
        try await songs(sortedBy: "playCount", limit: limit).items
            .filter { ($0.playCount ?? 0) > 0 }
    }

    func mostPlayedRecordings(limit: Int = 25) async throws -> [Song] {
        let counted = try await mostPlayed(limit: limit * 4)
        let merged = Charts.mergingCopies(
            counted,
            key: { "\(SearchRanking.normalised($0.title))\u{1F}\(SearchRanking.normalised($0.artist ?? ""))" },
            plays: { $0.playCount ?? 0 },
            setPlays: { $0.playCount = $1 }
        )
        return Array(merged.prefix(limit))
    }

    /// Subsonic can only reorder by emptying the playlist and adding it again: if the second call fails, the
    /// playlist is gone. Positions are renumbered by the server after every move, so the caller must re-read.
    func movePlaylistTrack(
        playlistID: String,
        from position: Int,
        insertBefore target: Int
    ) async throws {
        guard let credentials else { throw SubsonicClient.ClientError.notConfigured }

        for attempt in 0..<2 {
            let bearer: String
            if let existing = token {
                bearer = existing
            } else {
                bearer = try await login()
            }

            let url = ServerRoute.shared.resolve(credentials.baseURL)
                .appendingPathComponent("api/playlist/\(playlistID)/tracks/\(position)")

            var request = URLRequest(url: url)
            request.httpMethod = "PUT"
            request.setValue("Bearer \(bearer)", forHTTPHeaderField: "x-nd-authorization")
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            // The server refuses a JSON number here.
            request.httpBody = try? JSONSerialization.data(
                withJSONObject: ["insert_before": String(target)]
            )

            let (_, response) = try await session.fetch(request)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0

            if status == 401, attempt == 0 {
                token = nil
                continue
            }
            guard (200...299).contains(status) else {
                throw SubsonicClient.ClientError.server("The server replied \(status).")
            }
            return
        }

        throw SubsonicClient.ClientError.server("The server would not authenticate.")
    }

    private func login() async throws -> String {
        guard let credentials else { throw SubsonicClient.ClientError.notConfigured }

        var request = URLRequest(
            url: ServerRoute.shared.resolve(credentials.baseURL).appendingPathComponent("auth/login")
        )
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONSerialization.data(withJSONObject: [
            "username": credentials.username,
            "password": credentials.password,
        ])

        let (data, response) = try await session.fetch(request)
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let token = object["token"] as? String
        else {
            throw SubsonicClient.ClientError.server("The server rejected the login.")
        }

        self.token = token
        return token
    }

    private static func total(from response: HTTPURLResponse) -> Int? {
        response.value(forHTTPHeaderField: "X-Total-Count").flatMap(Int.init)
    }

    func songs(ids: [String]) async throws -> [Song] {
        let unique = Array(Set(ids))
        var found: [Song] = []
        for start in stride(from: 0, to: unique.count, by: 100) {
            let chunk = unique[start..<min(start + 100, unique.count)]
            let items = chunk.map { URLQueryItem(name: "id", value: $0) } + [
                URLQueryItem(name: "_start", value: "0"),
                URLQueryItem(name: "_end", value: String(chunk.count)),
            ]
            let (rows, _): ([Song], HTTPURLResponse) = try await request(path: "api/song", items: items)
            found += rows
        }
        return found
    }

    func songIDs(_ ids: [String], inLibrary libraryID: Int) async throws -> Set<String> {
        struct Row: Decodable { let id: String }
        let unique = Array(Set(ids))
        var found: Set<String> = []
        for start in stride(from: 0, to: unique.count, by: 100) {
            let chunk = unique[start..<min(start + 100, unique.count)]
            let items = chunk.map { URLQueryItem(name: "id", value: $0) } + [
                URLQueryItem(name: "library_id", value: String(libraryID)),
                URLQueryItem(name: "_start", value: "0"),
                URLQueryItem(name: "_end", value: String(chunk.count)),
            ]
            let (rows, _): ([Row], HTTPURLResponse) = try await request(path: "api/song", items: items)
            found.formUnion(rows.map(\.id))
        }
        return found
    }

    func albumIDs(_ ids: [String], inLibrary libraryID: Int) async throws -> Set<String> {
        struct Row: Decodable { let id: String }
        let unique = Array(Set(ids))
        var found: Set<String> = []
        for start in stride(from: 0, to: unique.count, by: 100) {
            let chunk = unique[start..<min(start + 100, unique.count)]
            let items = chunk.map { URLQueryItem(name: "id", value: $0) } + [
                URLQueryItem(name: "library_id", value: String(libraryID)),
                URLQueryItem(name: "_start", value: "0"),
                URLQueryItem(name: "_end", value: String(chunk.count)),
            ]
            let (rows, _): ([Row], HTTPURLResponse) = try await request(path: "api/album", items: items)
            found.formUnion(rows.map(\.id))
        }
        return found
    }

    private func request<T: Decodable>(path: String, query: [String: String]) async throws -> T {
        let (decoded, _): (T, HTTPURLResponse) = try await request(path: path, query: query)
        return decoded
    }

    private func request<T: Decodable>(
        path: String,
        query: [String: String]
    ) async throws -> (T, HTTPURLResponse) {
        try await request(path: path, items: query.map { URLQueryItem(name: $0.key, value: $0.value) })
    }

    private func request<T: Decodable>(
        path: String,
        items: [URLQueryItem]
    ) async throws -> (T, HTTPURLResponse) {
        guard let credentials else { throw SubsonicClient.ClientError.notConfigured }

        for attempt in 0..<2 {
            // `token ?? login()` reads as an autoclosure, which cannot be async.
            let bearer: String
            if let existing = token {
                bearer = existing
            } else {
                bearer = try await login()
            }

            let started = Date.now
            let (data, response) = try await ServerRoute.shared.read { [session] in
                var components = URLComponents(
                    url: ServerRoute.shared.resolve(credentials.baseURL).appendingPathComponent(path),
                    resolvingAgainstBaseURL: false
                )
                components?.queryItems = items
                guard let url = components?.url else {
                    throw SubsonicClient.ClientError.notConfigured
                }
                var request = URLRequest(url: url)
                request.setValue("Bearer \(bearer)", forHTTPHeaderField: "x-nd-authorization")
                return try await session.fetch(request)
            }
            await SubsonicClient.recordIfSlow(path, bytes: data.count, since: started)
            guard let http = response as? HTTPURLResponse else {
                throw SubsonicClient.ClientError.transport("No response from the server.")
            }

            if http.statusCode == 401, attempt == 0 {
                token = nil
                continue
            }

            guard http.statusCode == 200 else {
                throw SubsonicClient.ClientError.server("The server replied \(http.statusCode).")
            }

            if let refreshed = http.value(forHTTPHeaderField: "x-nd-authorization"),
               !refreshed.isEmpty {
                token = refreshed
            }

            return (try decoder.decode(T.self, from: data), http)
        }

        throw SubsonicClient.ClientError.server("The server would not authenticate.")
    }
}

extension NavidromeClient.Song {
    var allTimePlays: Int {
        max(SharedPlayCounts.shared.read().of(title: title, artist: artist), playCount ?? 0)
    }
}
