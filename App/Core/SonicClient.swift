import Foundation
#if canImport(FoundationNetworking)
// Linux keeps URLSession here; only the test package ever builds there.
import FoundationNetworking
#endif

/// Every call is optional by design: a track not analysed yet answers 404, which is nil
/// here, and a service that cannot be reached is an error the caller treats as "use what
/// Navidrome has instead".
struct SonicClient: Sendable {
    struct Configuration: Codable, Equatable, Sendable {
        var baseURL: URL
        /// Sent as `X-Sonic-Token` when set. The service is LAN-only; this is for a host
        /// that wants one anyway.
        var token: String?

        static let port = 8650

        static func beside(_ server: URL) -> Configuration? {
            guard var parts = URLComponents(url: server, resolvingAgainstBaseURL: false), parts.host != nil else { return nil }
            parts.port = port
            parts.path = ""
            parts.query = nil
            parts.fragment = nil
            return parts.url.map { Configuration(baseURL: $0) }
        }

        static let unconfigured = Configuration(baseURL: URL(string: "http://localhost:8650")!)
    }

    struct Status: Decodable, Equatable, Sendable {
        let tracks: Int
        let analysed: Int
        let analysing: Bool
        let model: String
        let version: Int
        var alsoAt: [String]?
    }

    /// Momentary loudness (BS.1770, 400 ms windows) through the whole track, in LUFS,
    /// floored at −40 — Plex's `/levels`. `hop` is the seconds between readings *before*
    /// subsampling; with `points` asked for, the readings are that many bucket means.
    struct Levels: Decodable, Equatable, Sendable {
        let id: String
        let hop: Double
        let levels: [Float]
    }

    struct Neighbour: Decodable, Equatable, Sendable {
        let id: String
        let distance: Double
    }

    private struct Items: Decodable {
        let items: [Neighbour]
    }

    struct LyricHit: Decodable, Equatable, Sendable {
        let id: String
        let title: String
        let artist: String
        let line: String
        /// 4 the phrase in one line, 3 across two, 2 every word in one, 1 in the song.
        let score: Int
        let at: Int?
    }

    private struct LyricHits: Decodable {
        let items: [LyricHit]
    }

    private struct Kept: Decodable {
        let name: String
    }

    var configuration: Configuration
    var session: URLSession = .shared

    func status() async throws -> Status {
        try await get("v1/status", as: Status.self)
    }

    func levels(songID: String, points: Int = 128) async throws -> Levels? {
        try await getIfPresent("v1/tracks/\(songID)/levels", ["points": String(points)], as: Levels.self)
    }

    func allLevels(songID: String) async throws -> Levels? {
        try await levels(songID: songID, points: 0)
    }

    func similarTracks(to songID: String, limit: Int = 50, excludingArtist: Bool = false) async throws -> [Neighbour] {
        try await items("v1/tracks/\(songID)/similar", ["limit": String(limit), "exclude_artist": excludingArtist ? "1" : "0"])
    }

    func distantTracks(from songID: String, limit: Int = 50) async throws -> [Neighbour] {
        try await items("v1/tracks/\(songID)/distant", ["limit": String(limit)])
    }

    func similarAlbums(to albumID: String, limit: Int = 20) async throws -> [Neighbour] {
        try await items("v1/albums/\(albumID)/similar", ["limit": String(limit)])
    }

    func similarArtists(to artistID: String, limit: Int = 20) async throws -> [Neighbour] {
        try await items("v1/artists/\(artistID)/similar", ["limit": String(limit)])
    }

    func path(from start: String, to end: String, steps: Int = 10) async throws -> [Neighbour] {
        try await items("v1/path", ["from": start, "to": end, "steps": String(steps)])
    }

    func radio(seeds: [String], excluding: [String] = [], limit: Int = 25) async throws -> [Neighbour] {
        try await items("v1/radio", [
            "seed": seeds.joined(separator: ","),
            "exclude": excluding.joined(separator: ","),
            "limit": String(limit),
        ])
    }

    func tagged(_ tag: String, limit: Int = 100) async throws -> [Neighbour] {
        try await items("v1/tags/\(tag)/tracks", ["limit": String(limit)])
    }

    /// Songs whose stored lyrics have a line like `query`, best first: the service reads
    /// them from Navidrome's database, so this is one request rather than one per track.
    /// Empty from a service too old to have the endpoint, which answers 404.
    func lyricSearch(_ query: String, limit: Int = 20) async throws -> [LyricHit] {
        try await getIfPresent("v1/lyrics/search", ["q": query, "limit": String(limit)], as: LyricHits.self)?.items ?? []
    }

    /// Songs to point plays at by hand: old song id → new, for the ones the history repair
    /// cannot find by name (a translated title, the artist in another script). Kept on the
    /// server in `data/history-links.json`. Empty from a service too old to have them.
    func historyLinks() async throws -> [String: String] {
        try await getIfPresent("v1/history/links", [:], as: HistoryLinks.self)?.links ?? [:]
    }

    private struct HistoryLinks: Decodable {
        var links: [String: String]
    }

    struct ServerPlay: Decodable, Sendable {
        var id: String
        var at: Double
        var songID: String
        var title: String
        var artist: String
        var album: String
        var albumID: String?
        var artistID: String?
        var coverArt: String?
        var duration: Int
        var genres: [String]
    }

    struct ServerPlays: Decodable, Sendable {
        var plays: [ServerPlay]
        /// The cursor for the next page: a row of the log, not a time.
        var after: Int
        var more: Bool
    }

    func serverPlays(after: Int, user: String) async throws -> ServerPlays? {
        try await getIfPresent("v1/history/plays", ["after": String(after), "user": user], as: ServerPlays.self)
    }

    struct ServerPlaysSummary: Decodable, Sendable {
        var plays: Int
        var seconds: Int
        var first: Double?
        var last: Double?
        /// The newest row: past it, the copy has not read yet.
        var lastRow: Int
    }

    func serverPlaysSummary(user: String) async throws -> ServerPlaysSummary? {
        try await getIfPresent("v1/history/summary", ["user": user], as: ServerPlaysSummary.self)
    }

    struct HistoryImport: Decodable, Sendable {
        var source: String
        var plays: Int
        var matched: Int
        var added: Int
        var first: Double?
        var last: Double?
    }

    struct Standing: Decodable, Sendable, Identifiable, Equatable {
        var name: String
        var plays: Int
        var listeners: Int?
        var averagePlays: Double?
        var times: Double?
        var topPercent: Double?
        /// True when you outplay one of their listed top listeners, so the rank is known; false
        /// when it is estimated from the spread of everyone's plays.
        var exact: Bool?
        var rank: Int?
        var id: String { name }
    }

    /// `ids` in Smooth Shuffle's order: each next song the best fit, by tempo, key, loudness
    /// and sound, for the one before (the service's `smooth`). `start` stays first. Nil from
    /// a service too old to know.
    func smooth(_ ids: [String], start: String?) async throws -> [String]? {
        struct Body: Encodable { var ids: [String]; var start: String? }
        struct Answer: Decodable { var ids: [String] }
        let (data, status) = try await post("v1/smooth", Body(ids: ids, start: start), timeout: 30)
        guard (200...299).contains(status) else { return nil }
        return try JSONDecoder().decode(Answer.self, from: data).ids
    }

    /// Your top artists, most played first, as `(name, plays)`: each one's standing. Empty from a
    /// service too old to know, or when ListenBrainz could not be reached.
    /// `range`: ListenBrainz's span, all time when nil; Wrapped asks for its year's
    /// (`Recap.listenBrainzRange`).
    func standing(_ artists: [(name: String, plays: Int)], range: String? = nil) async throws -> [Standing] {
        struct Artist: Encodable { var name: String; var plays: Int }
        struct Body: Encodable { var artists: [Artist]; var range: String? }
        struct Answer: Decodable { var items: [Standing] }
        let (data, status) = try await post("v1/standing", Body(artists: artists.map { Artist(name: $0.name, plays: $0.plays) }, range: range),
                                            timeout: 60)
        guard (200...299).contains(status) else { return [] }
        return try JSONDecoder().decode(Answer.self, from: data).items
    }

    /// A year's Audio Twin and Wrapped Party (the service's `twin`), from that year's top
    /// artists, most played first. Nil from a service too old to know. The first ask for a
    /// year takes half a minute, while ListenBrainz is read.
    func company(year: Int, artists: [(name: String, plays: Int)]) async throws -> Recap.Company? {
        struct Artist: Encodable { var name: String; var plays: Int }
        struct Body: Encodable { var year: Int; var artists: [Artist] }
        let (data, status) = try await post("v1/twin", Body(year: year, artists: artists.map { Artist(name: $0.name, plays: $0.plays) }),
                                            timeout: 120)
        guard (200...299).contains(status) else { return nil }
        return try JSONDecoder().decode(Recap.Company.self, from: data)
    }

    #if os(iOS)
    /// Hands a Spotify, YouTube (Google Takeout) or Apple Music (Apple data export) history to the
    /// service, which reads it into the shared play log; every app then takes it in as it takes
    /// another device's plays. The file goes as it is, zip or not, streamed from disk: an Apple
    /// export can be hundreds of megabytes. A file the service cannot read comes back as
    /// `SonicError.refused` with what it said.
    func importHistory(file: URL) async throws -> HistoryImport {
        guard let url = url("v1/history/import") else { throw SonicError.badURL }
        var request = URLRequest(url: url, timeoutInterval: 900)
        request.httpMethod = "POST"
        authorise(&request)
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        request.setValue(file.lastPathComponent.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed),
                         forHTTPHeaderField: "X-File-Name")
        let (data, response) = try await session.loggedUpload(for: request, fromFile: file)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(status) else {
            let said = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
            throw SonicError.refused(said ?? "the service answered \(status)")
        }
        return try JSONDecoder().decode(HistoryImport.self, from: data)
    }
    #endif

    /// Hands a Send Logs report to the service, which keeps it as a file in its `data/logs`
    /// on the server. Returns the file's name. A service too old to take one answers 404.
    func sendLogs(_ text: String, source: String) async throws -> String {
        guard let request = logsRequest(text, source: source) else { throw SonicError.badURL }
        let (data, response) = try await session.fetch(request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(status) else { throw SonicError.status(status) }
        return (try? JSONDecoder().decode(Kept.self, from: data))?.name ?? ""
    }

    /// What the app sends by itself every 15 minutes (`AutoLogs`), added to the day's file
    /// for this device on the server.
    func sendAutoLogs(_ text: String, source: String) async throws {
        guard let request = logsRequest(text, source: source, to: "v1/logs/auto") else { throw SonicError.badURL }
        let (_, response) = try await session.fetch(request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(status) else { throw SonicError.status(status) }
    }

    func logsRequest(_ text: String, source: String, to path: String = "v1/logs") -> URLRequest? {
        guard let url = url(path) else { return nil }
        var request = URLRequest(url: url, timeoutInterval: 20)
        request.httpMethod = "POST"
        request.httpBody = Data(text.utf8)
        request.setValue("text/plain; charset=utf-8", forHTTPHeaderField: "Content-Type")
        request.setValue(source, forHTTPHeaderField: "X-Log-Source")
        authorise(&request)
        return request
    }

    private struct LyricLines: Encodable {
        var lines: [String]
        var language: String?
        var id: String?
        /// A translation already made or a 404: nothing started (`translate(madeOnly:)`).
        var made_only: Bool?
    }

    private struct ReadingLines: Decodable {
        var lines: [[Romanizer.Token]]
    }

    private struct TranslatedLines: Decodable {
        var lines: [String]?
        var notes: [String?]?
        var draft: Bool?
        var engine: String?
        var error: String?
    }

    func readings(_ lines: [String]) async throws -> [[Romanizer.Token]] {
        let (data, status) = try await post("v1/lyrics/readings", LyricLines(lines: lines))
        guard status == 200 else { throw status == 404 ? SonicError.notFound : SonicError.status(status) }
        let readings = try JSONDecoder().decode(ReadingLines.self, from: data).lines
        guard readings.count == lines.count else { throw SonicError.status(status) }
        return readings
    }

    struct Translated: Equatable, Sendable {
        var lines: [String]
        var notes: [String?]
        /// `draft`: the quick offline model's, which the service replaces with its local
        /// model's when the server is quiet. Shown, not kept.
        var draft: Bool
        /// "flash-next" for a whole-song translation made ahead of time.
        var engine: String?

        var isWholeSong: Bool { LyricTranslationStore.isWholeSong(engine) }
    }

    enum Translation: Equatable, Sendable {
        case done(Translated)
        /// Started, or still going: ask again in a few seconds.
        case translating
        case failed(String)
    }

    /// One English line per line: the song's whole-song translation when the server has
    /// one (`songID`), else from the service's local model. The first ask starts the work;
    /// it can take a minute or two on a busy server, and is kept after.
    ///
    /// `madeOnly`: only a translation the service already has, and a 404 (`notFound`) if
    /// it has none, with no work started -- for keeping downloads' lyrics, which asks about
    /// every downloaded song, opened or not.
    func translate(_ lines: [String], language: String, songID: String? = nil,
                   timeout: TimeInterval = 20, madeOnly: Bool = false) async throws -> Translation {
        let body = LyricLines(lines: lines, language: language, id: songID, made_only: madeOnly ? true : nil)
        let (data, status) = try await post("v1/lyrics/translate", body, timeout: timeout)
        let answer = try? JSONDecoder().decode(TranslatedLines.self, from: data)
        switch status {
        case 200:
            guard let english = answer?.lines, english.count == lines.count else { throw SonicError.status(status) }
            let notes = answer?.notes.flatMap { $0.count == lines.count ? $0 : nil } ?? Array(repeating: nil, count: lines.count)
            return .done(Translated(lines: english, notes: notes, draft: answer?.draft == true, engine: answer?.engine))
        case 202: return .translating
        case 503: return .failed(answer?.error ?? "The translator isn't working.")
        case 404: throw SonicError.notFound
        default: throw SonicError.status(status)
        }
    }

    /// The app's Subsonic sign-in, which the service asks Navidrome about: only an admin
    /// may write into the library's files.
    struct SignIn: Encodable, Sendable {
        var u: String
        var t: String
        var s: String
    }

    private struct LyricsSave: Encodable {
        struct Line: Encodable {
            var start: Int?
            var value: String
        }

        var id: String
        var original: [String]
        var synced: Bool
        var lines: [Line]
        var auth: SignIn
    }

    private struct Refusal: Decodable {
        var error: String?
    }

    /// Lyrics timed by hand, into the song's own file on the server, in place of the
    /// lyrics they were made from. Throws `LyricsSaveError` with the service's reason.
    func saveLyrics(songID: String, timing: LyricsTiming, signIn: SignIn) async throws {
        guard timing.canSave else {
            throw LyricsSaveError(message: "Every line needs a time before the lyrics can be saved.")
        }
        let lines = timing.lines.map { LyricsSave.Line(start: timing.isComplete ? $0.start : nil, value: $0.value) }
        let body = LyricsSave(
            id: songID, original: timing.original, synced: timing.wasSynced, lines: lines, auth: signIn
        )
        // Long: the service copies the file, checks its audio and puts it back, which for
        // a long hi-res track over the share is several seconds.
        let (data, status) = try await post("v1/lyrics/save", body, timeout: 120)
        guard status == 200 else {
            let reason = try? JSONDecoder().decode(Refusal.self, from: data).error
            switch status {
            case 404 where reason == "no such endpoint":
                throw LyricsSaveError(message: "The sonic service is too old to save lyrics. Update it on the server.")
            default:
                throw LyricsSaveError(message: reason ?? "The sonic service answered \(status).")
            }
        }
    }

    struct DuplicateAlbum: Decodable, Sendable, Identifiable, Hashable {
        struct Copy: Decodable, Sendable, Identifiable, Hashable {
            var albumId: String
            var name: String
            var artist: String
            var library: String
            var tracks: Int
            var format: String
            var size: Int64
            var plays: Int
            var year: Int?
            var folder: String
            var lossless: Bool
            var id: String { albumId }
        }

        var name: String
        var artist: String
        var alike: Bool
        var copies: [Copy]
        var id: String { copies.map(\.albumId).joined(separator: "+") }
    }

    private struct DuplicateList: Decodable {
        var items: [DuplicateAlbum]
    }

    func duplicateAlbums() async throws -> [DuplicateAlbum] {
        try await get("v1/library/duplicates", as: DuplicateList.self).items
    }

    struct Show: Decodable, Sendable, Identifiable, Hashable {
        var id: String
        var artist: String
        var name: String
        var date: String
        var time: String?
        var venue: String
        var city: String
        var url: String
        var image: String?
    }

    private struct ShowList: Decodable {
        var items: [Show]
    }

    /// Nil when the service has no Ticketmaster key: no shelf.
    func shows() async throws -> [Show]? {
        try await getIfPresent("v1/shows", [:], as: ShowList.self)?.items
    }

    struct WordLine: Codable, Sendable, Equatable {
        struct Word: Codable, Sendable, Equatable {
            var start: Int
            var text: String
        }

        var start: Int
        var end: Int
        var text: String
        var words: [Word]
    }

    private struct WordList: Decodable {
        var lines: [WordLine]
    }

    func words(songID: String) async throws -> [WordLine]? {
        try await getIfPresent("v1/lyrics/\(songID)/words", [:], as: WordList.self)?.lines
    }

    /// The About sheet's content; nil when the service doesn't know the song. The first ask for a song looks it up on
    /// Genius and Wikipedia, which takes a few seconds; later asks answer at once. `refresh` looks again.
    ///
    /// `storedOnly`: what the service looked up before, or nil, with nothing looked up now -- for keeping About with
    /// every download, which would otherwise send hundreds of lookups to Genius in a row.
    func about(songID: String, refresh: Bool = false, storedOnly: Bool = false) async throws -> SongAbout? {
        var query: [String: String] = [:]
        if refresh { query["refresh"] = "1" }
        if storedOnly { query["stored"] = "1" }
        return try await getIfPresent("v1/tracks/\(songID)/about", query, as: SongAbout.self, timeout: storedOnly ? 15 : 30)
    }

    /// An album page's About, as `about(songID:)`. The name and artist name an album the service has not read yet.
    func about(albumID: String, name: String, artist: String?, refresh: Bool = false,
               storedOnly: Bool = false) async throws -> SongAbout? {
        var query = ["name": name]
        if let artist, !artist.isEmpty { query["artist"] = artist }
        if refresh { query["refresh"] = "1" }
        if storedOnly { query["stored"] = "1" }
        return try await getIfPresent("v1/albums/\(albumID)/about", query, as: SongAbout.self, timeout: 30)
    }

    func about(artistID: String, name: String, refresh: Bool = false) async throws -> SongAbout? {
        var query = ["name": name]
        if refresh { query["refresh"] = "1" }
        return try await getIfPresent("v1/artists/\(artistID)/about", query, as: SongAbout.self, timeout: 30)
    }

    private struct AboutFlag: Encodable {
        var kind: String
        var id: String
        var note: String?
        var title: String?
        var artist: String?
        var clear: Bool?
    }

    /// "Flag for a fix" on an About summary, with what is wrong when it says; `clear` takes the flag back. The
    /// service keeps it until the summary is written again (`flags.py`).
    func flagAbout(kind: AboutKind, id: String, note: String?, title: String?, artist: String?,
                   clear: Bool = false) async throws {
        let body = AboutFlag(kind: kind.rawValue, id: id, note: note, title: title, artist: artist,
                             clear: clear ? true : nil)
        let (_, status) = try await post("v1/about/flag", body)
        guard status == 200 else { throw SonicError.status(status) }
    }

    private struct LyricsFind: Encodable {
        var id: String
        var auth: SignIn
    }

    private struct FindAnswer: Decodable {
        var found: Bool
        var instrumental: Bool?
        var synced: Bool?
        var lines: [LyricLine]?
    }

    enum FoundLyrics: Equatable, Sendable {
        case found(StructuredLyrics)
        case notFound
        case instrumental
    }

    func findLyrics(songID: String, signIn: SignIn) async throws -> FoundLyrics {
        let (data, status) = try await post("v1/lyrics/find", LyricsFind(id: songID, auth: signIn), timeout: 60)
        guard status == 200 else {
            let reason = try? JSONDecoder().decode(Refusal.self, from: data).error
            if status == 404, reason == "no such endpoint" {
                throw LyricsSaveError(message: "The sonic service is too old to find lyrics. Update it on the server.")
            }
            throw LyricsSaveError(message: reason ?? "The sonic service answered \(status).")
        }
        let answer = try JSONDecoder().decode(FindAnswer.self, from: data)
        guard answer.found, let lines = answer.lines, !lines.isEmpty else {
            return answer.instrumental == true ? .instrumental : .notFound
        }
        return .found(StructuredLyrics(synced: answer.synced == true, line: lines))
    }

    func post<Body: Encodable>(_ path: String, _ body: Body, timeout: TimeInterval = 20) async throws -> (Data, Int) {
        guard let url = url(path) else { throw SonicError.badURL }
        var request = URLRequest(url: url, timeoutInterval: timeout)
        request.httpMethod = "POST"
        request.httpBody = try JSONEncoder().encode(body)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        authorise(&request)
        let (data, response) = try await session.fetch(request)
        return (data, (response as? HTTPURLResponse)?.statusCode ?? 0)
    }

    func authorise(_ request: inout URLRequest) {
        if let token = configuration.token, !token.isEmpty {
            request.setValue(token, forHTTPHeaderField: "X-Sonic-Token")
        }
    }

    func url(_ path: String, _ query: [String: String] = [:]) -> URL? {
        guard var components = URLComponents(
            url: ServerRoute.shared.resolve(configuration.baseURL).appendingPathComponent(path),
            resolvingAgainstBaseURL: false
        ) else { return nil }
        if !query.isEmpty {
            components.queryItems = query.sorted { $0.key < $1.key }.map { URLQueryItem(name: $0.key, value: $0.value) }
            // `URLComponents` leaves a "+" as it is, and the service reads one in a query as
            // a space, so a lyric search for "1+1" looked for "1 1".
            if let encoded = components.percentEncodedQuery {
                components.percentEncodedQuery = encoded.replacingOccurrences(of: "+", with: "%2B")
            }
        }
        return components.url
    }

    private func items(_ path: String, _ query: [String: String]) async throws -> [Neighbour] {
        try await getIfPresent(path, query, as: Items.self)?.items ?? []
    }

    func get<T: Decodable>(_ path: String, _ query: [String: String] = [:], as type: T.Type) async throws -> T {
        guard let value = try await getIfPresent(path, query, as: type) else {
            throw SonicError.notFound
        }
        return value
    }

    func getIfPresent<T: Decodable>(_ path: String, _ query: [String: String], as type: T.Type,
                                            timeout: TimeInterval = 10) async throws -> T? {
        guard let url = url(path, query) else { throw SonicError.badURL }
        var request = URLRequest(url: url, timeoutInterval: timeout)
        authorise(&request)
        let (data, response) = try await session.fetch(request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 404 { return nil }
        guard (200...299).contains(status) else { throw SonicError.status(status) }
        return try JSONDecoder().decode(T.self, from: data)
    }
}

struct LyricsSaveError: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
}

enum SonicError: Error, Equatable {
    case badURL
    case notFound
    case status(Int)
    case refused(String)

    /// Whether a failure is the service's as a whole — not reached, not let in, or
    /// failing — rather than about the one track asked after.
    ///
    /// A reply that arrived but could not be read is about that track alone. The service
    /// once sent `NaN` in the levels of every 96 kHz track, 2,887 of them, and a reply
    /// with `NaN` is not JSON; taken for the service being down, any one of those tracks
    /// blanked every seekbar for the two minutes after it.
    static func isServiceWide(_ error: any Error) -> Bool {
        if let error = error as? URLError { return error.code != .cancelled }
        if (error as NSError).domain == NSURLErrorDomain { return true }
        guard let error = error as? SonicError else { return false }
        switch error {
        case .badURL: return true
        case .notFound, .refused: return false
        case .status(let code): return code >= 500 || code == 401 || code == 403
        }
    }
}
