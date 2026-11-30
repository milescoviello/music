import Foundation

/// The spans Plexamp's charts ("Aural Fixations") come in.
enum ChartSpan: String, CaseIterable, Codable, Identifiable, Sendable {
    case week, month, season, year, decade, all

    var id: String { rawValue }

    var title: String {
        switch self {
        case .week: return "Week"
        case .month: return "Month"
        case .season: return "Season"
        case .year: return "Year"
        case .decade: return "Decade"
        case .all: return "All Time"
        }
    }

    /// Plexamp's rule: a period less than this far through (percent) is too young to chart,
    /// so the one before it is shown instead — on the 2nd of the month, last month's chart
    /// says more than two days of this one.
    var minimumProgress: Double? {
        switch self {
        case .week: return 15
        case .month: return 20
        case .season, .year: return 8
        case .decade: return 10
        case .all: return nil
        }
    }
}

enum Hemisphere: String, CaseIterable, Codable, Sendable {
    case north, south
}

/// One chart period: a week, a month, a meteorological season, a year, a decade, or all
/// of it. Foundation-only, so the edges are tested rather than trusted.
struct ChartPeriod: Equatable, Sendable {
    let span: ChartSpan
    let start: Date
    let end: Date

    /// The period to open on: the current one, or the one before if the current is
    /// younger than Plexamp's threshold.
    static func current(_ span: ChartSpan, now: Date = .now, calendar: Calendar = .current) -> ChartPeriod {
        let containing = period(span, containing: now, calendar: calendar)
        guard let minimum = span.minimumProgress else { return containing }
        let length = containing.end.timeIntervalSince(containing.start)
        let progress = now.timeIntervalSince(containing.start) / length * 100
        return progress < minimum ? containing.offset(by: -1, calendar: calendar) : containing
    }

    /// The period `count` steps before (negative) or after this one.
    func offset(by count: Int, calendar: Calendar = .current) -> ChartPeriod {
        guard span != .all, count != 0 else { return self }
        let (component, step) = Self.step(for: span)
        guard let moved = calendar.date(byAdding: component, value: step * count, to: start) else { return self }
        return Self.period(span, containing: moved, calendar: calendar)
    }

    func contains(_ date: Date) -> Bool {
        date >= start && date < end
    }

    /// Whether a later period exists yet.
    func hasNext(now: Date = .now) -> Bool {
        span != .all && end <= now
    }

    func title(hemisphere: Hemisphere = .north, calendar: Calendar = .current) -> String {
        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.timeZone = calendar.timeZone
        let year = calendar.component(.year, from: start)

        switch span {
        case .week:
            formatter.dateStyle = .medium
            let last = calendar.date(byAdding: .day, value: -1, to: end) ?? end
            return "\(formatter.string(from: start)) – \(formatter.string(from: last))"
        case .month:
            formatter.setLocalizedDateFormatFromTemplate("MMMM yyyy")
            return formatter.string(from: start)
        case .season:
            return "\(Self.seasonName(startMonth: calendar.component(.month, from: start), hemisphere: hemisphere)) \(year)"
        case .year:
            return String(year)
        case .decade:
            return "\(year)s"
        case .all:
            return "All Time"
        }
    }

    // MARK: - Edges

    private static func step(for span: ChartSpan) -> (Calendar.Component, Int) {
        switch span {
        case .week: return (.weekOfYear, 1)
        case .month: return (.month, 1)
        case .season: return (.month, 3)
        case .year: return (.year, 1)
        case .decade: return (.year, 10)
        case .all: return (.year, 0)
        }
    }

    private static func period(_ span: ChartSpan, containing date: Date, calendar: Calendar) -> ChartPeriod {
        switch span {
        case .week:
            // ISO weeks, Monday to Sunday, whatever the locale's first weekday: Plexamp's.
            var iso = Calendar(identifier: .iso8601)
            iso.timeZone = calendar.timeZone
            let interval = iso.dateInterval(of: .weekOfYear, for: date)!
            return ChartPeriod(span: span, start: interval.start, end: interval.end)

        case .month:
            let interval = calendar.dateInterval(of: .month, for: date)!
            return ChartPeriod(span: span, start: interval.start, end: interval.end)

        case .season:
            // Meteorological seasons: December, March, June, September.
            let parts = calendar.dateComponents([.year, .month], from: date)
            let month = parts.month!, year = parts.year!
            let (startYear, startMonth): (Int, Int)
            switch month {
            case 12: (startYear, startMonth) = (year, 12)
            case 1, 2: (startYear, startMonth) = (year - 1, 12)
            case 3...5: (startYear, startMonth) = (year, 3)
            case 6...8: (startYear, startMonth) = (year, 6)
            default: (startYear, startMonth) = (year, 9)
            }
            let start = calendar.date(from: DateComponents(year: startYear, month: startMonth, day: 1))!
            let end = calendar.date(byAdding: .month, value: 3, to: start)!
            return ChartPeriod(span: span, start: start, end: end)

        case .year:
            let interval = calendar.dateInterval(of: .year, for: date)!
            return ChartPeriod(span: span, start: interval.start, end: interval.end)

        case .decade:
            let year = calendar.component(.year, from: date)
            let first = year - year % 10
            let start = calendar.date(from: DateComponents(year: first, month: 1, day: 1))!
            let end = calendar.date(from: DateComponents(year: first + 10, month: 1, day: 1))!
            return ChartPeriod(span: span, start: start, end: end)

        case .all:
            return ChartPeriod(span: span, start: .distantPast, end: .distantFuture)
        }
    }

    /// Plexamp's names, flipped south of the equator.
    static func seasonName(startMonth: Int, hemisphere: Hemisphere) -> String {
        let north = hemisphere == .north
        switch startMonth {
        case 3: return north ? "Spring" : "Fall"
        case 6: return north ? "Summer" : "Winter"
        case 9: return north ? "Fall" : "Spring"
        default: return north ? "Winter" : "Summer"
        }
    }
}

/// One play, as the charts need it.
struct ChartPlay: Sendable {
    let songID: String
    let title: String
    let artist: String
    let album: String
    var albumID: String?
    var artistID: String?
    var coverArt: String?
    let at: Date
    /// Seconds, for ranking by minutes. Last and defaulted, so the callers that leave it out still compile.
    var duration = 0
}

/// A charted track, album or artist: what it is, how many plays, and enough to open it.
struct ChartRow: Identifiable, Hashable, Sendable {
    let id: String
    let title: String
    let subtitle: String?
    let plays: Int
    var songID: String?
    var albumID: String?
    var artistID: String?
    var coverArt: String?
    /// The seconds the plays lasted, filled when the chart ranks by minutes.
    var seconds = 0
}

/// What a chart is ranked by: how many times, or how long.
enum ChartMeasure: String, CaseIterable, Identifiable, Sendable {
    case plays, minutes

    var id: String { rawValue }

    var title: String {
        switch self {
        case .plays: return "Plays"
        case .minutes: return "Minutes"
        }
    }
}

enum Charts {
    /// Plexamp's choices for how long a chart is.
    static let limits = [10, 25, 50, 100]

    /// What a play is given as its album when the album is not known. It names no album, so the
    /// album charts leave it out; the artist and song charts still count it.
    static let unknownAlbum = "Unknown Album"

    /// A listened time as a row shows it: minutes, or hours and minutes past an hour.
    static func listened(_ seconds: Int) -> String {
        let hours = seconds / 3_600, minutes = seconds % 3_600 / 60
        return hours > 0 ? "\(hours) h \(minutes) min" : "\(minutes) min"
    }

    /// What a song is counted under: its title and artist, so a copy in each library folder is one song.
    static func trackKey(_ play: ChartPlay) -> String {
        "\(SearchRanking.normalised(play.title))\u{1F}\(SearchRanking.normalised(play.artist))"
    }

    /// What an album is counted under: its name and album artist. A play whose album was not
    /// known is no album: the empty key is left out by `rank`.
    static func albumKey(_ play: ChartPlay) -> String {
        play.album == unknownAlbum ? "" : "\(SearchRanking.normalised(play.album))\u{1F}\(play.artistID ?? SearchRanking.normalised(play.artist))"
    }

    /// What an artist is counted under: the album artist's id where the play has it, else the name.
    static func artistKey(_ play: ChartPlay) -> String {
        play.artistID ?? play.artist
    }

    /// By title and artist, not by song id. The library's two folders hold most songs
    /// twice, under two ids, and a song played from both was two rows, each with part of
    /// its plays: in October 2026, 26 of the songs played had been played from both.
    static func topTracks(_ plays: [ChartPlay], in period: ChartPeriod, limit: Int, by measure: ChartMeasure = .plays) -> [ChartRow] {
        let key = trackKey
        return rank(plays, in: period, limit: limit, by: measure, key: key) { play in
            ChartRow(id: key(play), title: play.title, subtitle: play.artist, plays: 0,
                     songID: play.songID, albumID: play.albumID, artistID: play.artistID, coverArt: play.coverArt)
        }
    }

    /// By name and album artist, not by album id, for the same reason as `topTracks`: an
    /// album held in both folders was two rows, each with part of its plays, and fell down
    /// the chart. The artist is the album artist's id where
    /// the play has it, so a compilation is one album; plays from before ids were recorded
    /// go by the track artist's name.
    ///
    /// The row's id is what it is counted under. By the album's name alone, two artists'
    /// "Greatest Hits" were two rows with one id, and the list showed one of them twice.
    static func topAlbums(_ plays: [ChartPlay], in period: ChartPeriod, limit: Int, by measure: ChartMeasure = .plays) -> [ChartRow] {
        let key = albumKey
        return rank(plays, in: period, limit: limit, by: measure, key: key) { play in
            ChartRow(id: key(play), title: play.album, subtitle: play.artist, plays: 0,
                     albumID: play.albumID, artistID: play.artistID, coverArt: play.coverArt)
        }
    }

    static func topArtists(_ plays: [ChartPlay], in period: ChartPeriod, limit: Int, by measure: ChartMeasure = .plays) -> [ChartRow] {
        rank(plays, in: period, limit: limit, by: measure, key: artistKey) { play in
            ChartRow(id: play.artistID ?? play.artist, title: play.artist, subtitle: nil, plays: 0,
                     artistID: play.artistID, coverArt: play.coverArt)
        }
    }

    /// Copies of one thing as one: an album or a recording the library's two folders both
    /// hold, whose plays the server counts apart under two ids. The first copy of each key
    /// stands for all of them, with every copy's plays added, and the most played come
    /// first; ties keep the order they came in.
    ///
    /// For the server's all-time lists, which listed such copies once each with part of
    /// the plays: four of the ten Most Played albums were a second copy of one above
    /// them, and the most played song of all showed about half its plays.
    static func mergingCopies<T>(
        _ items: [T],
        key: (T) -> String,
        plays: (T) -> Int,
        setPlays: (inout T, Int) -> Void
    ) -> [T] {
        var order: [String] = []
        var first: [String: T] = [:]
        var totals: [String: Int] = [:]
        for item in items {
            let name = key(item)
            if first[name] == nil {
                order.append(name)
                first[name] = item
            }
            totals[name, default: 0] += plays(item)
        }
        var merged: [(offset: Int, total: Int, item: T)] = []
        for (offset, name) in order.enumerated() {
            guard var item = first[name], let total = totals[name] else { continue }
            setPlays(&item, total)
            merged.append((offset: offset, total: total, item: item))
        }
        return merged
            .sorted { $0.total != $1.total ? $0.total > $1.total : $0.offset < $1.offset }
            .map { $0.item }
    }

    /// Albums, as `mergingCopies`: by name and album artist.
    static func mergingCopies(_ albums: [Album]) -> [Album] {
        mergingCopies(
            albums,
            key: { "\(SearchRanking.normalised($0.name))\u{1F}\($0.artistId ?? SearchRanking.normalised($0.artist ?? ""))" },
            plays: { $0.playCount ?? 0 },
            setPlays: { $0.playCount = $1 }
        )
    }

    /// Counts by key within the period. The row is built from the most recent play of
    /// each, so a renamed album or newer artwork wins.
    ///
    /// Ties go to whatever was played on more separate days, then to whoever got there
    /// last. Below the top few, most songs in a week have one or two plays; a song come
    /// back to on three days says more than three plays in one evening's run.
    private static func rank(
        _ plays: [ChartPlay],
        in period: ChartPeriod,
        limit: Int,
        by measure: ChartMeasure,
        key: (ChartPlay) -> String,
        row: (ChartPlay) -> ChartRow
    ) -> [ChartRow] {
        var counts: [String: (count: Int, seconds: Int, latest: ChartPlay, days: Set<Int>)] = [:]
        for play in plays where period.contains(play.at) {
            let name = key(play)
            guard !name.isEmpty else { continue }
            let day = Int((play.at.timeIntervalSinceReferenceDate + Double(TimeZone.current.secondsFromGMT(for: play.at))) / 86_400)
            if let existing = counts[name] {
                counts[name] = (existing.count + 1, existing.seconds + play.duration,
                                play.at > existing.latest.at ? play : existing.latest, existing.days.union([day]))
            } else {
                counts[name] = (1, play.duration, play, [day])
            }
        }

        return counts.values
            .sorted {
                switch measure {
                case .plays where $0.count != $1.count: return $0.count > $1.count
                case .minutes where $0.seconds != $1.seconds: return $0.seconds > $1.seconds
                default: break
                }
                if $0.days.count != $1.days.count { return $0.days.count > $1.days.count }
                return $0.latest.at > $1.latest.at
            }
            .prefix(limit)
            .map { entry in
                let base = row(entry.latest)
                return ChartRow(id: base.id, title: base.title, subtitle: base.subtitle, plays: entry.count,
                                songID: base.songID, albumID: base.albumID, artistID: base.artistID, coverArt: base.coverArt,
                                seconds: entry.seconds)
            }
    }
}
