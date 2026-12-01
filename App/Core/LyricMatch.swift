import Foundation

/// A lyric line that matched a search, from the sonic service. Its keys are spelled out:
/// `JSONDecoder`'s snake-case conversion turns `song_id` into `songId`, which does not
/// match the house spelling `songID`, and the field would decode as nil without a word.
struct LyricMatch: Codable, Hashable, Sendable, Identifiable {
    let songID: String
    var title: String?
    var artist: String?
    var album: String?
    /// The matching line, already stripped of any timestamp prefix.
    var line: String?
    /// Milliseconds into the track, when the lyric was timed. Enables "play from here".
    var atMs: Int?

    var id: String { songID }

    enum CodingKeys: String, CodingKey {
        case title, artist, album, line
        case songID = "song_id"
        case atMs = "at_ms"
    }
}
