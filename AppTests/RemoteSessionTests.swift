import XCTest
@testable import Music

@MainActor
final class RemoteSessionTests: XCTestCase {
    func testAPlayThatCannotReachTheComputerIsHandedBack() async throws {
        let nothingListensHere: UInt16 = 9
        let computer = RemotePlayers.Computer(id: "computer", name: "Test Computer", host: "127.0.0.1", port: nothingListensHere, token: "token")
        let base = try XCTUnwrap(URL(string: "http://127.0.0.1:\(nothingListensHere)"))
        let session = RemoteSession(computer: computer, base: base, token: "token", player: RustPlaybackController())
        var undelivered: RemoteCommand?
        session.onLost = { undelivered = $0 }
        var song = Song(id: "a", title: "Song A")
        song.artist = "Test Artist"
        session.send(.playSongs([song], from: 0, source: "Album"))
        // No time limit: a busy machine took 54 s between the two tries.
        await session.finishSending()
        XCTAssertEqual(undelivered?.action, .playSongs)
        session.stop()
    }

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
