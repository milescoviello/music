import Foundation

struct SongAbout: Codable, Equatable, Sendable {
    struct Summary: Codable, Equatable, Sendable {
        var text: String
        var basis: String

        var isReadingOfLyrics: Bool { basis == "lyrics" }
        var isReadingOfSongs: Bool { basis == "songs" }
    }

    struct Section: Codable, Equatable, Sendable, Identifiable {
        var source: String
        var heading: String
        var text: String
        var url: String?

        var id: String { "\(source)/\(heading)" }
    }

    struct Note: Codable, Equatable, Sendable, Identifiable {
        var fragment: String
        var text: String
        var url: String?
        var reviewed: Bool?

        var id: String { "\(fragment)\u{1f}\(text.prefix(40))" }
    }

    struct Link: Codable, Equatable, Sendable, Identifiable {
        var name: String
        var url: String?

        var id: String { name }
    }

    struct Flag: Codable, Equatable, Sendable {
        var at: Double?
        var note: String

        init(at: Double?, note: String) {
            self.at = at
            self.note = note
        }

        private enum CodingKeys: String, CodingKey { case at, note }

        init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            at = try c.decodeIfPresent(Double.self, forKey: .at)
            note = try c.decodeIfPresent(String.self, forKey: .note) ?? ""
        }
    }

    var id: String
    var title: String?
    var artist: String?
    var album: String?
    var summary: Summary?
    var released: String?
    var writers: [String]
    var sections: [Section]
    var notes: [Note]
    var links: [Link]
    var unavailable: Bool
    var flagged: Flag?

    var isEmpty: Bool { summary == nil && sections.isEmpty && notes.isEmpty }

    var facts: String? {
        let year = released.flatMap { date in date.range(of: #"\d{4}"#, options: .regularExpression).map { String(date[$0]) } }
        let parts = [year, writers.isEmpty ? nil : "Written by " + writers.prefix(4).joined(separator: ", ")
            + (writers.count > 4 ? " and \(writers.count - 4) more" : "")].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private enum CodingKeys: String, CodingKey {
        case id, title, artist, album, summary, released, writers, sections, notes, links, unavailable, flagged
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decodeIfPresent(String.self, forKey: .title)
        artist = try c.decodeIfPresent(String.self, forKey: .artist)
        album = try c.decodeIfPresent(String.self, forKey: .album)
        summary = try c.decodeIfPresent(Summary.self, forKey: .summary)
        released = try c.decodeIfPresent(String.self, forKey: .released)
        writers = try c.decodeIfPresent([String].self, forKey: .writers) ?? []
        sections = try c.decodeIfPresent([Section].self, forKey: .sections) ?? []
        notes = try c.decodeIfPresent([Note].self, forKey: .notes) ?? []
        links = try c.decodeIfPresent([Link].self, forKey: .links) ?? []
        unavailable = try c.decodeIfPresent(Bool.self, forKey: .unavailable) ?? false
        flagged = try? c.decodeIfPresent(Flag.self, forKey: .flagged)
    }
}

enum RecordKind: String, Sendable {
    case album, artist
}

enum AboutKind: String, Sendable {
    case song, album, artist
}

extension RecordKind {
    var aboutKind: AboutKind { self == .album ? .album : .artist }
}

extension SongAbout {
    struct Preview: Equatable, Sendable {
        var text: String
        var credit: String
    }

    func preview(of kind: RecordKind) -> Preview? {
        if let summary {
            return Preview(text: summary.text, credit: summary.isReadingOfSongs && kind == .album
                           ? "Claude's reading of its songs: nothing has been written about this album."
                           : "Written by Claude from the sources.")
        }
        guard let first = sections.first else { return nil }
        return Preview(text: first.text, credit: "From \(first.source).")
    }

    var hasSources: Bool { !sections.isEmpty || links.contains { $0.url != nil } }

    var releasedLine: String? { released.map { "Released \($0)" } }
}
