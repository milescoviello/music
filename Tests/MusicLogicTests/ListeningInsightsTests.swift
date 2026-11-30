import Foundation
import Testing
@testable import MusicLogic

private var utc: Calendar {
    var calendar = Calendar(identifier: .gregorian)
    calendar.timeZone = TimeZone(identifier: "UTC")!
    return calendar
}

private func date(_ year: Int, _ month: Int, _ day: Int, _ hour: Int = 12) -> Date {
    utc.date(from: DateComponents(year: year, month: month, day: day, hour: hour))!
}

/// A play with invented names. The album artist's id is the artist's name, lowercased.
private func play(_ title: String, _ artist: String, album: String = "Record", seconds: Int = 200, at: Date, albumID: String? = nil) -> ChartPlay {
    ChartPlay(songID: "\(artist)-\(title)", title: title, artist: artist, album: album,
              albumID: albumID ?? "\(artist)-\(album)", artistID: artist.lowercased(), coverArt: nil, at: at, duration: seconds)
}

private func album(_ name: String, _ artist: String, id: String? = nil, year: Int? = nil, original: Int? = nil, songs: Int = 10, compilation: Bool = false) -> Album {
    var album = Album(id: id ?? "\(artist)-\(name)", name: name)
    album.artist = artist
    album.artistId = artist.lowercased()
    album.year = year
    album.songCount = songs
    album.isCompilation = compilation
    if let original { album.originalReleaseDate = ItemDate(year: original) }
    return album
}

struct ListeningInsightsTests {
    // MARK: - Focus

    @Test func focusCountsOneArtistAndRanksIt() {
        let plays = [
            play("Glass", "Mira Vale", at: date(2026, 1, 5)),
            play("Glass", "Mira Vale", at: date(2026, 1, 5, 20)),
            play("Tide", "Mira Vale", album: "Second", at: date(2026, 3, 2)),
            play("Moth", "Pale Orchid", at: date(2026, 2, 1)),
            play("Moth", "Pale Orchid", at: date(2026, 2, 2)),
            play("Moth", "Pale Orchid", at: date(2026, 2, 3)),
            play("Moth", "Pale Orchid", at: date(2026, 2, 4)),
            play("Lamp", "The Lanterns", at: date(2026, 2, 9)),
        ]
        let focus = ListeningInsights.focus(.artist("Mira Vale", id: "mira vale"), in: plays, now: date(2026, 4, 1), calendar: utc)
        #expect(focus.plays == 3)
        #expect(focus.seconds == 600)
        #expect(focus.first == date(2026, 1, 5))
        #expect(focus.firstSong == "Glass")
        #expect(focus.last == date(2026, 3, 2))
        #expect(focus.days == 2)
        #expect(focus.rank == 2)
        #expect(focus.ofKind == 3)
        #expect(abs(focus.share - 3.0 / 8.0) < 0.0001)
        #expect(focus.biggestDay?.plays == 2)
        #expect(focus.byMonth.map(\.plays) == [2, 0, 1, 0])
        #expect(focus.topSongs.map(\.title) == ["Glass", "Tide"])
        #expect(focus.topAlbums.map(\.title) == ["Record", "Second"])
    }

    @Test func focusFindsAnArtistByNameWhenThePlaysHaveNoID() {
        var old = play("Glass", "Mira Vale", at: date(2026, 1, 5))
        old.artistID = nil
        let focus = ListeningInsights.focus(.artist("Mira Vale", id: "someone-else"), in: [old], now: date(2026, 1, 6), calendar: utc)
        #expect(focus.plays == 1)
    }

    @Test func focusOnAnAlbumCountsTheCopyInTheOtherFolder() {
        let plays = [
            play("Glass", "Mira Vale", album: "Record", at: date(2026, 1, 5), albumID: "copy-1"),
            play("Tide", "Mira Vale", album: "Record", at: date(2026, 1, 6), albumID: "copy-2"),
            play("Tide", "Mira Vale", album: "Other", at: date(2026, 1, 7), albumID: "copy-3"),
        ]
        let subject = ListeningSubject.album("Record", artist: "Mira Vale", id: "copy-1", artistID: "mira vale", coverArt: nil)
        let focus = ListeningInsights.focus(subject, in: plays, now: date(2026, 1, 8), calendar: utc)
        #expect(focus.plays == 2)
        #expect(focus.topAlbums.isEmpty)
        #expect(focus.topSongs.count == 2)
    }

    @Test func focusOnASongMatchesTitleAndArtistLoosely() {
        let plays = [
            play("Glass", "Mira Vale", at: date(2026, 1, 5)),
            play("glass", "Mira Vale", at: date(2026, 1, 6)),
            play("Glass", "Pale Orchid", at: date(2026, 1, 7)),
        ]
        let focus = ListeningInsights.focus(.song("Glass", artist: "Mira Vale", id: nil), in: plays, now: date(2026, 1, 8), calendar: utc)
        #expect(focus.plays == 2)
        #expect(focus.topSongs.isEmpty)
        #expect(focus.rank == 1)
        #expect(focus.album == "Record")
        #expect(focus.albumID == "Mira Vale-Record")
    }

    @Test func focusOnSomethingNeverPlayedIsEmpty() {
        let focus = ListeningInsights.focus(.artist("Nobody", id: nil), in: [play("Glass", "Mira Vale", at: date(2026, 1, 5))], calendar: utc)
        #expect(focus.plays == 0)
        #expect(focus.rank == nil)
        #expect(focus.byMonth.isEmpty)
    }

    // MARK: - Eras

    @Test func erasGiveEachYearItsOwnTopFive() {
        var plays: [ChartPlay] = []
        for _ in 0..<3 { plays.append(play("Lamp", "The Lanterns", at: date(2024, 5, 1))) }
        plays.append(play("Glass", "Mira Vale", at: date(2024, 6, 1)))
        for _ in 0..<4 { plays.append(play("Moth", "Pale Orchid", at: date(2026, 2, 1))) }
        let eras = ListeningInsights.eras(plays, calendar: utc)
        #expect(eras.map(\.year) == [2024, 2026])
        #expect(eras[0].plays == 4)
        #expect(eras[0].artists.map(\.title) == ["The Lanterns", "Mira Vale"])
        #expect(eras[0].songs.first?.plays == 3)
        #expect(eras[1].artists.map(\.title) == ["Pale Orchid"])
    }

    // MARK: - Movers

    @Test func moversCompareTheLastStretchWithTheOneBefore() {
        let now = date(2026, 11, 30)
        var plays: [ChartPlay] = []
        // Rising: 2 before, 9 lately.
        for day in 0..<2 { plays.append(play("Glass", "Mira Vale", at: now.addingTimeInterval(-Double(40 + day) * 86_400))) }
        for day in 0..<9 { plays.append(play("Glass", "Mira Vale", at: now.addingTimeInterval(-Double(1 + day) * 86_400))) }
        // Cooling: 8 before, 1 lately.
        for day in 0..<8 { plays.append(play("Moth", "Pale Orchid", at: now.addingTimeInterval(-Double(35 + day) * 86_400))) }
        plays.append(play("Moth", "Pale Orchid", at: now.addingTimeInterval(-2 * 86_400)))
        // Too few to count either way.
        plays.append(play("Lamp", "The Lanterns", at: now.addingTimeInterval(-3 * 86_400)))
        // Older than both stretches: ignored.
        for _ in 0..<20 { plays.append(play("Lamp", "The Lanterns", at: now.addingTimeInterval(-90 * 86_400))) }

        let movers = ListeningInsights.movers(plays, now: now)
        #expect(movers.rising.map(\.artist.title) == ["Mira Vale"])
        #expect(movers.rising.first?.recent == 9)
        #expect(movers.rising.first?.before == 2)
        #expect(movers.cooling.map(\.artist.title) == ["Pale Orchid"])
        #expect(movers.cooling.first?.change == -7)
    }

    // MARK: - On repeat

    @Test func onRepeatIsTheLastTwoWeeksPlayedMoreThanOnce() {
        let now = date(2026, 11, 30)
        let plays = [
            play("Glass", "Mira Vale", at: now.addingTimeInterval(-1 * 86_400)),
            play("Glass", "Mira Vale", at: now.addingTimeInterval(-2 * 86_400)),
            play("Glass", "Mira Vale", at: now.addingTimeInterval(-3 * 86_400)),
            play("Moth", "Pale Orchid", at: now.addingTimeInterval(-4 * 86_400)),
            play("Moth", "Pale Orchid", at: now.addingTimeInterval(-5 * 86_400)),
            play("Lamp", "The Lanterns", at: now.addingTimeInterval(-6 * 86_400)),
            play("Lamp", "The Lanterns", at: now.addingTimeInterval(-20 * 86_400)),
            play("Lamp", "The Lanterns", at: now.addingTimeInterval(-21 * 86_400)),
        ]
        let rows = ListeningInsights.onRepeat(plays, now: now)
        #expect(rows.map(\.title) == ["Glass", "Moth"])
        #expect(rows.map(\.plays) == [3, 2])
    }

    // MARK: - New to you

    @Test func newArtistsAreFirstHeardLatelyMostPlayedFirst() {
        let now = date(2026, 11, 30)
        let plays = [
            play("Lamp", "The Lanterns", at: date(2025, 3, 1)),
            play("Lamp", "The Lanterns", at: date(2026, 11, 20)),
            play("Glass", "Mira Vale", at: date(2026, 11, 10)),
            play("Tide", "Mira Vale", at: date(2026, 11, 12)),
            play("Tide", "Mira Vale", at: date(2026, 11, 13)),
            play("Moth", "Pale Orchid", at: date(2026, 11, 25)),
        ]
        let found = ListeningInsights.newArtists(plays, now: now)
        #expect(found.count == 2)
        #expect(found.artists.map(\.artist) == ["Mira Vale", "Pale Orchid"])
        #expect(found.artists[0].firstHeard == date(2026, 11, 10))
        #expect(found.artists[0].firstSong == "Glass")
        #expect(found.artists[0].plays == 3)
    }

    // MARK: - One day

    @Test func aDayIsItsPlaysInOrder() {
        let plays = [
            play("Late", "Mira Vale", at: date(2026, 10, 3, 23)),
            play("Early", "Mira Vale", at: date(2026, 10, 3, 8)),
            play("Next", "Pale Orchid", at: date(2026, 10, 4, 1)),
            play("Before", "Pale Orchid", at: date(2026, 10, 2, 22)),
        ]
        let day = ListeningInsights.day(date(2026, 10, 3, 15), in: plays, calendar: utc)
        #expect(day.date == date(2026, 10, 3, 0))
        #expect(day.plays.map(\.title) == ["Early", "Late"])
        #expect(day.seconds == 400)
        #expect(day.artists.map(\.title) == ["Mira Vale"])
    }

    // MARK: - Decades

    @Test func decadesComeFromTheAlbumsOriginalYear() {
        let albums = [
            album("Record", "Mira Vale", year: 2001, original: 1994),
            album("Second", "Mira Vale", year: 2011),
            album("Undated", "Pale Orchid"),
        ]
        let plays = [
            play("Glass", "Mira Vale", album: "Record", at: date(2026, 1, 1)),
            // The other folder's copy: an id the album list does not have, found by name.
            play("Glass", "Mira Vale", album: "Record", at: date(2026, 1, 2), albumID: "copy-2"),
            play("Tide", "Mira Vale", album: "Second", at: date(2026, 1, 3)),
            play("Moth", "Pale Orchid", album: "Undated", at: date(2026, 1, 4)),
            play("Lamp", "The Lanterns", album: "Unknown Album", at: date(2026, 1, 5)),
        ]
        let result = ListeningInsights.decades(plays, albums: albums)
        #expect(result.decades.map(\.start) == [1990, 2010])
        #expect(result.decades.map(\.plays) == [2, 1])
        #expect(result.unknown == 2)
    }

    // MARK: - Library explored

    @Test func exploredCountsWhatHasBeenHeardAndWhatHasNot() {
        let albums = [
            album("Record", "Mira Vale", year: 2001, songs: 10),
            album("Second", "Mira Vale", year: 2011, songs: 8),
            album("Third", "Mira Vale", year: 2015, songs: 9),
            album("Hits", "Mira Vale", year: 2020, songs: 20, compilation: true),
            album("Moth Songs", "Pale Orchid", year: 2019, songs: 12),
            album("Lamps", "The Lanterns", year: 2005, songs: 11),
        ]
        let plays = [
            play("Glass", "Mira Vale", album: "Record", at: date(2026, 1, 1)),
            play("Glass", "Mira Vale", album: "Record", at: date(2026, 1, 2)),
            play("Tide", "Mira Vale", album: "Record", at: date(2026, 1, 3)),
            play("Moth", "Pale Orchid", album: "Moth Songs", at: date(2026, 1, 4)),
        ]
        let explored = ListeningInsights.explored(plays, albums: albums, favourites: 2)
        #expect(explored.songs == 70)
        #expect(explored.songsHeard == 3)
        #expect(explored.albums == 6)
        #expect(explored.albumsHeard == 2)
        #expect(explored.artists == 3)
        #expect(explored.artistsHeard == 2)
        // Mira Vale's, newest first, without the compilation; then nothing of Pale Orchid's is left.
        #expect(explored.unplayed.map(\.name) == ["Third", "Second"])
    }
}
