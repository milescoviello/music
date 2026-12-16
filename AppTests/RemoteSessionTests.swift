import Darwin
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

/// Room for the main thread's frames, made before any signal: the handler must not allocate.
nonisolated(unsafe) private let mainFrames = UnsafeMutablePointer<UnsafeMutableRawPointer?>.allocate(capacity: 128)

/// Runs on the main thread when signalled: its frames to standard error, which the test log keeps.
private func printMainThreadFrames(_: Int32) {
    let count = backtrace(mainFrames, 128)
    backtrace_symbols_fd(mainFrames, count, STDERR_FILENO)
}

/// The longest the main thread, and Swift's shared threads, went without running what was
/// queued on them, and when that began: what holds back a hand-back that is due, should it
/// be late (#160). A request's answer comes back on the shared threads before it reaches the
/// main actor, so either being held stops it. Held for 5 s and again for 30 s, the main
/// thread is signalled to print where it is.
private final class MainThreadWatch: @unchecked Sendable {
    private let lock = NSLock()
    private let started = Date.now
    private let mainThread = pthread_self()
    private var running = true
    private var answered = Date.now
    private var longest: TimeInterval = 0
    private var longestFrom: TimeInterval = 0
    private var sharedLongest: TimeInterval = 0
    private var sharedLongestFrom: TimeInterval = 0

    @MainActor
    func start() {
        signal(SIGUSR2, printMainThreadFrames)
        Thread.detachNewThread { [self] in
            var printedAt: [TimeInterval] = []
            while lock.withLock({ running }) {
                let asked = Date.now
                DispatchQueue.main.async { [self] in
                    let waited = Date.now.timeIntervalSince(asked)
                    lock.withLock {
                        answered = .now
                        if waited > longest {
                            longest = waited
                            longestFrom = asked.timeIntervalSince(started)
                        }
                    }
                }
                Task.detached(priority: .userInitiated) { [self] in
                    let waited = Date.now.timeIntervalSince(asked)
                    lock.withLock {
                        if waited > sharedLongest {
                            sharedLongest = waited
                            sharedLongestFrom = asked.timeIntervalSince(started)
                        }
                    }
                }
                let held = Date.now.timeIntervalSince(lock.withLock { answered })
                if let due = [5.0, 30.0].first(where: { held >= $0 && !printedAt.contains($0) }) {
                    printedAt.append(due)
                    FileHandle.standardError.write(Data("RemoteSessionTests: the main thread has not answered for \(Int(held)) s; where it is:\n".utf8))
                    pthread_kill(mainThread, SIGUSR2)
                }
                Thread.sleep(forTimeInterval: 0.1)
            }
        }
    }

    func stop() -> String {
        signal(SIGUSR2, SIG_DFL)
        return lock.withLock {
            running = false
            return String(
                format: "the main thread's longest wait was %.1f s, from %.1f s into the test; the shared threads' was %.1f s, from %.1f s",
                longest, longestFrom, sharedLongest, sharedLongestFrom
            )
        }
    }
}
