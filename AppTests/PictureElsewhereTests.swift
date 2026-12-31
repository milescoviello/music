import AVFoundation
import XCTest
@testable import Music

@MainActor
final class PictureElsewhereTests: XCTestCase {
    func testAPictureWithoutSoundIsMutedAndASongsOwnVideoIsNot() throws {
        let engine = VideoEngine()
        let client = VideoClient(configuration: .init(baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:9"))))
        engine.open(videoID: "AbCdEfGhIj0", client: client, at: 0, playing: false, silent: true)
        XCTAssertTrue(engine.player.isMuted)
        engine.open(videoID: "AbCdEfGhIj0", client: client, at: 0, playing: false)
        XCTAssertFalse(engine.player.isMuted)
        engine.stop()
    }

    func testThePictureKeepsTheSpeedItWasGivenUntilItCloses() {
        let engine = VideoEngine()
        engine.setRate(1.15)
        XCTAssertEqual(engine.player.defaultRate, 1.15, accuracy: 0.001)
        engine.stop()
        XCTAssertEqual(engine.player.defaultRate, 1)
    }

    func testAPictureNobodySeesIsNotShown() {
        let engine = VideoEngine()
        XCTAssertFalse(engine.isShown)
        var timesShown = 0
        engine.onShown = { timesShown += 1 }
        let layer = AVPlayerLayer()
        engine.attach(layer)
        XCTAssertTrue(engine.isShown)
        XCTAssertEqual(timesShown, 1)
        engine.detach(layer)
        XCTAssertFalse(engine.isShown)
    }

    func testThePictureFollowsAnotherDevicesClockItsJumpsAndItsPauses() async throws {
        let film = try await TestFilm(seconds: 180)
        defer { film.stop() }
        let engine = VideoEngine()
        var failure: String?
        engine.onFailure = { failure = $0 }
        let layer = AVPlayerLayer()
        engine.attach(layer)
        engine.open(videoID: "AbCdEfGhIj0", client: VideoClient(configuration: .init(baseURL: try film.address)),
                    at: 5, playing: true, silent: true)

        var clock = Clock(place: 6)
        try await settle(engine, on: clock)
        XCTAssertNil(failure)
        XCTAssertTrue(film.asked.first?.hasSuffix("master.m3u8?sound=0") == true)

        clock = Clock(place: 90)
        try await settle(engine, on: clock)

        let paused = clock.now
        for _ in 0 ..< 8 {
            engine.follow(place: paused, playing: false, speed: 1)
            try await Task.sleep(for: .milliseconds(250))
        }
        XCTAssertEqual(engine.player.rate, 0)
        XCTAssertEqual(try XCTUnwrap(engine.steadyPosition), paused, accuracy: 0.6)
        engine.stop()
    }

    private struct Clock {
        let start = Date.now
        let place: Double
        var now: Double { place + Date.now.timeIntervalSince(start) }
    }

    /// As long as the film lasts: a busy machine opens it slowly.
    private func settle(_ engine: VideoEngine, on clock: Clock) async throws {
        var inTime = 0
        var error = Double.infinity
        while inTime < 4, clock.now < 170 {
            engine.follow(place: clock.now, playing: true, speed: 1)
            if let picture = engine.steadyPosition {
                error = clock.now - picture
                inTime = abs(error) < 0.12 ? inTime + 1 : 0
            }
            try await Task.sleep(for: .milliseconds(250))
        }
        XCTAssertEqual(inTime, 4, "\(error) s from the clock")
    }
}
