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
        let watch = MainThreadWatch()
        watch.start()
        var song = Song(id: "a", title: "Song A")
        song.artist = "Test Artist"
        session.send(.playSongs([song], from: 0, source: "Album"))
        // Two failed tries 0.7 s apart are enough, but the host app's launch can hold the main
        // actor for most of a minute on a busy build machine (over 30 s, seen 12-09). The test
        // ends as soon as the play is handed back; the limit only says when to give up.
        let outcome = await XCTWaiter().fulfillment(of: [handedBack], timeout: 120)
        let held = watch.stop()
        if outcome != .completed {
            XCTFail("not handed back in 120 s; \(held)")
        }
        XCTAssertEqual(undelivered?.action, .playSongs)
        session.stop()
    }
}

/// The longest the main thread went without running what was queued on it, and when that
/// began: what holds back a hand-back that is due, should it be late (#160).
private final class MainThreadWatch: @unchecked Sendable {
    private let lock = NSLock()
    private let started = Date.now
    private var running = true
    private var longest: TimeInterval = 0
    private var longestFrom: TimeInterval = 0

    func start() {
        Thread.detachNewThread { [self] in
            while lock.withLock({ running }) {
                let asked = Date.now
                DispatchQueue.main.async { [self] in
                    let waited = Date.now.timeIntervalSince(asked)
                    lock.withLock {
                        if waited > longest {
                            longest = waited
                            longestFrom = asked.timeIntervalSince(started)
                        }
                    }
                }
                Thread.sleep(forTimeInterval: 0.1)
            }
        }
    }

    func stop() -> String {
        lock.withLock {
            running = false
            return String(format: "the main thread's longest wait was %.1f s, from %.1f s into the test", longest, longestFrom)
        }
    }
}
