import XCTest
@testable import Music

/// Music paused by an interruption (another app's sound, a call, Siri) resumes when it ends only if the audio
/// session knew it was playing when it began.
@MainActor
final class InterruptionResumeTests: XCTestCase {
    func testThePlayersPlayStateReachesTheAudioSession() {
        let player = RustPlaybackController()
        XCTAssertFalse(player.session.toldPlaying)
        player.mirrorVideo(elapsed: 1, duration: 10, isPlaying: true, isBuffering: false)
        XCTAssertTrue(player.session.toldPlaying)
        player.mirrorVideo(elapsed: 2, duration: 10, isPlaying: false, isBuffering: false)
        XCTAssertFalse(player.session.toldPlaying)
    }

    func testMusicPlayingOnAnotherDeviceIsNotPlayingHere() async throws {
        let player = RustPlaybackController()
        let computer = RemotePlayers.Computer(id: "computer", name: "Test Computer", host: "127.0.0.1", port: 9, token: "token")
        let base = try XCTUnwrap(URL(string: "http://127.0.0.1:9"))
        player.mirrorVideo(elapsed: 1, duration: 10, isPlaying: true, isBuffering: false)
        player.control(RemoteSession(computer: computer, base: base, token: "token", player: player))
        XCTAssertTrue(player.isPlaying)
        XCTAssertFalse(player.session.toldPlaying)
        await player.controlLocally()
        XCTAssertEqual(player.session.toldPlaying, player.isPlaying)
    }
}
