import Foundation
import Testing

@testable import MusicLogic

struct SyncSpacingTests {
    @Test func aSyncWaitsOutTheGapAfterTheLastOneFinished() {
        var spacing = SyncSpacing(minimum: 120)
        let start = Date(timeIntervalSince1970: 1_000)
        #expect(spacing.allows(at: start))
        spacing.finished(at: start)
        #expect(!spacing.allows(at: start.addingTimeInterval(30)))
        #expect(!spacing.allows(at: start.addingTimeInterval(119)))
        #expect(spacing.allows(at: start.addingTimeInterval(120)))
    }
}
