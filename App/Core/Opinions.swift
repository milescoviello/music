import Foundation

/// His own word on the music: a score from 0 to 10 in tenths for a song, an album or an
/// artist, a pick of the better of two songs, and a note of his thoughts.
///
/// Navidrome keeps whole stars, 0 to 5, so a score lives in the sonic service's log of
/// opinions (`OpinionStore`), shared by every device the way plays and skips are, and the
/// stars it rounds to go to Navidrome too, for everything else that reads them. Each
/// opinion is an event with its own id, kept as it came: the state is the log folded up
/// (`Ledger`), the latest word on each thing winning, so the same event arriving twice or
/// late changes nothing.
///
/// Picks make a ranking of their own (`Ranking`): a Bradley-Terry fit, each song a strength,
/// the chance one beats another their ratio. A song's score is the one he gave it; without
/// one, once picks have placed it, the one its strength puts it at; without that, a guess
/// from its old stars. His call (12-07): picks set a score, and old stars are only a guess.
enum Opinions {
    enum About: String, Codable, Sendable, CaseIterable {
        case song, album, artist
    }

    /// What an opinion is about, as shown without a fetch: what it was when the opinion was
    /// made, on the copy it was made on.
    struct Item: Codable, Sendable, Hashable {
        var about: About
        /// Navidrome's id for that copy: what plays, opens and gets the stars.
        var id: String
        /// The song's title, or the album's or artist's name.
        var title: String
        var artist: String?
        var album: String?
        var albumID: String?
        var artistID: String?
        var coverArt: String?
        var duration: Int?

        /// One for every copy. Both libraries hold their own copies of a recording and an
        /// album under their own ids, so songs and albums go by name and artist
        /// (`MixEngine.identity`), and artists by name.
        var subject: Subject {
            switch about {
            case .song: return Subject(about: .song, key: MixEngine.identity(title: title, artist: artist))
            case .album: return Subject(about: .album, key: MixEngine.identity(title: title, artist: artist))
            case .artist: return Subject(about: .artist, key: title.lowercased().trimmingCharacters(in: .whitespacesAndNewlines))
            }
        }
    }

    struct Subject: Codable, Sendable, Hashable {
        var about: About
        var key: String
    }

    enum Result: String, Codable, Sendable {
        /// The first song, or the second, was the better; they were about the same; or he
        /// could not say, which counts for nothing but is kept, so the pair is not offered
        /// again straight away.
        case a, b, tie, skip
    }

    /// One opinion, as the log keeps it.
    struct Event: Codable, Sendable, Equatable, Identifiable {
        enum Kind: String, Codable, Sendable {
            case score, note, pick, unpick
        }

        var id: String
        var kind: Kind
        /// Seconds since 1970.
        var at: Double
        /// A score or a note: what it is about.
        var item: Item?
        /// A score, 0 to 10 in tenths; none takes it back.
        var score: Double?
        /// A note's words; empty takes it back.
        var text: String?
        /// A pick: the two songs and which won.
        var a: Item?
        var b: Item?
        var result: Result?
        /// Where the pair came from (`Source.rawValue`), for the stats.
        var from: String?
        /// An undone pick: its id.
        var pick: String?

        static func score(_ value: Double?, for item: Item, at date: Date = .now) -> Event {
            Event(id: UUID().uuidString, kind: .score, at: date.timeIntervalSince1970, item: item,
                  score: value.map(Opinions.tenth))
        }

        static func note(_ text: String, for item: Item, at date: Date = .now) -> Event {
            Event(id: UUID().uuidString, kind: .note, at: date.timeIntervalSince1970, item: item, text: text)
        }

        static func pick(_ a: Item, _ b: Item, _ result: Result, from source: Source?, at date: Date = .now) -> Event {
            Event(id: UUID().uuidString, kind: .pick, at: date.timeIntervalSince1970, a: a, b: b, result: result,
                  from: source?.rawValue)
        }

        static func unpick(_ id: String, at date: Date = .now) -> Event {
            Event(id: UUID().uuidString, kind: .unpick, at: date.timeIntervalSince1970, pick: id)
        }
    }

    /// Where a pair of songs to choose between comes from.
    enum Source: String, Codable, Sendable, CaseIterable {
        /// Songs with scores near each other, whose order is least settled.
        case close
        /// The songs played most.
        case played
        /// One album's songs, or one artist's.
        case album, artist
        /// The song playing against the rest of the queue.
        case queue

        var title: String {
            switch self {
            case .close: return "Close in Score"
            case .played: return "Most Played"
            case .album: return "This Album"
            case .artist: return "This Artist"
            case .queue: return "The Queue"
            }
        }
    }

    // MARK: - Scores

    /// The nearest tenth, from 0 to 10.
    static func tenth(_ value: Double) -> Double {
        (min(10, max(0, value)) * 10).rounded() / 10
    }

    /// "8.7", whatever the language: a score is always said with one decimal and a point.
    static func text(_ value: Double) -> String {
        let tenths = Int((tenth(value) * 10).rounded())
        return "\(tenths / 10).\(tenths % 10)"
    }

    /// The whole stars a score rounds to for Navidrome: each star two points, up to 2.0 one
    /// star, 2.1 to 4.0 two, and so on, so 8.1 and up is five. A score of nothing is still a
    /// score, one star; no score at all is no stars.
    static func stars(for score: Double) -> Int {
        max(1, min(5, Int((tenth(score) / 2 - 0.0001).rounded(.up))))
    }

    /// Old stars as a starting guess on the new scale: the middle of what they round from, so
    /// five stars (8.1 to 10) is 9.0 and four is 7.0. Doubled, every five-star song was a 10 and
    /// picks had nowhere above them to put the best.
    static func guess(stars: Int) -> Double? {
        stars > 0 ? Double(min(stars, 5) * 2 - 1) : nil
    }

    enum Basis: Sendable, Equatable {
        /// He gave it.
        case yours
        /// Where picks put it.
        case picks
        /// A guess from old stars (`guess(stars:)`).
        case stars
    }

    struct Score: Sendable, Equatable {
        var value: Double
        var basis: Basis

        var text: String { Opinions.text(value) }
    }

    /// A thing's score: his, else picks', else its old stars'.
    static func score(of subject: Subject, ledger: Ledger, ranking: Ranking, stars: Int) -> Score? {
        if let given = ledger.scores[subject] { return Score(value: given.value, basis: .yours) }
        if let placed = ranking.score(of: subject) { return Score(value: placed, basis: .picks) }
        if let guess = guess(stars: stars) { return Score(value: guess, basis: .stars) }
        return nil
    }

    // MARK: - The log, folded up

    struct Given: Sendable, Equatable {
        var value: Double
        var at: Date
        var item: Item
    }

    struct Note: Sendable, Equatable {
        var text: String
        var at: Date
        var item: Item
    }

    struct Pick: Sendable, Equatable, Identifiable {
        var id: String
        var a: Subject
        var b: Subject
        var result: Result
        var at: Date
        var from: Source?
    }

    struct Ledger: Sendable {
        private(set) var scores: [Subject: Given] = [:]
        private(set) var notes: [Subject: Note] = [:]
        /// Every pick not taken back, oldest first.
        private(set) var picks: [Pick] = []
        /// The latest look of everything an opinion is about, picks' songs included.
        private(set) var items: [Subject: Item] = [:]

        init(_ events: [Event] = []) {
            // In order, so the latest word wins; the id settles two at the same moment.
            let ordered = events.sorted { ($0.at, $0.id) < ($1.at, $1.id) }
            let undone = Set(ordered.compactMap { $0.kind == .unpick ? $0.pick : nil })
            for event in ordered {
                let date = Date(timeIntervalSince1970: event.at)
                switch event.kind {
                case .score:
                    guard let item = event.item else { continue }
                    items[item.subject] = item
                    if let value = event.score {
                        scores[item.subject] = Given(value: Opinions.tenth(value), at: date, item: item)
                    } else {
                        scores[item.subject] = nil
                    }
                case .note:
                    guard let item = event.item else { continue }
                    items[item.subject] = item
                    let text = (event.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                    notes[item.subject] = text.isEmpty ? nil : Note(text: text, at: date, item: item)
                case .pick:
                    guard let a = event.a, let b = event.b, let result = event.result,
                          !undone.contains(event.id), a.subject != b.subject
                    else { continue }
                    items[a.subject] = a
                    items[b.subject] = b
                    picks.append(Pick(id: event.id, a: a.subject, b: b.subject, result: result, at: date,
                                      from: event.from.flatMap(Source.init(rawValue:))))
                case .unpick:
                    continue
                }
            }
        }
    }

    // MARK: - The ranking

    struct Ranking: Sendable {
        /// Picks (ties included, can't-says not) before a song's place is trusted enough to
        /// give it a score.
        static let placedAt = 4

        struct Entry: Sendable, Equatable {
            /// Log strength: a song one point above another beats it e:1, about 73% of the time.
            var strength: Double
            var games: Int
            /// Ties count half.
            var wins: Double
            /// 1 for the best, among songs placed.
            var rank: Int?
            /// What its strength comes to on his scale, once placed.
            var score: Double?
        }

        private(set) var entries: [Subject: Entry] = [:]
        /// Placed songs, best first.
        private(set) var order: [Subject] = []

        static let empty = Ranking(picks: [], anchors: [:])

        /// `anchors` are scores he gave and old stars' guesses, each with a weight: what puts
        /// strengths on his scale.
        init(picks: [Pick], anchors: [Subject: (score: Double, weight: Double)]) {
            var index: [Subject: Int] = [:]
            var subjects: [Subject] = []
            func number(_ subject: Subject) -> Int {
                if let found = index[subject] { return found }
                index[subject] = subjects.count
                subjects.append(subject)
                return subjects.count - 1
            }
            var wins: [Double] = []
            var games: [Int] = []
            var pairs: [Int: [Int: Double]] = [:]
            for pick in picks where pick.result != .skip {
                let a = number(pick.a), b = number(pick.b)
                while wins.count < subjects.count { wins.append(0); games.append(0) }
                switch pick.result {
                case .a: wins[a] += 1
                case .b: wins[b] += 1
                default: wins[a] += 0.5; wins[b] += 0.5
                }
                games[a] += 1
                games[b] += 1
                pairs[a, default: [:]][b, default: 0] += 1
                pairs[b, default: [:]][a, default: 0] += 1
            }
            guard !subjects.isEmpty else { return }
            let strengths = Self.fit(wins: wins, pairs: pairs, count: subjects.count)

            // Placed songs onto his scale. Scores 0..10 as odds, logit(score / 10), against
            // strength: a line through the anchored songs, its slope the ratio of their
            // spreads so it is not flattened by how rough picks and old stars both are, and
            // back through the logistic, so the best songs come close to 10 and never pass it.
            var xs: [Double] = [], ys: [Double] = [], ws: [Double] = []
            for (i, subject) in subjects.enumerated() where games[i] >= Self.placedAt {
                guard let anchor = anchors[subject] else { continue }
                let p = min(0.97, max(0.03, anchor.score / 10))
                xs.append(strengths[i])
                ys.append(log(p / (1 - p)))
                ws.append(anchor.weight)
            }
            let line = Self.line(xs: xs, ys: ys, weights: ws)

            for (i, subject) in subjects.enumerated() {
                let placed = games[i] >= Self.placedAt
                let score = placed ? Opinions.tenth(10 / (1 + exp(-(line.a + line.b * strengths[i])))) : nil
                entries[subject] = Entry(strength: strengths[i], games: games[i], wins: wins[i], rank: nil, score: score)
            }
            order = subjects.filter { entries[$0]?.score != nil }
                .sorted { (entries[$0]?.strength ?? 0, $0.key) > (entries[$1]?.strength ?? 0, $1.key) }
            for (place, subject) in order.enumerated() { entries[subject]?.rank = place + 1 }
        }

        func entry(_ subject: Subject) -> Entry? { entries[subject] }
        func score(of subject: Subject) -> Double? { entries[subject]?.score }
        func strength(of subject: Subject) -> Double? { entries[subject]?.strength }
        func games(of subject: Subject) -> Int { entries[subject]?.games ?? 0 }

        /// Hunter's MM iteration for Bradley-Terry, each song also given one win and one
        /// loss against a song of strength 1: a weak prior, so a song that won every pick
        /// stays finite, and the scale is pinned without normalising.
        static func fit(wins: [Double], pairs: [Int: [Int: Double]], count: Int) -> [Double] {
            var power = [Double](repeating: 1, count: count)
            for _ in 0..<500 {
                var next = power
                var moved = 0.0
                for i in 0..<count {
                    var denominator = 2 / (power[i] + 1)
                    for (j, n) in pairs[i] ?? [:] { denominator += n / (power[i] + power[j]) }
                    next[i] = (wins[i] + 1) / denominator
                    moved = max(moved, abs(log(next[i] / power[i])))
                }
                power = next
                if moved < 1e-7 { break }
            }
            return power.map { log($0) }
        }

        /// Through the weighted means, slope the ratio of the weighted spreads where the two
        /// rise together. Too few anchors, or none that disagree, and strength 0 sits at the
        /// anchors' mean (5.0 with none), a point of strength two points of odds.
        static func line(xs: [Double], ys: [Double], weights: [Double]) -> (a: Double, b: Double) {
            let total = weights.reduce(0, +)
            guard total > 0 else { return (0, 1) }
            let mx = zip(xs, weights).reduce(0) { $0 + $1.0 * $1.1 } / total
            let my = zip(ys, weights).reduce(0) { $0 + $1.0 * $1.1 } / total
            var sxx = 0.0, syy = 0.0, sxy = 0.0
            for i in xs.indices {
                let dx = xs[i] - mx, dy = ys[i] - my
                sxx += weights[i] * dx * dx
                syy += weights[i] * dy * dy
                sxy += weights[i] * dx * dy
            }
            guard xs.count >= 5, sxx > 1e-9, syy > 1e-9, sxy > 0 else { return (my - mx, 1) }
            let b = (syy / sxx).squareRoot()
            return (my - b * mx, b)
        }
    }

    // MARK: - Choosing a pair

    /// The next two songs to choose between, from `pool` (`first`, when given, is one of
    /// them: the song playing, for the queue). The first is one of the least-picked; the
    /// second the nearest to it in strength (or in score, for songs not yet picked) among
    /// those little picked, and not one it was put against lately. The two come in either
    /// order, so neither side is the incumbent.
    static func pair<G: RandomNumberGenerator>(
        from pool: [Item],
        first fixed: Item? = nil,
        ranking: Ranking,
        scores: [Subject: Double],
        picks: [Pick],
        using generator: inout G
    ) -> (Item, Item)? {
        var seen = Set<Subject>()
        let songs = pool.filter { $0.about == .song && seen.insert($0.subject).inserted }
        guard songs.count >= 2 || (fixed != nil && songs.contains { $0.subject != fixed?.subject }) else { return nil }

        var met: [Subject: [Subject: Int]] = [:]
        let lately = Set(picks.suffix(30).map { Self.pairKey($0.a, $0.b) })
        for pick in picks {
            met[pick.a, default: [:]][pick.b, default: 0] += 1
            met[pick.b, default: [:]][pick.a, default: 0] += 1
        }
        let first: Item
        if let fixed {
            first = fixed
        } else {
            let fewest = songs.map { ranking.games(of: $0.subject) }.min() ?? 0
            let least = songs.filter { ranking.games(of: $0.subject) <= fewest + 1 }
            first = least.randomElement(using: &generator) ?? songs[0]
        }
        let a = first.subject
        func distance(_ b: Subject) -> Double {
            if let x = ranking.strength(of: a), let y = ranking.strength(of: b) { return abs(x - y) }
            if let x = scores[a], let y = scores[b] { return abs(x - y) / 2 }
            return 1.5
        }
        var best: (Item, Double)?
        for song in songs where song.subject != a {
            let b = song.subject
            var cost = distance(b) + 0.25 * Double(ranking.games(of: b))
            cost += 2 * Double(met[a]?[b] ?? 0)
            if lately.contains(pairKey(a, b)) { cost += 10 }
            cost += Double.random(in: 0..<0.4, using: &generator)
            if best == nil || cost < best!.1 { best = (song, cost) }
        }
        guard let second = best?.0 else { return nil }
        return Bool.random(using: &generator) ? (first, second) : (second, first)
    }

    private static func pairKey(_ a: Subject, _ b: Subject) -> String {
        a.key < b.key ? "\(a.key)\u{1F}\(b.key)" : "\(b.key)\u{1F}\(a.key)"
    }

    // MARK: - Stats

    struct Summary: Sendable {
        var picks = 0
        var ties = 0
        var lastWeek = 0
        var placed = 0
        /// Songs by where their score comes from.
        var yours = 0
        var fromPicks = 0
        var fromStars = 0
        /// Songs scored 0 up to 1, 1 up to 2, ... 9 to 10 (10 counts in the last).
        var spread = [Int](repeating: 0, count: 10)
        var average: Double?
        /// Placed songs, best first.
        var top: [Ranked] = []
        /// Scores he gave that picks put a point or more away, furthest first.
        var disagreements: [Disagreement] = []
        /// Albums and artists by the average of their songs' scores, three songs or more.
        var albums: [Group] = []
        var artists: [Group] = []
        var notes = 0
    }

    struct Ranked: Sendable, Equatable {
        var item: Item
        var rank: Int
        var score: Double
        var games: Int
        var wins: Double
    }

    struct Disagreement: Sendable, Equatable {
        var item: Item
        var yours: Double
        var picks: Double
    }

    struct Group: Sendable, Equatable {
        var title: String
        var artist: String?
        var id: String?
        var average: Double
        var songs: Int
    }

    /// `stars` are the old stars of songs, by subject, with what they look like.
    static func summary(
        ledger: Ledger, ranking: Ranking, stars: [Subject: (stars: Int, item: Item)], now: Date = .now, top count: Int = 25
    ) -> Summary {
        var summary = Summary()
        summary.picks = ledger.picks.filter { $0.result != .skip }.count
        summary.ties = ledger.picks.filter { $0.result == .tie }.count
        let weekAgo = now.addingTimeInterval(-7 * 86_400)
        summary.lastWeek = ledger.picks.filter { $0.at >= weekAgo && $0.result != .skip }.count
        summary.placed = ranking.order.count
        summary.notes = ledger.notes.count

        var songs = Set(ledger.scores.keys.filter { $0.about == .song })
        songs.formUnion(ranking.order)
        songs.formUnion(stars.keys.filter { $0.about == .song })
        var albums: [String: (title: String, artist: String?, id: String?, total: Double, count: Int)] = [:]
        var artists: [String: (title: String, id: String?, total: Double, count: Int)] = [:]
        var total = 0.0
        var counted = 0
        for subject in songs {
            guard let score = score(of: subject, ledger: ledger, ranking: ranking, stars: stars[subject]?.stars ?? 0),
                  let item = ledger.items[subject] ?? stars[subject]?.item
            else { continue }
            switch score.basis {
            case .yours: summary.yours += 1
            case .picks: summary.fromPicks += 1
            case .stars: summary.fromStars += 1
            }
            summary.spread[min(9, Int(score.value))] += 1
            total += score.value
            counted += 1
            if let album = item.album, !album.isEmpty {
                let key = MixEngine.identity(title: album, artist: item.artist)
                var entry = albums[key] ?? (album, item.artist, item.albumID, 0, 0)
                entry.total += score.value
                entry.count += 1
                albums[key] = entry
            }
            if let artist = item.artist, !artist.isEmpty {
                let key = artist.lowercased()
                var entry = artists[key] ?? (artist, item.artistID, 0, 0)
                entry.total += score.value
                entry.count += 1
                artists[key] = entry
            }
        }
        summary.average = counted > 0 ? tenth(total / Double(counted)) : nil

        summary.top = ranking.order.prefix(count).compactMap { subject in
            guard let item = ledger.items[subject], let entry = ranking.entry(subject),
                  let rank = entry.rank, let score = entry.score else { return nil }
            return Ranked(item: item, rank: rank, score: score, games: entry.games, wins: entry.wins)
        }
        summary.disagreements = ledger.scores.compactMap { subject, given in
            guard subject.about == .song, let placed = ranking.score(of: subject), abs(placed - given.value) >= 1
            else { return nil }
            return Disagreement(item: given.item, yours: given.value, picks: placed)
        }
        .sorted { abs($0.yours - $0.picks) > abs($1.yours - $1.picks) }
        summary.albums = albums.values.filter { $0.count >= 3 }
            .map { Group(title: $0.title, artist: $0.artist, id: $0.id, average: tenth($0.total / Double($0.count)), songs: $0.count) }
            .sorted { ($0.average, $0.songs) > ($1.average, $1.songs) }
        summary.artists = artists.values.filter { $0.count >= 3 }
            .map { Group(title: $0.title, artist: nil, id: $0.id, average: tenth($0.total / Double($0.count)), songs: $0.count) }
            .sorted { ($0.average, $0.songs) > ($1.average, $1.songs) }
        return summary
    }
}

extension Opinions.Item {
    init(song: Song) {
        self.init(about: .song, id: song.id, title: song.title, artist: song.artist, album: song.album,
                  albumID: song.albumId, artistID: song.artistId, coverArt: song.coverArt, duration: song.duration)
    }

    init(album: Album) {
        self.init(about: .album, id: album.id, title: album.name, artist: album.artist, albumID: album.id,
                  artistID: album.artistId, coverArt: album.coverArt)
    }

    init(album: AlbumRef) {
        self.init(about: .album, id: album.id, title: album.name, artist: album.artist, albumID: album.id,
                  coverArt: album.coverArt)
    }

    init(artist: ArtistRef) {
        self.init(about: .artist, id: artist.id, title: artist.name, artistID: artist.id, coverArt: artist.coverArt)
    }
}

extension Song {
    /// Enough of a song to play it and to find its other copy.
    init(item: Opinions.Item) {
        self.init(id: item.id, title: item.title)
        album = item.album
        albumId = item.albumID
        artist = item.artist
        artistId = item.artistID
        coverArt = item.coverArt
        duration = item.duration
    }
}
