import Foundation

enum GuestDJ: String, Codable, CaseIterable, Identifiable, Sendable {
    case stretch
    case gemini
    case twofer
    case freeze
    case contempo
    case groupie
    case flow

    var id: String { rawValue }

    var name: String {
        switch self {
        case .stretch: return "DJ Stretch"
        case .gemini: return "DJ Gemini"
        case .twofer: return "DJ Twofer"
        case .freeze: return "DJ Freeze"
        case .contempo: return "DJ Contempo"
        case .groupie: return "DJ Groupie"
        case .flow: return "DJ Flow"
        }
    }

    var summary: String {
        switch self {
        case .stretch: return "Inserts a short bridge of related tracks between each pair of tracks."
        case .gemini: return "Inserts the closest related track by another artist after each track."
        case .twofer: return "Inserts another track by the same artist after each track."
        case .freeze: return "Keeps the mood going with tracks related to the current one."
        case .contempo: return "Keeps the mood going with tracks from the same era."
        case .groupie: return "Keeps queueing tracks from the same artist."
        case .flow: return "Puts what is coming up in the order that flows best, and adds nothing."
        }
    }

    var keepsTheNextTwo: Bool {
        [.freeze, .contempo, .groupie].contains(self)
    }

    var insertCount: Int {
        switch self {
        case .stretch: return 3
        case .gemini, .twofer: return 1
        case .freeze, .contempo, .groupie: return 2
        case .flow: return 0
        }
    }

    var poolSize: Int {
        self == .freeze ? 75 : 50
    }
}

enum GuestDJRules {
    static func cleanTitle(_ title: String) -> String {
        var text = title
        if let range = text.range(of: #"^(.*[a-zA-Z ]+)[(\[].+[)\]]$"#, options: .regularExpression),
           range == text.startIndex..<text.endIndex,
           let open = text.lastIndex(where: { $0 == "(" || $0 == "[" }) {
            text = String(text[..<open])
        }
        return text
            .replacingOccurrences(of: #" +"#, with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces)
            .lowercased()
    }

    /// Plexamp's rating floor is two and a half stars; the server's are whole, so one and two are out.
    static func filter(_ candidates: [Song], queue: [Song], generated: Set<String>) -> [Song] {
        let queuedIDs = Set(queue.map(\.id))
        var queuedTitles = Set(queue.map { cleanTitle($0.title) })
        var picked: [Song] = []

        for song in candidates {
            guard !queuedIDs.contains(song.id), !generated.contains(song.id) else { continue }
            let title = cleanTitle(song.title)
            guard !queuedTitles.contains(title) else { continue }
            if let rating = song.userRating, rating > 0, rating < 3 { continue }
            if let duration = song.duration, duration <= 90 || duration >= 600 { continue }
            picked.append(song)
            queuedTitles.insert(title)
        }
        return picked
    }

    static func insertionPoint(
        for dj: GuestDJ,
        in queue: PlaybackQueue,
        generated: Set<String>,
        processed: Set<String>
    ) -> Int? {
        guard dj.insertCount > 0, let current = queue.current else { return nil }

        func song(at offset: Int) -> Song? {
            let index = queue.position + offset
            guard queue.order.indices.contains(index), queue.tracks.indices.contains(queue.order[index]) else { return nil }
            return queue.tracks[queue.order[index]]
        }

        if dj.keepsTheNextTwo {
            let next = song(at: 1)
            let afterNext = song(at: 2)
            let nextIsTheirs = next.map { generated.contains($0.id) } ?? false
            let afterNextIsTheirs = afterNext.map { generated.contains($0.id) } ?? false
            if nextIsTheirs && afterNextIsTheirs { return nil }
            return nextIsTheirs ? queue.position + 1 : queue.position
        }

        guard !generated.contains(current.id), !processed.contains(current.id) else { return nil }
        if dj == .stretch, song(at: 1) == nil { return nil }
        return queue.position
    }

    /// The queue comes back from the player a moment after an insert: deciding again before then took the
    /// next two for the listener's and put in two more.
    static func awaitingPicks(_ pending: Set<String>, in queue: PlaybackQueue) -> Bool {
        guard !pending.isEmpty else { return false }
        return !pending.isSubset(of: Set(queue.tracks.map(\.id)))
    }

    static func bridge(fromRelated outgoing: [Song], toRelated incoming: [Song], count: Int) -> [Song] {
        let incomingIDs = Set(incoming.map(\.id))
        let shared = outgoing.filter { incomingIDs.contains($0.id) }
        var picked = Array(shared.prefix(count))
        var seen = Set(picked.map(\.id))

        var outgoingRest = outgoing.filter { !seen.contains($0.id) }.makeIterator()
        var incomingRest = incoming.filter { !seen.contains($0.id) }.makeIterator()
        var takeOutgoing = true
        while picked.count < count {
            let next = takeOutgoing ? (outgoingRest.next() ?? incomingRest.next()) : (incomingRest.next() ?? outgoingRest.next())
            guard let song = next else { break }
            takeOutgoing.toggle()
            guard !seen.contains(song.id) else { continue }
            seen.insert(song.id)
            picked.append(song)
        }
        let outgoingIDs = Set(outgoing.map(\.id))
        func side(_ song: Song) -> Int {
            switch (outgoingIDs.contains(song.id), incomingIDs.contains(song.id)) {
            case (true, false): return 0
            case (true, true): return 1
            default: return 2
            }
        }
        return [0, 1, 2].flatMap { group in picked.filter { side($0) == group } }
    }
}
