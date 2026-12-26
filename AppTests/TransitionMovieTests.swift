import AVFoundation
import XCTest
@testable import Music

final class TransitionMovieTests: XCTestCase {
    func testTheFileHasThePicturesInTheirColoursAndTheSoundInTime() async throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "\(UUID().uuidString).mp4")
        defer { try? FileManager.default.removeItem(at: file) }
        try await TransitionMovie.write(RedThenBlue(), to: file)

        let asset = AVURLAsset(url: file)
        let length = try await asset.load(.duration).seconds
        XCTAssertEqual(length, 1, accuracy: 0.06)
        let frames = AVAssetImageGenerator(asset: asset)
        frames.requestedTimeToleranceBefore = .zero
        frames.requestedTimeToleranceAfter = .zero
        for (second, wanted) in [(0.2, RedThenBlue.red), (0.8, RedThenBlue.blue)] {
            let picture = try await frames.image(at: CMTime(seconds: second, preferredTimescale: 600)).image
            for (got, want) in zip(try middle(of: picture), wanted) {
                XCTAssertEqual(Double(got), Double(want), accuracy: 12, "at \(second) s")
            }
        }
        let beep = try await firstLoudSecond(asset)
        XCTAssertEqual(try XCTUnwrap(beep), 0.5, accuracy: 0.03)
    }

    func testLettersAreDrawnAndALongLineIsCutToFit() {
        let words = SystemLettering()
        let short = words.lineWithin(text: "Song A", size: 30, isBold: true, widest: 400)
        XCTAssertEqual(short.alpha.count, Int(short.width * short.height))
        XCTAssertGreaterThan(short.alpha.max() ?? 0, 200)
        let long = words.lineWithin(text: String(repeating: "Song A ", count: 40), size: 30, isBold: true, widest: 400)
        XCTAssertLessThanOrEqual(long.width, 401)
        XCTAssertGreaterThan(long.width, 300)
    }

    private func middle(of picture: CGImage) throws -> [UInt8] {
        let context = try XCTUnwrap(CGContext(
            data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        context.draw(picture, in: CGRect(x: 0, y: 0, width: 1, height: 1))
        let drawn = try XCTUnwrap(context.data).assumingMemoryBound(to: UInt8.self)
        return [drawn[0], drawn[1], drawn[2]]
    }

    private func firstLoudSecond(_ asset: AVURLAsset) async throws -> Double? {
        let track = try await asset.loadTracks(withMediaType: .audio)
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: try XCTUnwrap(track.first), outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVLinearPCMBitDepthKey: 32,
            AVLinearPCMIsFloatKey: true,
            AVLinearPCMIsNonInterleaved: false,
        ])
        reader.add(output)
        reader.startReading()
        while let buffer = output.copyNextSampleBuffer() {
            guard let block = buffer.dataBuffer else { continue }
            let samples = try block.dataBytes().withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
            if let loud = samples.firstIndex(where: { abs($0) > 0.1 }) {
                return buffer.presentationTimeStamp.seconds + Double(loud / 2) / 48_000
            }
        }
        return nil
    }
}

private final class RedThenBlue: TransitionClipProtocol {
    static let red: [UInt8] = [200, 40, 40]
    static let blue: [UInt8] = [30, 60, 190]

    func side() -> UInt32 { 128 }
    func frames() -> UInt32 { 30 }
    func framesPerSecond() -> UInt32 { 30 }
    func sampleRate() -> UInt32 { 48_000 }

    func opaqueRgba(index: UInt32) -> Data {
        let pixel = (index < 15 ? Self.red : Self.blue) + [255]
        return Data((0 ..< 128 * 128).flatMap { _ in pixel })
    }

    func interleavedStereoF32Le() -> Data {
        let samples = (0 ..< 48_000).flatMap { index -> [Float] in
            let loud: Float = index < 24_000 ? 0 : 0.5
            let value = loud * sin(Float(index) * 440 * 2 * .pi / 48_000)
            return [value, value]
        }
        return samples.withUnsafeBytes { Data($0) }
    }
}
