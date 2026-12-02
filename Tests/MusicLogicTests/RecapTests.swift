import Foundation
import Testing

@testable import MusicLogic

/// The year in music adds up: top songs by plays, the two libraries' copies as one, the
/// longest run of days, and only this year's plays.
struct RecapTests {
    private var calendar: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "America/Los_Angeles")!
        return calendar
    }

    private func at(_ month: Int, _ day: Int, _ hour: Int = 21) -> Date {
        calendar.date(from: DateComponents(year: 2026, month: month, day: day, hour: hour))!
    }

    private func play(_ title: String, by artist: String = "Mira Vale", _ date: Date, minutes: Int = 4, genre: String = "Indie",
                      album: String = "Glass Harbor") -> Recap.Play {
        Recap.Play(title: title, artist: artist, album: album, genre: genre, duration: minutes * 60, at: date)
    }

    private func day(_ year: Int, _ month: Int, _ day: Int, _ hour: Int = 21) -> Date {
        calendar.date(from: DateComponents(year: year, month: month, day: day, hour: hour))!
    }

    @Test func theTopsAndTheTotals() {
        let plays = [
            play("Paper Lanterns", at(9, 1)), play("Paper Lanterns", at(9, 2)), play("paper lanterns", at(9, 3)),
            play("Driftwood", by: "Northwind Choir", at(9, 3)),
            play("Old", by: "Last Year", calendar.date(from: DateComponents(year: 2025, month: 12, day: 31))!),
        ]
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.plays == 4)
        #expect(recap.minutes == 16)
        #expect(recap.topSongs.first?.name == "Paper Lanterns")
        #expect(recap.topSongs.first?.plays == 3)
        #expect(recap.topArtists.map(\.name) == ["Mira Vale", "Northwind Choir"])
        #expect(recap.songCount == 2)
    }

    @Test func artistsAreRankedByTimeListened() {
        let plays = [play("A", by: "Short", at(9, 1), minutes: 2), play("B", by: "Short", at(9, 2), minutes: 2),
                     play("C", by: "Long", at(9, 3), minutes: 9)]
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.topArtists.map(\.name) == ["Long", "Short"])
    }

    @Test func theLongestRunOfDays() {
        let days = [1, 2, 3, 5, 6, 7, 8, 20]
        let recap = Recap.make(days.map { play("A", at(10, $0)) }, year: 2026, calendar: calendar)
        #expect(recap.longestStreak == 4)
    }

    @Test func theBiggestDayTheHourAndTheMonths() {
        let plays = [
            play("A", at(10, 1, 9)), play("B", at(10, 4, 21), minutes: 30), play("C", at(10, 4, 21)),
            play("D", by: "Northwind Choir", at(11, 2, 21)),
        ]
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.biggestDay?.minutes == 34)
        #expect(recap.favouriteHour == 21)
        #expect(recap.months.map(\.month) == [10, 11])
        #expect(recap.months.last?.artist == "Northwind Choir")
        #expect(Recap.hourName(21) == "9 PM")
        #expect(Recap.hourName(0) == "12 AM")
    }

    @Test func nothingPlayedIsEmpty() {
        #expect(Recap.make([], year: 2026).isEmpty)
    }

    @Test func everyYearWithPlaysNewestFirstAndThisYearAlways() {
        let years = [2023, 2024, 2025, 2026].map { year in
            ListeningYear(year: year, plays: year == 2024 || year == 2026 ? 0 : 5, seconds: 0, topArtist: nil)
        }
        #expect(Recap.years(years, thisYear: 2026).map(\.year) == [2026, 2025, 2023])
        #expect(Recap.years([], thisYear: 2026).isEmpty)
    }

    // MARK: - The 2026 stories

    @Test func theReceiptCountsEachMonthAndKnowsWhenASongWasFirstPlayed() {
        let plays = [
            play("Paper Lanterns", day(2024, 5, 1)),
            play("Paper Lanterns", at(1, 3)), play("Paper Lanterns", at(1, 9)), play("Paper Lanterns", at(3, 2), minutes: 6),
            play("Driftwood", by: "Northwind Choir", at(2, 1)),
        ]
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        let song = recap.topSongs[0]
        #expect(song.monthlyPlays == [2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        #expect(song.monthlyMinutes[2] == 6)
        #expect(song.peakMonth == 1)
        #expect(song.firstPlayed == day(2024, 5, 1))
        #expect(recap.introTrack?.name == "Paper Lanterns")
    }

    @Test func eachGenreHasItsMostPlayedSongForASample() {
        let plays = [
            play("Static Bloom", by: "Volt Hour", at(4, 1), genre: "Techno"), play("Static Bloom", by: "Volt Hour", at(4, 2), genre: "Techno"),
            play("Low Tide", by: "Volt Hour", at(4, 3), genre: "Techno"), play("Paper Lanterns", at(4, 4)),
        ]
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.genreSongs["Techno"]?.name == "Static Bloom")
        #expect(recap.genreSongs["Indie"]?.name == "Paper Lanterns")
    }

    @Test func tradingCardsForTheTopFiveSaySomethingTrue() {
        var plays: [Recap.Play] = []
        for d in 1...10 { plays.append(play("Paper Lanterns", at(6, d), minutes: 10)) }
        plays.append(play("Driftwood", by: "Northwind Choir", at(6, 11)))
        plays.append(play("Driftwood", by: "Northwind Choir", day(2025, 1, 1)))
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        let cards = recap.artistCards
        #expect(cards.map(\.rank) == [1, 2])
        #expect(cards[0].standout == "96% of everything you played")
        #expect(cards[0].longestRun == 10)
        #expect(cards[0].topSong == "Paper Lanterns")
        #expect(cards[0].isNew)
        #expect(!cards[1].isNew)
        // With nothing before the year, nobody is new.
        let fresh = Recap.make(plays.filter { calendar.component(.year, from: $0.at) == 2026 }, year: 2026, calendar: calendar)
        #expect(!fresh.artistCards[0].isNew)
    }

    @Test func soundStatusMarriedWhenOneArtistOwnsTheDays() {
        var plays: [Recap.Play] = []
        for d in 1...20 { plays.append(play("Paper Lanterns", at(7, d))) }
        plays.append(play("Driftwood", by: "Northwind Choir", at(7, 21)))
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.soundStatus?.kind == .married)
        #expect(recap.soundStatus?.line.hasPrefix("95% of your listening days went to Mira Vale") == true)
    }

    @Test func soundStatusLoveTriangleWhenTwoArtistsSplitIt() {
        // Each owns half the days, which alone would read as married.
        let plays = (1...20).map { d in
            d.isMultiple(of: 2) ? play("Paper Lanterns", at(7, d), minutes: 5) : play("Driftwood", by: "Northwind Choir", at(7, d), minutes: 6)
        }
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.soundStatus?.kind == .loveTriangle)
    }

    @Test func soundStatusComplicatedWhenHalfOfItIsSkipped() {
        let plays = (1...10).map { play("Song \($0)", by: "Artist \($0)", at(7, $0)) }
        let skips = (1...10).map { at(7, $0, 10) }
        let recap = Recap.make(plays, year: 2026, calendar: calendar, skips: skips)
        #expect(recap.skips == 10)
        #expect(recap.soundStatus?.kind == .complicated)
        #expect(recap.soundStatus?.line == "You skipped 10 songs, 50% of what you started.")
    }

    @Test func listeningAgeFromTheMiddleOfTheReleaseYears() {
        let thisYear = (1...30).map { play("Song \($0)", at(5, $0 % 28 + 1), album: $0 <= 20 ? "Old" : "New") }
        let lastYear = (1...30).map { play("Song \($0)", day(2025, 5, $0 % 28 + 1), album: "New") }
        let recap = Recap.make(thisYear + lastYear, year: 2026, calendar: calendar) { $0.album == "Old" ? 1998 : 2024 }
        let age = recap.listeningAge
        #expect(age?.era == 1998)
        #expect(age?.age == 2026 - 1998 + 18)
        #expect(age?.eraName == "the late 90s")
        #expect(age?.lastYearAge == 2025 - 2024 + 18)
        #expect(age?.change == .older)
        #expect(age?.changeLine == "You grew up: your listening went back from the mid 2020s to the late 90s.")
        #expect(Recap.ListeningAge.name(2011) == "the early 2010s")
        #expect(Recap.ListeningAge.name(2005) == "the mid 2000s")
        // Too little with a year to say anything.
        #expect(Recap.make(Array(thisYear.prefix(5)), year: 2026, calendar: calendar) { _ in 2000 }.listeningAge == nil)
    }

    @Test func aPlaceAndABookFromTheGenreAndTheHour() {
        let plays = (1...5).map { play("Static \($0)", by: "Volt Hour", at(4, $0, 23), genre: "Deep House") }
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        #expect(recap.place?.name == "A warehouse after the doors close")
        #expect(recap.place?.reason == "Because you played Deep House most, mostly after dark.")
        #expect(recap.book?.title == "Till Death Do Us Play")
        #expect(recap.book?.subtitle == "A Deep House story, written mostly after dark")
    }

    @Test func theTimeMachineLooksBackOverEveryEarlierYear() {
        let plays = [
            play("Paper Lanterns", day(2023, 3, 1)), play("Paper Lanterns", day(2023, 3, 2)),
            play("Driftwood", by: "Northwind Choir", day(2024, 3, 1), minutes: 30),
            play("Paper Lanterns", day(2024, 3, 2)),
            play("Now", at(3, 1)),
        ]
        let machine = Recap.make(plays, year: 2026, calendar: calendar).timeMachine
        #expect(machine?.years.map(\.year) == [2024, 2023])
        #expect(machine?.years.first?.topArtist == "Northwind Choir")
        #expect(machine?.years.last?.topSong == "Paper Lanterns")
        #expect(machine?.constant?.name == "Mira Vale")
        #expect(machine?.constant?.years == 2)
        #expect(machine?.biggest?.year == 2024)
        #expect(Recap.make([play("Now", at(3, 1))], year: 2026, calendar: calendar).timeMachine == nil)
    }

    // MARK: - With other listeners

    private func listener(_ alias: String, listens: Int, artists: Int, top: String, share: Double,
                          shared: [(String, Int)]) -> Recap.Listener {
        Recap.Listener(alias: alias, similarity: 0.4, listens: listens, artists: artists, topArtist: top, topShare: share,
                       shared: shared.map { Recap.Listener.Shared(name: $0.0, listens: $0.1) })
    }

    @Test func thePartyHandsOutAwardsAndAsksWhoPlayedOneArtistMost() throws {
        var plays: [Recap.Play] = []
        for d in 1...20 { plays.append(play("Paper Lanterns", at(5, d))) }
        for d in 1...5 { plays.append(play("Driftwood", by: "Northwind Choir", at(6, d))) }
        let recap = Recap.make(plays, year: 2026, calendar: calendar)
        let twin = listener("The Mira Vale fan", listens: 900, artists: 120, top: "Mira Vale", share: 0.3,
                            shared: [("Mira Vale", 270), ("Northwind Choir", 40)])
        let other = listener("The Volt Hour fan", listens: 50, artists: 300, top: "Volt Hour", share: 0.9, shared: [("Mira Vale", 3)])
        let party = try #require(Recap.Party.make(recap, company: Recap.Company(range: "this_year", twin: twin, party: [twin, other])))
        #expect(party.guests.map(\.name) == ["You", "The Mira Vale fan", "The Volt Hour fan"])
        #expect(party.awards.map(\.winner) == ["The Mira Vale fan", "The Volt Hour fan", "The Volt Hour fan", "The Mira Vale fan"])
        #expect(party.awards[3].why == "2 of your artists in common, Mira Vale most of all")
        let quiz = try #require(party.quiz)
        #expect(quiz.question == "Who played Mira Vale the most this year?")
        #expect(quiz.options == ["You", "The Mira Vale fan", "The Volt Hour fan"])
        #expect(quiz.answer == 1)
        #expect(quiz.reveal == "The Mira Vale fan, with 270 plays. You: 20.")
        #expect(Recap.Party.make(recap, company: Recap.Company(range: nil, twin: nil, party: [])) == nil)
    }

    @Test func theFanStandingSaysTheRankWhenItIsKnown() throws {
        let first = try #require(Recap.FanStanding(topPercent: 0.0042, rank: 1, exact: true, listeners: 23_800))
        #expect(first.headline == "Their number one listener")
        #expect(first.detail == "Global fan #1 of 23,800 on ListenBrainz")
        let ninth = try #require(Recap.FanStanding(topPercent: 0.06, rank: 9, exact: true, listeners: 14_939))
        #expect(ninth.headline == "Top 0.06% of listeners")
        let guess = try #require(Recap.FanStanding(topPercent: 3.42, rank: nil, exact: false, listeners: 5_000))
        #expect(guess.headline == "Top 3.4% of listeners")
        #expect(guess.detail == "Estimated, among 5,000 listeners on ListenBrainz")
        #expect(Recap.FanStanding(topPercent: nil, rank: nil, exact: nil, listeners: nil) == nil)
        let now = day(2026, 12, 2)
        #expect(Recap.listenBrainzRange(for: 2026, now: now, calendar: calendar) == "this_year")
        #expect(Recap.listenBrainzRange(for: 2025, now: now, calendar: calendar) == "year")
        #expect(Recap.listenBrainzRange(for: 2023, now: now, calendar: calendar) == nil)
    }

    @Test func theCompanyDecodesAsTheServiceSendsIt() throws {
        let json = """
        {"range": "this_year", "twin": {"alias": "The Mira Vale fan", "similarity": 0.34, "listens": 900, "artists": 120,
          "topArtist": "Mira Vale", "topShare": 0.3, "shared": [{"name": "Mira Vale", "listens": 270}],
          "gift": {"title": "Low Tide", "artist": "Volt Hour", "songID": "s1", "coverArt": "al-1", "inLibrary": true},
          "weekday": "Sunday", "allTime": 12345},
         "party": [{"alias": "The Mira Vale fan", "similarity": 0.34, "listens": 900, "artists": 120, "topArtist": "Mira Vale",
          "topShare": 0.3, "shared": []}]}
        """
        let company = try JSONDecoder().decode(Recap.Company.self, from: Data(json.utf8))
        #expect(company.twin?.gift?.songID == "s1")
        #expect(company.twin?.weekday == "Sunday")
        #expect(company.party.first?.gift == nil)
    }
}
