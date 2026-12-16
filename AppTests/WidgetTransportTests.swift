import AppIntents
import XCTest
@testable import Music

/// The widget's play, next and previous buttons are intents the system runs in the app's
/// process, where the player is: as audio playback intents the system stopped running them
/// at all (#153). Run in the iOS simulator (hosted in the app) by CI on the build VM.
final class WidgetTransportTests: XCTestCase {
    func testTheTransportButtonsAreRunInTheApp() {
        let transport: [any LiveActivityIntent.Type] = [TogglePlaybackIntent.self, NextTrackIntent.self, PreviousTrackIntent.self]
        XCTAssertEqual(transport.count, 3)
    }

    func testAPressIsWrittenDownAndReadBackAsTheSameAction() {
        for action: WidgetControl.Action in [.toggle, .next, .previous, .mix(3), .playlist("playlist-a")] {
            XCTAssertEqual(WidgetControl.Action(written: action.written), action)
        }
        XCTAssertNil(WidgetControl.Action(written: "rewind"))
    }
}
