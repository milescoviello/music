import Foundation

/// One calendar year of the play log: how much was played in it, and who led.
struct ListeningYear: Identifiable, Sendable, Equatable {
    let year: Int
    let plays: Int
    let seconds: Int
    /// The artist with the most plays that year, ties by name; nil in a year with none.
    let topArtist: String?

    var id: Int { year }
}

/// A play as the statistics read it: what it was, how long it lasted and when. The history's
/// `Play` has these (`ListeningHistory.swift`); the statistics take any play that does, so
/// they are tested without a library on disk.
protocol ListenedPlay {
    var title: String { get }
    var artist: String { get }
    var duration: Int { get }
    var at: Date { get }
}

/// The shape of the play log over time: by year, by weekday and by day.
enum ListeningShape {
    /// Every year from the first play's to this one, empty years included, so a gap reads as a
    /// gap rather than being skipped.
    static func years<Play: ListenedPlay>(_ plays: [Play], calendar: Calendar = .current, now: Date = .now) -> [ListeningYear] {
        guard !plays.isEmpty else { return [] }
        var tally: [Int: (plays: Int, seconds: Int, artists: [String: Int])] = [:]
        for play in plays {
            let year = calendar.component(.year, from: play.at)
            var entry = tally[year] ?? (plays: 0, seconds: 0, artists: [:])
            entry.plays += 1
            entry.seconds += play.duration
            entry.artists[play.artist, default: 0] += 1
            tally[year] = entry
        }

        let first = tally.keys.min() ?? calendar.component(.year, from: now)
        let last = max(tally.keys.max() ?? first, calendar.component(.year, from: now))
        return (first...last).map { year in
            let entry = tally[year]
            // The most plays wins; between equals, the name that comes first.
            let top = entry?.artists.max { a, b in
                a.value != b.value ? a.value < b.value : a.key > b.key
            }?.key
            return ListeningYear(year: year, plays: entry?.plays ?? 0, seconds: entry?.seconds ?? 0, topArtist: top)
        }
    }

    /// Plays per day of the week, Sunday first, as the calendar counts them.
    static func byWeekday<Play: ListenedPlay>(_ plays: [Play], calendar: Calendar = .current) -> [Int] {
        var buckets = [Int](repeating: 0, count: 7)
        for play in plays {
            buckets[calendar.component(.weekday, from: play.at) - 1] += 1
        }
        return buckets
    }

    /// Seconds listened on each day, keyed by where the day starts.
    static func secondsByDay<Play: ListenedPlay>(_ plays: [Play], calendar: Calendar = .current) -> [Date: Int] {
        var days: [Date: Int] = [:]
        for play in plays {
            days[calendar.startOfDay(for: play.at), default: 0] += play.duration
        }
        return days
    }
}
