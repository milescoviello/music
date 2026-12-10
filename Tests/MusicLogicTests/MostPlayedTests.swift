import Foundation
import Testing
@testable import MusicLogic

private func day(_ day: Int) -> Date {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: "UTC")!
    return calendar.date(from: DateComponents(year: 2026, month: 11, day: day, hour: 12))!
}

private func play(_ id: String, _ title: String, _ artist: String = "Test Artist", on date: Int) -> MostPlayed.Play {
    MostPlayed.Play(songID: id, title: title, artist: artist, at: day(date))
}

struct MostPlayedTests {
    @Test func countsOnlyThePlaysInTheWindowMostPlayedFirst() {
        let plays = [
            play("a", "Song A", on: 2), play("a", "Song A", on: 3),
            play("b", "Song B", on: 4), play("b", "Song B", on: 5), play("b", "Song B", on: 6),
            play("c", "Song C", on: 20), play("c", "Song C", on: 21), play("c", "Song C", on: 22), play("c", "Song C", on: 23),
        ]
        let top = MostPlayed.songs(plays, from: day(1), to: day(10), limit: 10)
        #expect(top.map(\.title) == ["Song B", "Song A"])
        #expect(top.map(\.count) == [3, 2])
    }

    @Test func aSongPlayedUnderTwoIdsIsOneEntryWithTheLatestId() {
        let plays = [play("old", "Song A", on: 2), play("new", "Song A", on: 4), play("old", "Song A", on: 3)]
        let top = MostPlayed.songs(plays, from: day(1), to: day(30), limit: 10)
        #expect(top == [MostPlayed.Entry(songID: "new", title: "Song A", artist: "Test Artist", count: 3)])
    }

    @Test func twoArtistsSongsOfOneTitleAreTwoSongs() {
        let plays = [play("a", "Song A", "Artist One", on: 2), play("b", "Song A", "Artist Two", on: 3)]
        #expect(MostPlayed.songs(plays, from: day(1), to: day(30), limit: 10).count == 2)
    }

    @Test func tiesGoByTitleAndTheLimitHolds() {
        let plays = [play("b", "Song B", on: 2), play("a", "Song A", on: 3), play("c", "Song C", on: 4)]
        let top = MostPlayed.songs(plays, from: day(1), to: day(30), limit: 2)
        #expect(top.map(\.title) == ["Song A", "Song B"])
    }
}
