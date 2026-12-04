import Foundation

/// What gets used, counted on this device: each page opened, each of the player's modes, and a
/// few things done outside a page. Send Logs carries the counts, so a feature nobody opens shows
/// up as one, and what to cut can be read off them rather than guessed. Small, so read at launch
/// and written whole a few seconds after the last count.
@MainActor
final class Usage {
    struct Stored: Codable {
        var since: Date
        var counts: [String: Int]
    }

    private(set) var since: Date
    private(set) var counts: [String: Int]
    private let url: URL
    private var saveTask: Task<Void, Never>?

    init(directory: URL = Paths.root) {
        url = directory.appendingPathComponent("usage.json")
        let stored = (try? Data(contentsOf: url)).flatMap { try? JSONDecoder().decode(Stored.self, from: $0) }
        since = stored?.since ?? .now
        counts = stored?.counts ?? [:]
    }

    func note(_ what: String) {
        // In the log as well as counted: what was open when something went wrong.
        Task { await Diagnostics.shared.record("opened", what) }
        counts[what, default: 0] += 1
        saveTask?.cancel()
        let stored = Stored(since: since, counts: counts)
        let url = url
        saveTask = Task {
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled, let data = try? JSONEncoder().encode(stored) else { return }
            try? data.write(to: url, options: .atomic)
        }
    }

    /// Most used first, then by name.
    var ranked: [(what: String, count: Int)] {
        counts.map { (what: $0.key, count: $0.value) }
            .sorted { $0.count != $1.count ? $0.count > $1.count : $0.what < $1.what }
    }

    /// A page's name for the counts: an enum case's own name, without what it carries, so an
    /// album page counts as "album" and never names the album.
    static func name(of value: Any) -> String {
        Mirror(reflecting: value).children.first?.label ?? String(describing: value)
    }
}
