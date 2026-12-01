import Foundation
import Testing
@testable import MusicLogic

struct LibraryFacetsTests {
    private func album(_ id: String, year: Int? = nil, types: [String]? = nil, labels: [String] = [],
                       released: ItemDate? = nil, plays: Int? = nil, played: String? = nil) -> Album {
        var album = Album(id: id, name: id)
        album.year = year
        album.releaseTypes = types
        album.recordLabels = labels.map { NamedItem(name: $0) }
        album.originalReleaseDate = released
        album.playCount = plays
        album.played = played
        return album
    }

    @Test func aDiscographySplitsByReleaseTypeNewestFirst() {
        let groups = LibraryFacets.byReleaseKind([
            album("old", year: 1990), album("new", year: 2001),
            album("ep", year: 1995, types: ["ep"]), album("live", year: 1999, types: ["album", "live"]),
        ])
        #expect(groups.map(\.kind) == [.album, .singleOrEP, .live])
        #expect(groups[0].albums.map(\.id) == ["new", "old"])
    }

    @Test func appearsOnIsWhereTheArtistGuests() {
        var guest = Song(id: "1", title: "Feature")
        guest.albumId = "theirs"
        guest.album = "Their Album"
        guest.artists = [ArtistLink(id: "other", name: "Other"), ArtistLink(id: "me", name: "Me")]
        guest.albumArtists = [ArtistLink(id: "other", name: "Other")]

        var own = Song(id: "2", title: "Mine")
        own.albumId = "mine"
        own.artistId = "me"
        own.albumArtists = [ArtistLink(id: "me", name: "Me")]

        let albums = LibraryFacets.appearsOn([guest, own], artistID: "me", excluding: [])
        #expect(albums.map(\.id) == ["theirs"])
        #expect(albums.first?.artist == "Other")
        // An album already on the artist page is not repeated.
        #expect(LibraryFacets.appearsOn([guest], artistID: "me", excluding: ["theirs"]).isEmpty)
    }

    @Test func labelsAreGroupedBiggestFirst() {
        let labels = LibraryFacets.labels([
            album("a", labels: ["Saltbox"]), album("b", labels: ["Saltbox", "Kiln"]), album("c", labels: [" "]),
        ])
        #expect(labels.map(\.name) == ["Saltbox", "Kiln"])
        #expect(labels[0].albums.count == 2)
    }

    @Test func onThisDayFindsAnniversariesRoundOnesFirst() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        let today = calendar.date(from: DateComponents(year: 2026, month: 10, day: 17))!
        let found = LibraryFacets.onThisDay([
            album("seven", released: ItemDate(year: 2019, month: 10, day: 17)),
            album("ten", released: ItemDate(year: 2016, month: 10, day: 17)),
            album("other day", released: ItemDate(year: 2016, month: 10, day: 18)),
            album("this year", released: ItemDate(year: 2026, month: 10, day: 17)),
            album("year only", released: ItemDate(year: 2001)),
        ], on: today, calendar: calendar)
        #expect(found.map(\.album.id) == ["ten", "seven"])
        #expect(found.first?.years == 10)
    }

    @Test func bestOfIsThatYearByPlays() {
        let best = LibraryFacets.bestOf(year: 2020, in: [
            album("a", year: 2020, plays: 3), album("b", year: 2020, plays: 9),
            album("c", year: 2021, plays: 50), album("d", year: 2020),
        ])
        #expect(best.map(\.id) == ["b", "a"])
    }

    @Test func notPlayedSinceIsOldFavourites() {
        let cutoff = ISO8601DateFormatter().date(from: "2026-01-01T00:00:00Z")!
        let found = LibraryFacets.notPlayedSince(cutoff, in: [
            album("stale", plays: 10, played: "2024-03-01T10:00:00Z"),
            album("recent", plays: 10, played: "2026-06-01T10:00:00Z"),
            album("barely", plays: 1, played: "2020-01-01T10:00:00Z"),
        ])
        #expect(found.map(\.id) == ["stale"])
    }
}

struct SearchRankingTests {
    @Test func anArtistsSongsComeMostPlayedFirst() {
        func song(_ id: String, _ title: String, _ artist: String, plays: Int?) -> Song {
            var song = Song(id: id, title: title)
            song.artist = artist
            song.playCount = plays
            return song
        }
        var results = SearchResult3()
        results.song = [
            song("1", "Antlers", "The Lanterns", plays: 3),
            song("2", "Intro", "The Lanterns", plays: 0),
            song("3", "Paper Moons", "The Lanterns", plays: 41),
            song("4", "Lanterns", "Someone Else", plays: nil),
            song("5", "Tidewater", "The Lanterns", plays: 12),
        ]
        let titles = SearchRanking.arranged(results, for: "the lanterns").songs.map(\.title)
        // A title that is the query still leads; then the band's songs by plays.
        #expect(titles == ["Lanterns", "Paper Moons", "Tidewater", "Antlers", "Intro"])
    }

    @Test func anExactArtistBeatsAnAlbumOfTheSameName() throws {
        var results = SearchResult3()
        results.artist = [Artist(id: "a", name: "Glass Harbor")]
        results.album = [Album(id: "b", name: "Glass Harbor")]
        guard case let .artist(artist) = SearchRanking.topResult(for: "glass harbor", in: results) else {
            Issue.record("expected an artist"); return
        }
        #expect(artist.id == "a")
    }

    @Test func anExactAlbumBeatsAPrefixArtist() {
        var results = SearchResult3()
        results.artist = [Artist(id: "a", name: "Lowland Band")]
        results.album = [Album(id: "b", name: "Lowland")]
        guard case let .album(album) = SearchRanking.topResult(for: "Lowland", in: results) else {
            Issue.record("expected an album"); return
        }
        #expect(album.id == "b")
    }

    @Test func accentsCaseAndTheDoNotMatter() {
        #expect(SearchRanking.normalised("The Lanterns") == SearchRanking.normalised("lanterns"))
        #expect(SearchRanking.normalised("Fjöra Lund") == "fjora lund")
    }

    @Test func noPlausibleMatchMeansNoTopResult() {
        var results = SearchResult3()
        results.song = [Song(id: "s", title: "Something Else")]
        #expect(SearchRanking.topResult(for: "zzz", in: results) == nil)
    }

    @Test func anArtistsSongsAreTheChartThenTheMostPlayed() {
        func song(_ id: String, _ title: String, plays: Int? = nil) -> Song {
            var song = Song(id: id, title: title)
            song.artist = "The Lanterns"
            song.playCount = plays
            return song
        }
        let chart = [song("b", "Pale Orchid"), song("b", "Pale Orchid")]
        let catalogue = [
            song("a", "Glass Harbor"), song("b", "Pale Orchid"), song("c", "Mira", plays: 9),
            song("d", "Low Tide"), song("c2", "Mira", plays: 3),
        ]
        // The chart once, then by plays, ties in catalogue order, one copy of each song.
        #expect(LibraryFacets.popular(chart: chart, catalogue: catalogue).map(\.id) == ["b", "c", "a", "d"])
    }

    @Test func aNameIsTheSameNameBeforeOneThatHoldsIt() {
        let names = ["Glass Harbor Live", "glass harbor", "Pale Orchid"]
        #expect(LibraryFacets.named("Glass Harbor", in: names, by: { $0 }) == "glass harbor")
        #expect(LibraryFacets.named("Orchid", in: names, by: { $0 }) == "Pale Orchid")
        #expect(LibraryFacets.named("Pâle orchid", in: names, by: { $0 }) == "Pale Orchid")
        #expect(LibraryFacets.named("  ", in: names, by: { $0 }) == nil)
        #expect(LibraryFacets.named("Mira Vale", in: names, by: { $0 }) == nil)
    }
}
