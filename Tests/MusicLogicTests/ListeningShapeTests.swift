import Foundation
import Testing
@testable import MusicLogic

/// A play as the statistics read it, with invented names.
private struct Listen: ListenedPlay {
    let title: String
    let artist: String
    let duration: Int
    let at: Date
}

private var utc: Calendar {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: "UTC")!
    return calendar
}

private func date(_ year: Int, _ month: Int, _ day: Int, _ hour: Int = 12) -> Date {
    utc.date(from: DateComponents(year: year, month: month, day: day, hour: hour))!
}

struct ListeningShapeTests {
    private func play(_ artist: String, _ seconds: Int, at: Date) -> Listen {
        Listen(title: "Song", artist: artist, duration: seconds, at: at)
    }

    // MARK: - Years

    @Test func yearsIncludeTheEmptyOnesBetween() {
        let plays = [
            play("Mira Vale", 200, at: date(2024, 3, 1)),
            play("Mira Vale", 200, at: date(2024, 4, 1)),
            play("The Lanterns", 300, at: date(2024, 5, 1)),
            play("Pale Orchid", 100, at: date(2026, 2, 1)),
            play("Pale Orchid", 100, at: date(2026, 2, 2)),
        ]
        let years = ListeningShape.years(plays, calendar: utc, now: date(2026, 6, 1))
        #expect(years.map(\.year) == [2024, 2025, 2026])
        #expect(years[0] == ListeningYear(year: 2024, plays: 3, seconds: 700, topArtist: "Mira Vale"))
        #expect(years[1] == ListeningYear(year: 2025, plays: 0, seconds: 0, topArtist: nil))
        #expect(years[2].topArtist == "Pale Orchid")
    }

    @Test func aTieInTopArtistGoesToTheFirstName() {
        let plays = [play("The Lanterns", 60, at: date(2025, 1, 5)), play("Glass Harbor", 60, at: date(2025, 1, 6))]
        let years = ListeningShape.years(plays, calendar: utc, now: date(2025, 12, 1))
        #expect(years.first?.topArtist == "Glass Harbor")
    }

    @Test func noPlaysMeansNoYears() {
        let none: [Listen] = []
        #expect(ListeningShape.years(none, calendar: utc, now: date(2026, 6, 1)).isEmpty)
    }

    // MARK: - Weekdays and days

    @Test func weekdaysCountFromSunday() {
        // 29 November 2026 is a Sunday, 30 November a Monday, and 6 December a Sunday again.
        let plays = [
            play("Mira Vale", 60, at: date(2026, 11, 29)),
            play("Mira Vale", 60, at: date(2026, 11, 30)),
            play("Mira Vale", 60, at: date(2026, 12, 6)),
        ]
        let counts = ListeningShape.byWeekday(plays, calendar: utc)
        #expect(counts.count == 7)
        #expect(counts[0] == 2)
        #expect(counts[1] == 1)
        #expect(counts.reduce(0, +) == 3)
    }

    @Test func secondsAddUpByDay() {
        let morning = play("Mira Vale", 200, at: date(2026, 5, 1, 8))
        let night = play("Mira Vale", 300, at: date(2026, 5, 1, 23))
        let days = ListeningShape.secondsByDay([morning, night], calendar: utc)
        #expect(days[utc.startOfDay(for: date(2026, 5, 1))] == 500)
        #expect(days.count == 1)
    }
}

struct ListeningCalendarTests {
    private func day(_ year: Int, _ month: Int, _ day: Int) -> Date {
        utc.date(from: DateComponents(year: year, month: month, day: day))!
    }

    @Test func shadesStepUpWithTheTimeListened() {
        #expect(ListeningCalendar.shade(seconds: 0) == 0)
        #expect(ListeningCalendar.shade(seconds: 1_799) == 1)
        #expect(ListeningCalendar.shade(seconds: 1_800) == 2)
        #expect(ListeningCalendar.shade(seconds: 3_600) == 3)
        #expect(ListeningCalendar.shade(seconds: 7_200) == 4)
        #expect(ListeningCalendar.shade(seconds: 90_000) == 4)
    }

    @Test func aFullYearLaysOutInFiftyThreeWeeks() throws {
        // 1 January 2026 is a Thursday, and so is 31 December: the 53rd column, the fifth row.
        let year = try #require(ListeningCalendar.year(2026, seconds: [:], today: day(2027, 1, 5), calendar: utc))
        #expect(year.cells.count == 365)
        #expect(year.columns == 53)
        #expect(year.cells.first?.date == day(2026, 1, 1))
        #expect(year.cells.first?.column == 0)
        #expect(year.cells.first?.row == 4)
        #expect(year.cells.last?.date == day(2026, 12, 31))
        #expect(year.cells.last?.column == 52)
        #expect(year.cells.last?.row == 4)
    }

    @Test func theCurrentYearStopsAtToday() throws {
        let year = try #require(ListeningCalendar.year(2026, seconds: [:], today: day(2026, 11, 29), calendar: utc))
        #expect(year.cells.count == 333)
        #expect(year.cells.last?.date == day(2026, 11, 29))
    }

    @Test func eachDayTakesItsSeconds() throws {
        let seconds = [day(2026, 5, 1): 4_000]
        let year = try #require(ListeningCalendar.year(2026, seconds: seconds, today: day(2026, 12, 31), calendar: utc))
        let may = try #require(year.cells.first { $0.date == day(2026, 5, 1) })
        #expect(may.seconds == 4_000)
        #expect(may.shade == 3)
        #expect(year.cells.first { $0.date == day(2026, 5, 2) }?.shade == 0)
    }
}

struct SkipStatsTests {
    @Test func mostSkippedCountsACopyInEachLibraryAsOneSong() {
        let skips = [
            SkipMemory.Skip(songID: "copy-a", title: "Glass Harbor", artist: "The Lanterns", at: date(2026, 1, 1), position: 4),
            SkipMemory.Skip(songID: "copy-b", title: "Glass Harbor", artist: "The Lanterns", at: date(2026, 1, 2), position: 2),
            SkipMemory.Skip(songID: "other", title: "Pale Orchid", artist: "Mira Vale", at: date(2026, 1, 3), position: 9),
        ]
        let plays = [
            Listen(title: "Glass Harbor", artist: "The Lanterns", duration: 200, at: date(2026, 2, 1)),
            Listen(title: "Glass Harbor", artist: "The Lanterns", duration: 200, at: date(2026, 2, 2)),
            Listen(title: "Glass Harbor", artist: "The Lanterns", duration: 200, at: date(2026, 2, 3)),
        ]
        let songs = SkipStats.mostSkipped(skips, plays: plays)
        #expect(songs.count == 2)
        #expect(songs.first?.title == "Glass Harbor")
        #expect(songs.first?.skips == 2)
        #expect(songs.first?.plays == 3)
        #expect(songs.last?.title == "Pale Orchid")
        #expect(songs.last?.skips == 1)
        #expect(songs.last?.plays == 0)
    }

    @Test func noSkipsMeansNoSongs() {
        let none: [Listen] = []
        #expect(SkipStats.mostSkipped([], plays: none).isEmpty)
    }
}

struct ChartMeasureTests {
    @Test func aChartRanksByMinutesWhenAskedTo() {
        // Three short plays against one long one: by plays the short song leads, by minutes the long one.
        let short = (0..<3).map { day in
            ChartPlay(songID: "short-\(day)", title: "Short", artist: "Pale Orchid", album: "Singles",
                      at: date(2026, 10, 1 + day), duration: 60)
        }
        let long = [ChartPlay(songID: "long", title: "Long", artist: "Mira Vale", album: "Ballads",
                              at: date(2026, 10, 5), duration: 1_800)]
        let plays = short + long
        let period = ChartPeriod.current(.all, now: date(2026, 11, 1), calendar: utc)

        let byPlays = Charts.topTracks(plays, in: period, limit: 5)
        #expect(byPlays.first?.title == "Short")
        #expect(byPlays.first?.plays == 3)

        let byMinutes = Charts.topTracks(plays, in: period, limit: 5, by: .minutes)
        #expect(byMinutes.first?.title == "Long")
        #expect(byMinutes.first?.seconds == 1_800)
        #expect(byMinutes.last?.seconds == 180)
    }

    @Test func listenedTimeReadsInMinutesThenHours() {
        #expect(Charts.listened(45 * 60) == "45 min")
        #expect(Charts.listened(5 * 3_600 + 12 * 60) == "5 h 12 min")
    }

    @Test func aPlayWithNoKnownAlbumIsNoAlbumRow() {
        let known = ChartPlay(songID: "known", title: "Short", artist: "Pale Orchid", album: "Singles",
                              at: date(2026, 10, 1), duration: 60)
        let unknown = ChartPlay(songID: "unknown", title: "Long", artist: "Pale Orchid", album: Charts.unknownAlbum,
                                at: date(2026, 10, 2), duration: 1_800)
        let period = ChartPeriod.current(.all, now: date(2026, 11, 1), calendar: utc)

        let albums = Charts.topAlbums([known, unknown], in: period, limit: 5, by: .minutes)
        #expect(albums.map(\.title) == ["Singles"])
    }
}
