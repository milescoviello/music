import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Navidrome's own API, used for the one thing Subsonic cannot answer: **when**.
///
/// Subsonic exposes a `playCount` and no dates for songs — `getAlbumList2?type=recent`
/// sorts *albums* by last play and that is the whole of it. Navidrome's native API sorts
/// songs by `playDate` and returns it, which is what makes a real "recently played" list
/// and an all-time top-tracks list possible, covering **every** device and every play
/// including the ones imported from Plex.
///
/// Worth being precise about what is and is not here: Navidrome does keep a per-play
/// event log — a `scrobbles` table with a timestamp per play — but **neither API exposes
/// it**. So per-play analysis (time of day, streaks) still has to come from the app's own
/// history, while totals and last-played come from here and reach back through the whole
/// library.
///
/// A second auth scheme, unavoidably: this endpoint wants a JWT, not the salted-MD5 that
/// every Subsonic call uses.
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
        /// Its file is gone and the next full scan will drop it.
        var missing: Bool?
        var genre: String?
        var genres: [NamedItem]?

        /// What `Song.mainGenre` would say: the genre that describes it, not the first tag.
        var mainGenre: String? { MainGenre.pick(MainGenre.names(genres, first: genre)) }
    }

    /// One window onto a native-API collection, and how many rows exist behind it.
    struct Page<Element: Sendable>: Sendable {
        var items: [Element]
        /// From `X-Total-Count`, which the native API sends on every list response.
        /// Subsonic sends nothing of the kind — there the only way to learn a count is to
        /// page until it runs dry — so anything that wants to say "42 of 2,227", or to
        /// walk a collection a chunk at a time and know when to stop, comes through here.
        var total: Int
    }

    /// The window to ask for when walking a whole collection. The server honours whatever
    /// `_end` it is given — verified at 6,000 rows in a single response, with no cap and
    /// no `Content-Range` — so this is picked to keep one response to a few megabytes,
    /// not to satisfy a limit.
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
        // Navidrome returns RFC3339 with nanosecond precision, which the standard
        // strategies reject.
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

    /// Songs, sorted and filtered by the native API's own query language.
    ///
    /// `filters` goes straight through as query items: `["starred": "true"]`,
    /// `["album_id": id]`. That is the whole reason this client exists — Subsonic can
    /// neither sort songs by play date nor filter to favourites-and-sort-by-something.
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

    /// Starred tracks, least recently played first — "you loved this and have not heard it
    /// in a year", which is not answerable any other way: `getStarred2` returns favourites
    /// in no useful order and carries no play date at all.
    ///
    /// Verified against this server: `starred=true` combines with the `playDate` sort, and
    /// an ascending sort puts **never-played tracks first** — a nil date sorts before any
    /// date. That is the right order here: a favourite you have never actually played is
    /// the most forgotten thing there is.
    func forgottenFavourites(limit: Int = 50) async throws -> [Song] {
        try await songs(
            matching: ["starred": "true"],
            sortedBy: "playDate",
            ascending: true,
            limit: limit
        ).items
    }

    /// Only tracks that have actually been played; the API happily returns never-played
    /// ones otherwise, which makes a "recently played" list mostly noise.
    func recentlyPlayed(limit: Int = 25) async throws -> [Song] {
        try await songs(sortedBy: "playDate", limit: limit).items
            .filter { $0.playDate != nil && ($0.playCount ?? 0) > 0 }
    }

    func mostPlayed(limit: Int = 25) async throws -> [Song] {
        try await songs(sortedBy: "playCount", limit: limit).items
            .filter { ($0.playCount ?? 0) > 0 }
    }

    /// `mostPlayed`, with each recording once and the plays of all its copies, by title and
    /// artist: the library's two folders hold most songs twice, and the server counts each
    /// copy's plays apart. See `Charts.mergingCopies`.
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

    // MARK: - Playlist order

    /// Moves a track within a playlist.
    ///
    /// Subsonic cannot do this at all: `updatePlaylist` only appends
    /// (`songIdToAdd`) and removes by index, so the only way to reorder there is to
    /// empty the playlist and re-add it — and if the second call fails the playlist is
    /// gone. Navidrome's own API has a real move, which is why this is worth a second
    /// client.
    ///
    /// Positions are 1-based and are renumbered by the server after every move, so the
    /// caller must re-read rather than assume. `insertBefore` is the position of the track
    /// this one should land in front of; one past the end appends. Both are sent as
    /// **strings** — the endpoint rejects a JSON number outright, which is the kind of
    /// thing only a probe finds. Verified on a throwaway playlist, moves up, down and to
    /// the end.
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

    // MARK: - Plumbing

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

    /// The songs with these ids, from both libraries: a hundred per request. One the server
    /// no longer has is not in the answer.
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

    /// Which of `ids` are in library `libraryID`.
    ///
    /// For the Subsonic calls that ignore `musicFolderId`. On this server (0.64.2)
    /// `getTopSongs` and `getSimilarSongs2` answer from every library whichever folder is
    /// asked for (folder 2 got 20 of 50 top songs and 21 of 50 similar ones from folder 1),
    /// and a Subsonic song does not say which library it is in. The native API does, and
    /// takes a list of ids with a `library_id` filter: one request per hundred songs.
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

    /// Which of the albums `ids` are in library `libraryID`: an artist's page and the sonic
    /// service's similar albums span every library the artist is in.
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

    /// Query items rather than a dictionary where a key repeats: `id=…&id=…`.
    private func request<T: Decodable>(
        path: String,
        items: [URLQueryItem]
    ) async throws -> (T, HTTPURLResponse) {
        guard let credentials else { throw SubsonicClient.ClientError.notConfigured }

        // One retry after a fresh login: the JWT expires, and the only way to find out is
        // to be told 401.
        for attempt in 0..<2 {
            // `token ?? login()` reads as an autoclosure, which cannot be async.
            let bearer: String
            if let existing = token {
                bearer = existing
            } else {
                bearer = try await login()
            }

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

            let started = Date.now
            let (data, response) = try await session.fetch(request)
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

            // Every response carries a freshly issued JWT. Adopting it means a long-lived
            // session slides forward instead of hitting the 401 path days later.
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
    /// As `Song.allTimePlays`: the whole history's plays of this recording, or the server's
    /// count for this copy where that says more.
    var allTimePlays: Int {
        max(SharedPlayCounts.shared.read().of(title: title, artist: artist), playCount ?? 0)
    }
}
