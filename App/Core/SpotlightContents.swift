import Foundation

struct SpotlightContents: Codable, Equatable, Sendable {
    private(set) var items: [String: UInt64] = [:]

    struct Changes: Equatable, Sendable {
        var put: Set<String> = []
        var removed: Set<String> = []
        var isEmpty: Bool { put.isEmpty && removed.isEmpty }
    }

    /// FNV-1a: Swift's own hashes change with every launch.
    static func hash(_ parts: String?...) -> UInt64 {
        var hash: UInt64 = 0xcbf2_9ce4_8422_2325
        for part in parts {
            for byte in (part ?? "").utf8 { hash = (hash ^ UInt64(byte)) &* 0x0000_0100_0000_01b3 }
            hash = (hash ^ 0x1F) &* 0x0000_0100_0000_01b3
        }
        return hash
    }

    func changes(to wanted: [String: UInt64]) -> Changes {
        Changes(
            put: Set(wanted.lazy.filter { items[$0.key] != $0.value }.map(\.key)),
            removed: Set(items.keys.lazy.filter { wanted[$0] == nil })
        )
    }

    mutating func put(_ ids: [String], from wanted: [String: UInt64]) {
        for id in ids { items[id] = wanted[id] }
    }

    mutating func remove(_ ids: [String]) {
        for id in ids { items[id] = nil }
    }

    static func saved(at file: URL) -> SpotlightContents? {
        guard let data = try? Data(contentsOf: file) else { return nil }
        return try? JSONDecoder().decode(SpotlightContents.self, from: data)
    }

    func save(to file: URL) throws {
        try JSONEncoder().encode(self).write(to: file, options: .atomic)
    }
}
