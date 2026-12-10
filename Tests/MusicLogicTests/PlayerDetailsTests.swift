import Foundation
import Testing

@testable import MusicLogic

/// The codec line's details, as the player and the widget both show them.
struct PlayerDetailsTests {
    @Test func eachPartShowsOnlyWhenItSaysSomething() {
        #expect(PlayerDetails.line(downloaded: true, plays: 12, position: 2, queued: 40)
            == ["Downloaded", "12 plays", "3 of 40"])
        #expect(PlayerDetails.line(downloaded: false, plays: 1, position: 0, queued: 1) == ["1 play"])
        #expect(PlayerDetails.line(downloaded: false, plays: 0, position: 0, queued: 0).isEmpty)
    }
}
