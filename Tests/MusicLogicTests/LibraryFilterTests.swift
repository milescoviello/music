import Foundation
import Testing

@testable import MusicLogic

/// One library's albums, plays and all-time lists: its own, its copies of the other
/// library's, and nothing else.
struct LibraryFilterTests {
    private func album(_ id: String, _ name: String, by artist: String, artistID: String? = nil, plays: Int = 0) -> Album {
        var album = Album(id: id, name: name)
        album.artist = artist
        album.artistId = artistID
        album.playCount = plays
        return album
    }

    private func play(album: String, albumID: String?, artist: String, artistID: String? = nil) -> ChartPlay {
        ChartPlay(songID: "s", title: "Song A", artist: artist, album: album, albumID: albumID, artistID: artistID, at: .now)
    }

    /// The chosen library: two albums.
    private var filter: LibraryFilter {
        LibraryFilter(albums: [
            album("a1", "First Light", by: "Test Artist", artistID: "ar1"),
            album("a2", "The Long Road", by: "Other Artist"),
        ])
    }

    @Test func aPlayOfOneOfItsAlbumsIsItsOwn() {
        #expect(filter.holds(play(album: "First Light", albumID: "a1", artist: "Test Artist")))
    }

    @Test func aPlayOfTheOtherLibrarysCopyCountsHereToo() {
        // The copy has an id of its own; its name and artist are the same.
        #expect(filter.holds(play(album: "First Light", albumID: "b7", artist: "Test Artist", artistID: "ar1")))
        #expect(filter.holds(play(album: "first light", albumID: "b7", artist: "test artist")))
        // "The" and letter case do not make it another album.
        #expect(filter.holds(play(album: "Long Road", albumID: "b8", artist: "Other Artist")))
    }

    @Test func aPlayRecordedBeforeAlbumIDsIsFoundByName() {
        #expect(filter.holds(play(album: "First Light", albumID: nil, artist: "Test Artist")))
    }

    @Test func anAlbumOnlyTheOtherLibraryHoldsIsNotHere() {
        #expect(!filter.holds(play(album: "Elsewhere", albumID: "b9", artist: "Test Artist", artistID: "ar1")))
        #expect(!filter.holds(album("b9", "Elsewhere", by: "Test Artist", artistID: "ar1")))
    }

    @Test func theSameTitleByAnotherArtistIsAnotherAlbum() {
        #expect(!filter.holds(play(album: "First Light", albumID: "c1", artist: "Someone Else", artistID: "ar9")))
    }

    @Test func anArtistIsHereWithAnAlbumHere() {
        #expect(filter.holdsArtist(id: "ar1", name: "Renamed"))
        #expect(filter.holdsArtist(id: nil, name: "other artist"))
        #expect(!filter.holdsArtist(id: "ar9", name: "Someone Else"))
    }

    @Test func recentPlaysKeepThisLibrarysAlbumsAndArtists() {
        #expect(filter.holds(PlayOrigin.album(id: "b7", name: "First Light", artist: "Test Artist", coverArt: nil)))
        #expect(!filter.holds(PlayOrigin.album(id: "b9", name: "Elsewhere", artist: "Test Artist", coverArt: nil)))
        #expect(filter.holds(PlayOrigin.artist(id: "ar1", name: "Test Artist", coverArt: nil)))
        #expect(!filter.holds(PlayOrigin.artist(id: "ar9", name: "Someone Else", coverArt: nil)))
        #expect(filter.holds(PlayOrigin.playlist(id: "p1", name: "Playlist A", coverArt: nil)))
    }

    @Test func aPlaylistIsHereWithOneOfItsSongsOrNone() {
        func song(_ album: String, albumID: String, by artist: String) -> Song {
            var song = Song(id: "s-\(albumID)", title: "Song A")
            song.album = album
            song.albumId = albumID
            song.artist = artist
            return song
        }
        let elsewhere = song("Elsewhere", albumID: "b9", by: "Test Artist")
        #expect(filter.holdsPlaylist(of: [elsewhere, song("First Light", albumID: "b7", by: "Test Artist")]))
        #expect(!filter.holdsPlaylist(of: [elsewhere]))
        #expect(filter.holdsPlaylist(of: []))
    }

    @Test func mostPlayedAddsUpCopiesAndShowsThisLibrarysOwn() {
        let server = [
            album("b1", "First Light", by: "Test Artist", artistID: "ar1", plays: 30),
            album("b9", "Elsewhere", by: "Test Artist", artistID: "ar1", plays: 25),
            album("a2", "The Long Road", by: "Other Artist", plays: 20),
            album("a1", "First Light", by: "Test Artist", artistID: "ar1", plays: 15),
        ]

        let here = LibraryFilter.mostPlayed(server, in: filter)
        // Both copies' plays, under this library's copy; the other library's own album gone.
        #expect(here.map(\.id) == ["a1", "a2"])
        #expect(here.map(\.playCount) == [45, 20])

        // Every library: every album, copies merged.
        #expect(LibraryFilter.mostPlayed(server, in: nil).map(\.id) == ["b1", "b9", "a2"])
    }
}
