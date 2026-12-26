import XCTest
@testable import Music

final class SoundAheadRendererTests: XCTestCase {
    private let rate: UInt32 = 48_000

    func testTheClockStandsWhereItIsToldUntilItPlays() {
        let output = SoundAheadRenderer()
        output.flushUntil(nextFrame: 96_000, rate: rate)
        XCTAssertEqual(output.heardFrame(rate: rate), 96_000)
        XCTAssertTrue(output.wantsMore())
        output.enqueue(interleavedStereoF32Le: Data(count: 4_096 * 8), firstFrame: 96_000, rate: rate)
        XCTAssertEqual(output.heardFrame(rate: rate), 96_000)
        output.flushUntil(nextFrame: 480_000, rate: rate)
        XCTAssertEqual(output.heardFrame(rate: rate), 480_000)
    }

    func testABufferHoldsTheSoundAtItsPlace() throws {
        let samples: [Float] = [0.25, -0.25, 0.5, -0.5, 0.75, -0.75]
        let buffer = try StereoSound(rate: rate).buffer(samples.withUnsafeBytes { Data($0) }, at: 48_000)
        XCTAssertEqual(buffer.presentationTimeStamp.seconds, 1)
        XCTAssertEqual(buffer.numSamples, 3)
        let kept = try XCTUnwrap(buffer.dataBuffer).dataBytes().withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
        XCTAssertEqual(kept, samples)
    }
}
