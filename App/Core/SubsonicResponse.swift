import Foundation

struct SubsonicEnvelope<T: Decodable & PayloadKeyed>: Decodable {
    let subsonicResponse: SubsonicResponse<T>

    enum CodingKeys: String, CodingKey {
        case subsonicResponse = "subsonic-response"
    }
}

struct SubsonicResponse<T: Decodable & PayloadKeyed>: Decodable {
    let error: SubsonicError?
    let payload: T?

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: AnyKey.self)
        error = try container.decodeIfPresent(SubsonicError.self, forKey: AnyKey("error"))
        payload = try container.decodeIfPresent(T.self, forKey: AnyKey(T.payloadKey))
    }
}

struct SubsonicStatus: Decodable {
    struct Inner: Decodable {
        let status: String?
        let error: SubsonicError?
    }

    let subsonicResponse: Inner

    enum CodingKeys: String, CodingKey {
        case subsonicResponse = "subsonic-response"
    }
}

struct SubsonicError: Decodable {
    let code: Int
    let message: String
}

private struct AnyKey: CodingKey {
    var stringValue: String
    var intValue: Int? { nil }

    init(_ stringValue: String) { self.stringValue = stringValue }
    init?(stringValue: String) { self.stringValue = stringValue }
    init?(intValue _: Int) { nil }
}
