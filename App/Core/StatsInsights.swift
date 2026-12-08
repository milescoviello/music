import Foundation

/// The engine's batch, as it crosses. `Play` and `Album` both carry the app's own camelCase
/// property names -- and `at`, the release years, in the seconds-since-2001 Foundation writes
/// -- so the log and the library go to the engine as they are.
private enum InsightsWire {
    static func plays(_ plays: [ListeningHistory.Play]) -> String {
        (try? JSONEncoder().encode(plays)).flatMap { String(data: $0, encoding: .utf8) } ?? "[]"
    }

    static func albums(_ albums: [Album]) -> String {
        (try? JSONEncoder().encode(albums)).flatMap { String(data: $0, encoding: .utf8) } ?? "[]"
    }
}

// MARK: - The batch's keys, mirrored

/// The lately batch. Every key is the engine's camelCase, the ID keys spelled
/// songID/albumID/artistID, so a drift fails the decode rather than rendering the wrong row.
private struct InsightsLately: Decodable {
    let movers: InsightsMovers
    let onRepeat: [InsightsRow]
    let newToYou: InsightsNewToYou
}

private struct InsightsMovers: Decodable {
    let rise: [InsightsMover]
    let cooling: [InsightsMover]
}

private struct InsightsMover: Decodable {
    let artist: InsightsRow
    let recent: Int
    let before: Int
}

private struct InsightsRow: Decodable {
    let id: String
    let title: String
    let subtitle: String?
    let plays: Int
    let songID: String?
    let albumID: String?
    let artistID: String?
    let coverArt: String?
    let seconds: Int
}

private struct InsightsNewToYou: Decodable {
    let artists: [InsightsDiscovery]
    let count: Int
}

private struct InsightsDiscovery: Decodable {
    let artist: String
    let artistID: String?
    let coverArt: String?
    /// Unix seconds, as the engine's first play carries them.
    let firstHeard: Double
    let firstSong: String
    let plays: Int
}

/// The library batch: the decades and the plays of albums the library cannot place.
private struct InsightsLibrary: Decodable {
    let decades: [InsightsDecade]
    let undated: Int
}

private struct InsightsDecade: Decodable {
    let start: Int
    let plays: Int
    let seconds: Int
}

private struct InsightsExplored: Decodable {
    let songsHeard: Int
    let songs: Int
    let albumsHeard: Int
    let albums: Int
    let artistsHeard: Int
    let artists: Int
    let unplayed: [Album]
}

/// The subject as the engine's `ListeningSubject`: the same camelCase keys and the ID keys
/// spelled songID/albumID/artistID, so the engine matches the same plays the screens do.
private struct SubjectWire: Encodable {
    let kind: String
    let title: String
    let artist: String?
    let songID: String?
    let albumID: String?
    let artistID: String?
    let coverArt: String?

    init(_ subject: ListeningSubject) {
        kind = subject.kind.rawValue
        title = subject.title
        artist = subject.artist
        songID = subject.songID
        albumID = subject.albumID
        artistID = subject.artistID
        coverArt = subject.coverArt
    }
}

/// The focus, as the engine's batch carries it. `first`/`last` are unix seconds; the months and
/// the biggest day are ISO dates.
private struct InsightsFocusBatch: Decodable {
    let focus: InsightsFocus?
}

private struct InsightsFocus: Decodable {
    let plays: Int
    let seconds: Int
    let first: Double?
    let firstSong: String?
    let last: Double?
    let days: Int
    let rank: Int?
    let ofKind: Int
    let share: Double
    let byMonth: [InsightsMonth]
    let biggestDay: InsightsBiggestDay?
    let topSongs: [InsightsRow]
    let topAlbums: [InsightsRow]
    let album: String?
    let albumID: String?
}

private struct InsightsMonth: Decodable {
    let month: String
    let plays: Int
}

/// The engine's biggest day crosses as `[date, plays]` -- a two-element array, not an object.
private struct InsightsBiggestDay: Decodable {
    let date: String
    let plays: Int

    init(from decoder: any Decoder) throws {
        var container = try decoder.unkeyedContainer()
        self.date = try container.decode(String.self)
        self.plays = try container.decode(Int.self)
    }
}

/// One day's batch: the plays of the date -- the engine writes them back as the app's own
/// `Play`, so they decode as such and become `ChartPlay`s -- the seconds and the top artists.
private struct InsightsDay: Decodable {
    let plays: [ListeningHistory.Play]
    let seconds: Int
    let artists: [InsightsRow]
}

/// One engine row as the app's chart row: the ids spelled the way the screens spell them.
private func chartRow(_ r: InsightsRow) -> ChartRow {
    ChartRow(id: r.id, title: r.title, subtitle: r.subtitle, plays: r.plays,
             songID: r.songID, albumID: r.albumID, artistID: r.artistID, coverArt: r.coverArt, seconds: r.seconds)
}

/// What Stats works out from the play log past its own figures: lately (On Repeat, On the Rise,
/// Cooling Off, New to You). The engine works them out; Stats reads the batch as it comes, so a
/// section that is empty has nothing to run on.
struct StatsInsights: Sendable {
    var onRepeat: [ChartRow] = []
    var rising: [ListeningInsights.Mover] = []
    var cooling: [ListeningInsights.Mover] = []
    var discoveries: [ListeningInsights.Discovery] = []
    var discoveryCount = 0

    /// The engine's lately batch. One window carries all three, so On Repeat and New to You
    /// take the movers' -- thirty days, five plays, five rows; the count is New to You's
    /// headline whatever the list holds.
    static func of(_ plays: [ListeningHistory.Play]) -> StatsInsights {
        let json = insightsJson(playsJson: InsightsWire.plays(plays), subjectJson: nil, albumsJson: nil,
                                days: 30, minimum: 5, limit: 5)
        guard let data = json.data(using: .utf8),
              let batch = try? JSONDecoder().decode(InsightsLately.self, from: data) else {
            return StatsInsights()
        }
        return StatsInsights(
            onRepeat: batch.onRepeat.map(chartRow),
            rising: batch.movers.rise.map(mover),
            cooling: batch.movers.cooling.map(mover),
            discoveries: batch.newToYou.artists.map(discovery),
            discoveryCount: batch.newToYou.count
        )
    }

    private static func mover(_ m: InsightsMover) -> ListeningInsights.Mover {
        ListeningInsights.Mover(artist: chartRow(m.artist), recent: m.recent, before: m.before)
    }

    private static func discovery(_ d: InsightsDiscovery) -> ListeningInsights.Discovery {
        ListeningInsights.Discovery(artist: d.artist, artistID: d.artistID, coverArt: d.coverArt,
                                    firstHeard: Date(timeIntervalSince1970: d.firstHeard), firstSong: d.firstSong, plays: d.plays)
    }
}

/// The same against the library's album list: the decades, and how much of it has been heard.
struct LibraryInsights: Sendable {
    var decades: [ListeningInsights.Decade] = []
    var undated = 0
    var explored = ListeningInsights.Explored()

    /// The engine's library batch: the decades (with the albums for the years) and the plays of
    /// albums it cannot place, then Library Explored. An empty decades list hides the section.
    static func of(_ plays: [ListeningHistory.Play], albums: [Album]) -> LibraryInsights {
        let playsJSON = InsightsWire.plays(plays)
        let albumsJSON = InsightsWire.albums(albums)

        var decades: [ListeningInsights.Decade] = []
        var undated = 0
        let batch = insightsJson(playsJson: playsJSON, subjectJson: nil, albumsJson: albumsJSON,
                                 days: 30, minimum: 5, limit: 5)
        if let data = batch.data(using: .utf8), let lib = try? JSONDecoder().decode(InsightsLibrary.self, from: data) {
            decades = lib.decades.map { ListeningInsights.Decade(start: $0.start, plays: $0.plays, seconds: $0.seconds) }
            undated = lib.undated
        }

        var explored = ListeningInsights.Explored()
        let heard = exploredJson(playsJson: playsJSON, albumsJson: albumsJSON, favourites: 10, limit: 20)
        if let data = heard.data(using: .utf8), let e = try? JSONDecoder().decode(InsightsExplored.self, from: data) {
            explored = ListeningInsights.Explored(songsHeard: e.songsHeard, songs: e.songs,
                                                 albumsHeard: e.albumsHeard, albums: e.albums,
                                                 artistsHeard: e.artistsHeard, artists: e.artists, unplayed: e.unplayed)
        }
        return LibraryInsights(decades: decades, undated: undated, explored: explored)
    }
}

extension ListeningInsights {
    /// The engine's focus for one subject over the whole log -- the same figures the phone
    /// worked out, read from the engine's batch. The log crosses as the app's own `Play` JSON;
    /// `first`/`last` come back as unix seconds and the months and the biggest day as ISO dates.
    static func engineFocus(_ plays: [ListeningHistory.Play], _ subject: ListeningSubject) -> Focus {
        let subjectJSON = (try? JSONEncoder().encode(SubjectWire(subject))).flatMap { String(data: $0, encoding: .utf8) }
        let json = insightsJson(playsJson: InsightsWire.plays(plays), subjectJson: subjectJSON, albumsJson: nil,
                                days: 30, minimum: 5, limit: 5)
        guard let data = json.data(using: .utf8),
              let batch = try? JSONDecoder().decode(InsightsFocusBatch.self, from: data),
              let focus = batch.focus else {
            return Focus()
        }
        return focus.intoInsights()
    }

    /// The engine's day: the plays of one date, read from `biggest_day_json`. A day with no
    /// plays gives empty plays -- the view says so -- never a missing day.
    static func engineDay(_ plays: [ListeningHistory.Play], _ date: Date, calendar: Calendar = .current) -> Day {
        let start = calendar.startOfDay(for: date)
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd"
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = calendar.timeZone
        let iso = formatter.string(from: start)
        let json = biggestDayJson(playsJson: InsightsWire.plays(plays), date: iso)
        guard let data = json.data(using: .utf8),
              let day = try? JSONDecoder().decode(InsightsDay.self, from: data) else {
            return Day(date: start, plays: [], seconds: 0, artists: [])
        }
        return Day(date: start, plays: day.plays.map(\.chartPlay), seconds: day.seconds, artists: day.artists.map(chartRow))
    }
}

private extension InsightsFocus {
    /// The engine's focus as the screens' `Focus`: the unix seconds become dates, the ISO
    /// months and biggest day are read back as dates in the phone's own calendar.
    func intoInsights() -> ListeningInsights.Focus {
        let calendar = Calendar.current
        let formatter = DateFormatter()
        formatter.dateFormat = "yyyy-MM-dd"
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = calendar.timeZone
        func date(_ value: String) -> Date? { formatter.date(from: value) }
        var out = ListeningInsights.Focus()
        out.plays = plays
        out.seconds = seconds
        out.first = first.map { Date(timeIntervalSince1970: $0) }
        out.firstSong = firstSong
        out.last = last.map { Date(timeIntervalSince1970: $0) }
        out.days = days
        out.rank = rank
        out.ofKind = ofKind
        out.share = share
        out.byMonth = byMonth.map { MonthPlays(month: date($0.month) ?? .distantPast, plays: $0.plays) }
        out.biggestDay = biggestDay.flatMap { day in date(day.date).map { (date: $0, plays: day.plays) } }
        out.topSongs = topSongs.map(chartRow)
        out.topAlbums = topAlbums.map(chartRow)
        out.album = album
        out.albumID = albumID
        return out
    }
}