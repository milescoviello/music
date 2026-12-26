import Foundation
import Testing
@testable import MusicLogic

struct PlaylistSuggestionsTests {
    private func songs(_ ids: String) -> [Song] {
        ids.split(separator: " ").map { Song(id: String($0), title: "Song \($0)") }
    }

    private func shown(_ suggestions: PlaylistSuggestions) -> String {
        suggestions.shown.map(\.id).joined(separator: " ")
    }

    @Test func sixAreShownWithoutThePlaylistsOwnOrTheDisliked() {
        var near = songs("a b c d e f g h")
        near[2].userRating = 2
        near[3].userRating = 4
        let suggestions = PlaylistSuggestions(near: near, playlist: songs("b x"))
        #expect(shown(suggestions) == "a d e f g h")
        #expect(!suggestions.hasRunShort)
    }

    @Test func anAddedSongMakesWayForTheNextInItsPlace() {
        var suggestions = PlaylistSuggestions(near: songs("a b c d e f g h"), playlist: songs("x"))
        suggestions.leaveOut(songs("x c"))
        #expect(shown(suggestions) == "a b g d e f")
        suggestions.leaveOut(songs("x c h a"))
        #expect(shown(suggestions) == "b g d e f")
        #expect(suggestions.hasRunShort)
    }

    @Test func theSongsAddedLastAreAskedAboutNewestFirst() {
        #expect(PlaylistSuggestions.addedLast(in: songs("a b c d e f g h")) == ["h", "g", "f", "e", "d", "c"])
        #expect(PlaylistSuggestions.addedLast(in: songs("a b")) == ["b", "a"])
        #expect(PlaylistSuggestions.addedLast(in: []).isEmpty)
    }

    @Test func eachRecentSongsNearestComeInTurn() {
        let turns = PlaylistSuggestions.takingTurns([["a", "b", "c"], ["d", "a"], ["e", "f", "g", "h"]])
        #expect(turns == ["a", "d", "e", "b", "f", "c", "g", "h"])
        #expect(PlaylistSuggestions.takingTurns([]).isEmpty)
    }

    @Test func anArtistIsSuggestedAtMostTwice() {
        var near = songs("a b c d")
        for index in 0..<3 { near[index].artist = "Test Artist" }
        #expect(shown(PlaylistSuggestions(near: near, playlist: [])) == "a b d")
    }
}
