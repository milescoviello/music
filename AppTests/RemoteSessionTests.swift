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
        // Two refused tries 0.7 s apart, or a refused one and one that times out (10 s): the
        // system has been seen to report a refused connection late, so the second times out.
        await fulfillment(of: [handedBack], timeout: 60)
        XCTAssertEqual(undelivered?.action, .playSongs)
        session.stop()
    }

    /// A command that times out while the computer is silent is handed back: it was given up
    /// on without a word before, and the play went nowhere (#160).
    func testWhatACommandNeedsAfterEachTry() {
        typealias Session = RemoteSession
        XCTAssertEqual(Session.next(after: .delivered, tries: 1, heardSinceSent: false), .done)
        XCTAssertEqual(Session.next(after: .unreachable, tries: 1, heardSinceSent: false), .retry)
        XCTAssertEqual(Session.next(after: .unreachable, tries: 2, heardSinceSent: false), .handBack)
        XCTAssertEqual(Session.next(after: .unknown, tries: 2, heardSinceSent: false), .handBack)
        XCTAssertEqual(Session.next(after: .unknown, tries: 1, heardSinceSent: false), .handBack)
        XCTAssertEqual(Session.next(after: .unknown, tries: 1, heardSinceSent: true), .done)
    }
}
