#if canImport(CryptoKit)
import CryptoKit
#endif
import Foundation

/// Media URLs are handed to `AVPlayer` and to the artwork cache, which key on the URL. The salt
/// is fixed for the life of the session: a fresh one per call would make every access a new URL,
/// never found in the cache, and `AVPlayer` would sign in again on every seek.
struct SubsonicSigner: Sendable {
    let baseURL: URL
    let username: String
    private let salt: String
    private let token: String

    init(credentials: SubsonicClient.Credentials) {
        baseURL = credentials.baseURL
        username = credentials.username
        salt = SubsonicAuth.makeSalt()
        token = SubsonicAuth.token(password: credentials.password, salt: salt)
    }

    func url(_ endpoint: String, _ query: [String: String?] = [:]) -> URL? {
        SubsonicAuth.buildURL(
            baseURL: baseURL,
            endpoint: endpoint,
            username: username,
            token: token,
            salt: salt,
            query: query
        )
    }
}

enum SubsonicAuth {
    static let clientName = "Music"
    static let apiVersion = "1.16.1"

    static func makeSalt() -> String {
        String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(12))
    }

    /// Subsonic mandates a salted MD5. MD5 is not a choice we are making here.
    static func token(password: String, salt: String) -> String {
        Insecure.MD5
            .hash(data: Data((password + salt).utf8))
            .map { String(format: "%02x", $0) }
            .joined()
    }

    static func buildURL(
        baseURL: URL,
        endpoint: String,
        username: String,
        token: String,
        salt: String,
        query: [String: String?],
        repeated: [URLQueryItem] = [],
        routed: Bool = true
    ) -> URL? {
        var components = URLComponents(
            url: (routed ? ServerRoute.shared.resolve(baseURL) : baseURL).appendingPathComponent("rest/\(endpoint)"),
            resolvingAgainstBaseURL: false
        )

        var items = [
            URLQueryItem(name: "u", value: username),
            URLQueryItem(name: "t", value: token),
            URLQueryItem(name: "s", value: salt),
            URLQueryItem(name: "v", value: apiVersion),
            URLQueryItem(name: "c", value: clientName),
            URLQueryItem(name: "f", value: "json"),
        ]
        items.append(contentsOf: query.compactMap { key, value in
            value.map { URLQueryItem(name: key, value: $0) }
        })
        items.append(contentsOf: repeated)

        components?.queryItems = items
        if let query = components?.percentEncodedQuery {
            components?.percentEncodedQuery = encodingPlus(query)
        }
        return components?.url
    }

    /// `URLComponents` leaves a "+" as it is, and the server reads one in a query as a space.
    /// Spaces are already "%20", so every "+" left is a real one.
    static func encodingPlus(_ query: String) -> String {
        query.replacingOccurrences(of: "+", with: "%2B")
    }
}
