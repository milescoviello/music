import XCTest
@testable import Music

/// The iPhone's half of Play On giving up on a computer it cannot reach: a list chosen to
/// play there comes back to be played on the phone instead of going nowhere. Run in the iOS
/// simulator (hosted in the app) by CI on the build VM.
@MainActor
final class RemoteSessionTests: XCTestCase {
    func testAPlayThatCannotReachTheComputerIsHandedBack() async throws {
        // A port nothing listens on.
        let computer = RemotePlayers.Computer(id: "computer", name: "Test Computer", host: "127.0.0.1", port: 9, token: "token")
        let base = try XCTUnwrap(URL(string: "http://127.0.0.1:9"))
        let session = RemoteSession(computer: computer, base: base, token: "token", player: RustPlaybackController())
        let handedBack = expectation(description: "handed back")
        var undelivered: RemoteCommand?
        session.onLost = { command in
            undelivered = command
            handedBack.fulfill()
        }
        var song = Song(id: "a", title: "Song A")
        song.artist = "Test Artist"
        session.send(.playSongs([song], from: 0, source: "Album"))
        // Two failed tries 0.7 s apart are enough, but the host app's launch can hold the main
        // actor for several seconds on a slow simulator.
        await fulfillment(of: [handedBack], timeout: 30)
        XCTAssertEqual(undelivered?.action, .playSongs)
        session.stop()
    }
}
