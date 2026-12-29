import Foundation
import Testing
@testable import MusicLogic

struct SongOrderTests {
    private func song(_ id: String, _ title: String, _ artist: String, _ album: String, track: Int) -> Song {
        var song = Song(id: id, title: title)
        song.artist = artist
        song.album = album
        song.track = track
        return song
    }

    private func playlist(_ songs: [Song], added: [String]?) -> PlaylistDetail {
        var playlist = PlaylistDetail(id: "p", name: "List A")
        playlist.entry = songs
        playlist.addedOrder = added
        return playlist
    }

    private var mixed: PlaylistDetail {
        var songs = [
            song("a", "The Lantern", "Glass Harbor", "Two", track: 2),
            song("b", "10 Rooms", "Mira Vale", "One", track: 1),
            song("c", "2 Rooms", "glass harbor", "One", track: 3),
            song("d", "Élan", "The Lanterns", "Alone", track: 1),
            song("e", "Tide", "Glass Harbor", "Two", track: 1),
        ]
        let facts: [(year: Int?, plays: Int, length: Int)] = [(2001, 4, 200), (nil, 9, 100), (2020, 0, 300), (0, 4, 250), (1999, 1, 200)]
        for (index, fact) in facts.enumerated() {
            songs[index].year = fact.year
            songs[index].playCount = fact.plays
            songs[index].duration = fact.length
        }
        return playlist(songs, added: ["c", "gone", "a", "e", "b", "d"])
    }

    @Test(arguments: [
        ("own", "abcde"), ("added", "caebd"), ("-added", "dbeac"), ("title", "cbdae"), ("-title", "eadbc"),
        ("artist", "ceadb"), ("-artist", "bdcea"), ("album", "dbcea"), ("year", "caedb"), ("-year", "eacdb"),
        ("plays", "badec"), ("-plays", "ceadb"), ("length", "cdeab"), ("-length", "beadc"),
    ])
    func eachSortAndItsOtherWayRound(raw: String, expected: String) throws {
        let order = try #require(SongOrder(rawValue: raw))
        #expect(order.songs(of: mixed).map(\.id).joined() == expected)
    }

    @Test func aSongHeldTwiceKeepsBothItsPlaces() {
        let twice = playlist(["a", "b", "a"].map { song($0, $0, "", "", track: 0) }, added: ["b", "a", "a"])
        #expect(SongOrder(by: .added).places(in: twice) == [1, 0, 2])
    }

    @Test func withoutTheServersDatesDateAddedIsThePlaylistsOwnOrder() {
        let unknown = playlist(mixed.songs, added: nil)
        #expect(SongOrder(by: .added, isReversed: true).places(in: unknown) == [0, 1, 2, 3, 4])
    }

    @MainActor @Test func eachPlaylistKeepsItsOwnOrder() throws {
        let store = try #require(UserDefaults(suiteName: "SongOrderTests-\(UUID().uuidString)"))
        let arrangement = PlaylistArrangement(defaults: store)
        for sort in SongSort.allCases {
            let order = SongOrder(by: sort, isReversed: sort != .own)
            arrangement.setSongOrder(order, of: "p1")
            #expect(PlaylistArrangement(defaults: store).songOrder(of: "p1") == order)
        }
        #expect(arrangement.songOrder(of: "p2") == .own)
    }
}
