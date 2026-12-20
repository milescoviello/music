import XCTest
@testable import Music

/// Music paused by an interruption (another app's sound, a call, Siri) resumes when it ends
/// only if the audio session knew it was playing when it began: the player has to tell it
/// every change of its play state. It told it none, so nothing ever resumed. Run in the
/// iOS simulator (hosted in the app) by CI on the build VM.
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
}
