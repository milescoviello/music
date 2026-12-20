import Foundation

/// Taste shared between devices and the release radar: the sonic service's calls for them.
extension SonicClient {
    // MARK: - Taste, shared between devices

    /// A play or a skip as one device recorded it, for the others. Times are seconds since
    /// 1970, so the service needs no date format.
    struct TasteEvent: Codable, Sendable, Equatable {
        var id: String
        var kind: String
        var at: Double
        var songID: String
        var title: String
        var artist: String
        var album: String?
        var genre: String?
        var duration: Int?
        var position: Double?
        var albumID: String?
        var artistID: String?
        var coverArt: String?
    }

    struct TastePage: Decodable, Sendable {
        var events: [TasteEvent]
        var seq: Int
    }

    private struct TasteBatch: Encodable {
        var device: String
        var events: [TasteEvent]
    }

    func pushTaste(device: String, events: [TasteEvent]) async throws {
        guard !TestCopy.isOn else { return }
        guard let url = url("v1/taste") else { throw SonicError.badURL }
        var request = URLRequest(url: url, timeoutInterval: 30)
        request.httpMethod = "POST"
        request.httpBody = try JSONEncoder().encode(TasteBatch(device: device, events: events))
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        authorise(&request)
        let (_, response) = try await session.fetch(request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200...299).contains(status) else { throw SonicError.status(status) }
    }

    /// The other devices' events after `since`.
    func pullTaste(device: String, since: Int) async throws -> TastePage {
        try await get("v1/taste", ["device": device, "since": String(since)], as: TastePage.self)
    }

    // MARK: - Release radar

    struct RadarItem: Decodable, Sendable, Identifiable, Hashable {
        var id: String
        var artist: String
        var title: String
        var type: String
        /// `yyyy-mm-dd`.
        var date: String
        var upcoming: Bool
        var cover: URL?
        /// The cover through the service, which fetches it from the archive once: the
        /// archive's own address redirects to archive.org, which some networks refuse.
        var coverPath: String?
    }

    struct Radar: Decodable, Sendable {
        var items: [RadarItem]
        var updated: Double?
        var refreshing: Bool
    }

    func radar() async throws -> Radar {
        try await get("v1/radar", as: Radar.self)
    }

    /// A release's cover image, through the service. Nil when it has none. Kept (`RadarCovers`):
    /// asked for again on every Home page rebuild, each cover came four times over in a
    /// desktop launch's first minute (12-04, read off the logs).
    func radarCover(_ item: RadarItem) async -> Data? {
        guard let path = item.coverPath, let url = url(path) else { return nil }
        var request = URLRequest(url: url, timeoutInterval: 30)
        authorise(&request)
        let session = session
        return await RadarCovers.shared.cover(path) { [request] in
            guard let (data, response) = try? await session.fetch(request) else { return .failed }
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            if status == 404 { return .absent }
            return status == 200 && !data.isEmpty ? .data(data) : .failed
        }
    }
}
