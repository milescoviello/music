import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// YouTube's stream addresses only work from the address that asked for them, so the service
/// writes the playlists itself and relays the bytes, and a video plays away from home too.
struct VideoClient: Sendable {
    struct Video: Codable, Hashable, Sendable, Identifiable {
        var id: String
        var title: String
        var channel: String
        var duration: Double?
        var verified: Bool?
        var views: Int?
        var artist: String?
        var song: String?

        init(id: String, title: String, channel: String, duration: Double? = nil, verified: Bool? = nil,
             views: Int? = nil, artist: String? = nil, song: String? = nil) {
            self.id = id
            self.title = title
            self.channel = channel
            self.duration = duration
            self.verified = verified
            self.views = views
            self.artist = artist
            self.song = song
        }
    }

    struct Match: Codable, Equatable, Sendable {
        var video: Video?
        var manual: Bool
        var offset: Double
    }

    struct Streams: Decodable, Equatable, Sendable {
        var id: String
        var title: String
        var channel: String
        var duration: Double
        var width: Int
        var height: Int
        var video: String
        var audio: String
        var audioCodec: String
    }

    private struct Items: Decodable {
        let items: [Video]
    }

    private struct Choice: Encodable {
        var artist: String
        var title: String
        var video: Video
    }

    var configuration: SonicClient.Configuration
    var session: URLSession = .shared

    func search(_ query: String, limit: Int = 12) async throws -> [Video] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let data = try await get("v1/video/search", ["q": trimmed, "limit": String(limit)], timeout: 20)
        return try JSONDecoder().decode(Items.self, from: data).items
    }

    func match(artist: String, title: String, duration: Double?, warm: Bool = false) async throws -> Match {
        var query = ["artist": artist, "title": title]
        if let duration, duration > 0 { query["duration"] = String(Int(duration.rounded())) }
        if warm { query["warm"] = "1" }
        let data = try await get("v1/video/match", query, timeout: 30)
        return try JSONDecoder().decode(Match.self, from: data)
    }

    func choose(_ video: Video, artist: String, title: String) async throws -> Match {
        let body = try JSONEncoder().encode(Choice(artist: artist, title: title, video: video))
        let data = try await send("PUT", "v1/video/match", [:], body: body, timeout: 15)
        return try JSONDecoder().decode(Match.self, from: data)
    }

    func useAutomatic(artist: String, title: String) async throws {
        _ = try await send("DELETE", "v1/video/match", ["artist": artist, "title": title], timeout: 15)
    }

    func streams(videoID: String, quality: VideoQuality = .auto) async throws -> Streams {
        let height = quality.maxHeight.map { ["height": String($0)] } ?? [:]
        let data = try await get("v1/video/\(videoID)/streams", height, timeout: 30)
        return try JSONDecoder().decode(Streams.self, from: data)
    }

    func masterURL(videoID: String, quality: VideoQuality = .auto, sound: Bool = true) -> URL? {
        var extra = quality.maxHeight.map { [URLQueryItem(name: "height", value: String($0))] } ?? []
        if !sound { extra.append(URLQueryItem(name: "sound", value: "0")) }
        return mediaURL("v1/video/\(videoID)/master.m3u8", extra: extra)
    }

    func thumbnailURL(videoID: String) -> URL? {
        mediaURL("v1/video/\(videoID)/thumb")
    }

    /// The token rides on the address: a player fetching it cannot add our header.
    func mediaURL(_ path: String, extra: [URLQueryItem] = []) -> URL? {
        let bare = path.split(separator: "?", maxSplits: 1).first.map(String.init) ?? path
        guard var components = URLComponents(
            url: ServerRoute.shared.resolve(configuration.baseURL).appendingPathComponent(bare),
            resolvingAgainstBaseURL: false
        ) else { return nil }
        var items = extra
        if let token = configuration.token, !token.isEmpty {
            items.append(URLQueryItem(name: "token", value: token))
        }
        components.queryItems = items.isEmpty ? nil : items
        return components.url
    }

    static func videoID(fromLink text: String) -> String? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if isVideoID(trimmed) { return trimmed }
        guard let components = URLComponents(string: trimmed.contains("://") ? trimmed : "https://" + trimmed),
              let host = components.host?.lowercased()
        else { return nil }
        if host.hasSuffix("youtu.be") {
            let id = components.path.split(separator: "/").first.map(String.init) ?? ""
            return isVideoID(id) ? id : nil
        }
        guard host.hasSuffix("youtube.com") || host.hasSuffix("youtube-nocookie.com") else { return nil }
        if let id = components.queryItems?.first(where: { $0.name == "v" })?.value, isVideoID(id) {
            return id
        }
        let parts = components.path.split(separator: "/").map(String.init)
        if parts.count >= 2, ["shorts", "embed", "live", "v"].contains(parts[0]), isVideoID(parts[1]) {
            return parts[1]
        }
        return nil
    }

    static func isVideoID(_ text: String) -> Bool {
        text.count == 11 && text.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }
    }

    func url(_ path: String, _ query: [String: String] = [:]) -> URL? {
        SonicClient(configuration: configuration).url(path, query)
    }

    private func get(_ path: String, _ query: [String: String], timeout: TimeInterval) async throws -> Data {
        try await ServerRoute.shared.read { try await send("GET", path, query, timeout: timeout) }
    }

    private func send(
        _ method: String,
        _ path: String,
        _ query: [String: String],
        body: Data? = nil,
        timeout: TimeInterval
    ) async throws -> Data {
        guard let url = url(path, query) else { throw SonicError.badURL }
        var request = URLRequest(url: url, timeoutInterval: timeout)
        request.httpMethod = method
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        if let token = configuration.token, !token.isEmpty {
            request.setValue(token, forHTTPHeaderField: "X-Sonic-Token")
        }
        let (data, response) = try await ServerRoute.shared.reporting { try await session.loggedData(for: request) }
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 404 { throw SonicError.notFound }
        guard (200...299).contains(status) else { throw SonicError.status(status) }
        return data
    }
}

extension VideoClient.Video {
    var durationText: String? {
        guard let duration, duration > 0 else { return nil }
        let seconds = Int(duration.rounded())
        return seconds >= 3600
            ? String(format: "%d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60)
            : String(format: "%d:%02d", seconds / 60, seconds % 60)
    }

    var subtitle: String {
        [channel.isEmpty ? nil : channel, durationText].compactMap { $0 }.joined(separator: " · ")
    }
}

enum VideoQuality: Int, CaseIterable, Identifiable, Sendable {
    case auto = 0
    case p1080 = 1080
    case p720 = 720
    case p480 = 480
    case p360 = 360

    var id: Int { rawValue }
    var label: String { self == .auto ? "Auto" : "\(rawValue)p" }
    var maxHeight: Int? { self == .auto ? nil : rawValue }
}
