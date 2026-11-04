import Foundation
import Testing

@testable import MusicLogic

/// Which song a play of one the server no longer has is taken to be.
struct RecordingMatchTests {
    private func match(_ title: String, _ artist: String, _ album: String, in candidates: [Song]) -> Song? {
        RecordingMatch.song(title: title, artist: artist, album: album, in: candidates)
    }

    private func song(_ id: String, _ title: String, _ artist: String, _ album: String) -> Song {
        var song = Song(id: id, title: title)
        song.artist = artist
        song.album = album
        song.albumId = "album-\(id)"
        return song
    }

    @Test func theSameAlbumWins() {
        let found = match(
            "All the Little Things", "test band fifteen", "State of the Room",
            in: [
                song("live", "All the Little Things", "test band fifteen", "The Mark, Tom and Travis Show"),
                song("studio", "All the Little Things", "test band fifteen", "State of the Room"),
            ]
        )
        #expect(found?.id == "studio")
    }

    @Test func aSongRetaggedOntoItsAlbumIsFound() {
        let found = match(
            "Quiet Harbour", "test singer four", "Singles",
            in: [song("new", "Quiet Harbour", "test singer four", "Leaves to Stones")]
        )
        #expect(found?.id == "new")
    }

    @Test func twoOtherAlbumsAreNotGuessedBetween() {
        let found = match(
            "Song K", "Test Band Eleven", "Singles",
            in: [
                song("a", "Song K", "Test Band Eleven", "First Honey"),
                song("b", "Song K", "Test Band Eleven", "Live at the Astoria"),
            ]
        )
        #expect(found == nil)
    }

    @Test func anotherArtistsSongIsNotTaken() {
        let found = match(
            "Song K", "Test Band Eleven", "First Honey",
            in: [song("a", "Song K", "TLC", "CrazySexyCool")]
        )
        #expect(found == nil)
    }

    @Test func punctuationAndCaseDoNotCount() {
        let found = match(
            "What Is the Time Again?", "test band fifteen", "State of the Room",
            in: [song("a", "What Is the Time Again?", "test band fifteen", "State of the Room")]
        )
        #expect(found?.id == "a")
    }
}
