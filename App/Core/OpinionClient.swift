import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// The sonic service's log of opinions (`Opinions`, `OpinionStore`): each device posts what
/// was said on it and reads what was said on the others, the way the plays go (`TasteSync`),
/// and the songs, albums and artists Navidrome already has stars for, to start from.
extension SonicClient {
    struct OpinionPage: Decodable, Sendable {
        var events: [Opinions.Event]
        var seq: Int

        private enum Keys: String, CodingKey { case events, seq }

        /// One event a newer app wrote, of a kind this one does not know, is passed over
        /// rather than losing the page.
        init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: Keys.self)
            seq = try container.decode(Int.self, forKey: .seq)
            events = try container.decode([Lenient<Opinions.Event>].self, forKey: .events).compactMap(\.value)
        }
    }

    struct Lenient<Value: Decodable & Sendable>: Decodable, Sendable {
        var value: Value?

        init(from decoder: any Decoder) throws {
            value = try? Value(from: decoder)
        }
    }

    /// Something with stars in Navidrome.
    struct RatedItem: Codable, Sendable, Equatable {
        var about: Opinions.About
        var id: String
        var stars: Int
        var title: String
        var artist: String?
        var album: String?
        var albumID: String?
        var artistID: String?
        var coverArt: String?
        var duration: Int?

        var item: Opinions.Item {
            Opinions.Item(about: about, id: id, title: title, artist: artist, album: album, albumID: albumID,
                          artistID: artistID, coverArt: coverArt, duration: duration)
        }
    }

    private struct RatedList: Decodable {
        var items: [Lenient<RatedItem>]
    }

    private struct OpinionBatch: Encodable {
        var device: String
        var events: [Opinions.Event]
    }

    func pushOpinions(device: String, events: [Opinions.Event]) async throws {
        guard !TestCopy.isOn else { return }
        let (_, status) = try await post("v1/opinions", OpinionBatch(device: device, events: events), timeout: 30)
        guard (200...299).contains(status) else { throw SonicError.status(status) }
    }

    /// The other devices' opinions after `since`, oldest first.
    func pullOpinions(device: String, since: Int) async throws -> OpinionPage {
        guard let page = try await getIfPresent("v1/opinions", ["device": device, "since": String(since)],
                                                as: OpinionPage.self, timeout: 30) else {
            throw SonicError.notFound
        }
        return page
    }

    func ratedItems(user: String) async throws -> [RatedItem] {
        try await getIfPresent("v1/opinions/rated", ["user": user], as: RatedList.self, timeout: 30)?
            .items.compactMap(\.value) ?? []
    }
}
