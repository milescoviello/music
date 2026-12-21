import Foundation

struct PlaylistHolding: Codable, Equatable, Sendable {
    struct Answer: Codable, Equatable, Sendable {
        let changed: String?
        let songs: Int?
        let holds: Bool
    }

    static let key = "playlists.libraryAnswers"

    private(set) var library: String?
    private(set) var answers: [String: Answer] = [:]

    func holds(_ playlist: Playlist, in library: String) -> Bool? {
        guard library == self.library, let known = answers[playlist.id],
              known.changed == playlist.changed, known.songs == playlist.songCount else { return nil }
        return known.holds
    }

    mutating func record(_ holds: Bool, for playlist: Playlist, in library: String) {
        if library != self.library {
            self.library = library
            answers = [:]
        }
        answers[playlist.id] = Answer(changed: playlist.changed, songs: playlist.songCount, holds: holds)
    }

    static func saved(in defaults: UserDefaults = .standard) -> PlaylistHolding {
        guard let data = defaults.data(forKey: key),
              let saved = try? JSONDecoder().decode(PlaylistHolding.self, from: data) else { return PlaylistHolding() }
        return saved
    }

    func save(in defaults: UserDefaults = .standard) {
        if let data = try? JSONEncoder().encode(self) {
            defaults.set(data, forKey: Self.key)
        }
    }
}
