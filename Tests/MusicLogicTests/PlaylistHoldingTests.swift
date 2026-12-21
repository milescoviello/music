import Foundation
import Testing

@testable import MusicLogic

struct PlaylistHoldingTests {
    private func playlist(_ id: String, songs: Int, changed: String) -> Playlist {
        Playlist(id: id, name: "Mix A", songCount: songs, changed: changed)
    }

    @Test func anAnswerStandsUntilThePlaylistOrTheLibraryChanges() {
        var holding = PlaylistHolding()
        let mix = playlist("p1", songs: 2, changed: "t1")
        #expect(holding.holds(mix, in: "library-a") == nil)
        holding.record(true, for: mix, in: "library-a")
        #expect(holding.holds(mix, in: "library-a") == true)
        #expect(holding.holds(playlist("p1", songs: 3, changed: "t1"), in: "library-a") == nil)
        #expect(holding.holds(playlist("p1", songs: 2, changed: "t2"), in: "library-a") == nil)
        #expect(holding.holds(mix, in: "library-b") == nil)
    }

    @Test func answersAreKeptBetweenLaunches() throws {
        let defaults = try #require(UserDefaults(suiteName: "PlaylistHoldingTests-\(UUID().uuidString)"))
        var holding = PlaylistHolding()
        let mix = playlist("p1", songs: 2, changed: "t1")
        holding.record(false, for: mix, in: "library-a")
        holding.save(in: defaults)
        #expect(PlaylistHolding.saved(in: defaults).holds(mix, in: "library-a") == false)
    }

    @Test func theSameAlbumsGiveTheSameFingerprintAndOthersDoNot() {
        let one = LibraryFilter(albums: [Album(id: "a1", name: "First Light"), Album(id: "a2", name: "The Long Road")])
        let same = LibraryFilter(albums: [Album(id: "a2", name: "The Long Road"), Album(id: "a1", name: "First Light")])
        let other = LibraryFilter(albums: [Album(id: "a1", name: "First Light")])
        #expect(one.fingerprint == same.fingerprint)
        #expect(one.fingerprint != other.fingerprint)
    }
}
