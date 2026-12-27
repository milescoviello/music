import Foundation

/// A fallback rather than a read-through cache: online, the server is always asked and always wins, because
/// stars and play counts change from other clients too.
actor LibraryCache {
    private let directory: URL
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    init(directory: URL = Paths.metadata) {
        self.directory = directory
    }

    func value<T: Codable & Sendable>(
        for key: String,
        fetch: @Sendable () async throws -> T
    ) async -> (value: T?, isStale: Bool) {
        do {
            let fresh = try await fetch()
            store(fresh, for: key)
            return (fresh, false)
        } catch {
            // Counted as stale, a page left before it loaded had the whole app saying "Offline".
            let wasCancelled = Task.isCancelled || error is CancellationError
                || (error as NSError).code == NSURLErrorCancelled
            return (load(T.self, for: key), !wasCancelled)
        }
    }

    /// The fetch goes on after the saved copy is returned, for next time.
    nonisolated func value<T: Codable & Sendable>(
        for key: String,
        savedAfter unanswered: @escaping @Sendable () async -> Void,
        fetch: @escaping @Sendable () async throws -> T
    ) async -> (value: T?, isStale: Bool) {
        let loading = Task { await value(for: key, fetch: fetch) }
        let (answers, answer) = AsyncStream<(value: T?, isStale: Bool)>.makeStream(bufferingPolicy: .bufferingOldest(1))
        Task { answer.yield(await loading.value) }
        let saving = Task {
            await unanswered()
            guard !Task.isCancelled, let saved = await load(T.self, for: key) else { return }
            answer.yield((saved, true))
        }
        defer { saving.cancel() }
        for await first in answers { return first }
        loading.cancel()
        return await loading.value
    }

    func store<T: Encodable>(_ value: T, for key: String) {
        guard let data = try? encoder.encode(value) else { return }
        try? data.write(to: url(for: key), options: .atomic)
    }

    func load<T: Decodable>(_ type: T.Type, for key: String) -> T? {
        guard let data = try? Data(contentsOf: url(for: key)) else { return nil }
        return try? decoder.decode(type, from: data)
    }

    func clear() {
        let contents = (try? FileManager.default.contentsOfDirectory(
            at: directory,
            includingPropertiesForKeys: nil
        )) ?? []
        for file in contents {
            try? FileManager.default.removeItem(at: file)
        }
    }

    /// An id can hold what a filename cannot: slashes, colons.
    private func url(for key: String) -> URL {
        let safe = key.unicodeScalars.map { scalar -> String in
            CharacterSet.alphanumerics.contains(scalar) || scalar == "-" || scalar == "."
                ? String(scalar)
                : "_"
        }.joined()
        return directory.appendingPathComponent("\(safe).json")
    }
}

/// In one place, so a typo cannot silently create a second cache entry that is never read.
enum CacheKey {
    static let playlists = "playlists"
    static let musicFolders = "musicFolders"

    static func playlist(_ id: String) -> String { "playlist-\(id)" }
    static func album(_ id: String) -> String { "album-\(id)" }
    static func artist(_ id: String) -> String { "artist-\(id)" }
    static func artistSongs(_ id: String) -> String { "artist-songs-\(id)" }
    static func albumList(_ sort: String, _ scope: String) -> String {
        "albums-\(sort)-\(scope)"
    }
    static func artistIndex(_ scope: String) -> String { "artists-\(scope)" }
    static func genres(_ scope: String) -> String { "genres-\(scope)" }
    static func starred(_ scope: String) -> String { "starred-\(scope)" }
    static func shelf(_ name: String, _ scope: String) -> String { "shelf-\(name)-\(scope)" }
    static func about(_ kind: AboutKind, _ id: String) -> String { "about-\(kind.rawValue)-\(id)" }
}
