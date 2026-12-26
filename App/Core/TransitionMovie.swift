import AVFoundation
import CoreText
import UIKit

enum TransitionMovie {
    enum Failure: LocalizedError {
        case stopped(String)
        case picture
        case sound(OSStatus)

        var errorDescription: String? {
            switch self {
            case .stopped(let why): why
            case .picture: "A picture could not be made."
            case .sound(let status): "The sound could not be written (\(status))."
            }
        }
    }

    private static let samplesAtOnce = 1024

    static func write(
        _ clip: any TransitionClipProtocol,
        to url: URL,
        progress: @Sendable (Double) -> Void = { _ in }
    ) async throws {
        try? FileManager.default.removeItem(at: url)
        let writer = try AVAssetWriter(outputURL: url, fileType: .mp4)
        writer.shouldOptimizeForNetworkUse = true
        let side = Int(clip.side())
        let video = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: side,
            AVVideoHeightKey: side,
            AVVideoColorPropertiesKey: [
                AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
                AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
                AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
            ],
        ])
        let pixels = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: video, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: side,
            kCVPixelBufferHeightKey as String: side,
        ])
        let audio = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: Double(clip.sampleRate()),
            AVNumberOfChannelsKey: 2,
            AVEncoderBitRateKey: 256_000,
        ])
        writer.add(video)
        writer.add(audio)
        guard writer.startWriting() else { throw stopped(writer) }
        writer.startSession(atSourceTime: .zero)

        let sound = clip.interleavedStereoF32Le()
        let format = try soundFormat(rate: clip.sampleRate())
        let samples = sound.count / format.bytesPerFrame
        let frames = Int(clip.frames())
        var frame = 0
        var sample = 0
        while frame < frames || sample < samples {
            try Task.checkCancellation()
            guard writer.status == .writing else { throw stopped(writer) }
            var isWaiting = true
            if frame < frames, video.isReadyForMoreMediaData {
                let time = CMTime(value: CMTimeValue(frame), timescale: CMTimeScale(clip.framesPerSecond()))
                let picture = try pixelBuffer(clip.opaqueRgba(index: UInt32(frame)), side: side, from: pixels)
                guard pixels.append(picture, withPresentationTime: time) else { throw stopped(writer) }
                frame += 1
                if frame == frames { video.markAsFinished() }
                progress(Double(frame) / Double(frames))
                isWaiting = false
            }
            if sample < samples, audio.isReadyForMoreMediaData {
                let count = min(samplesAtOnce, samples - sample)
                guard audio.append(try format.buffer(sound, from: sample, count: count)) else { throw stopped(writer) }
                sample += count
                if sample == samples { audio.markAsFinished() }
                isWaiting = false
            }
            if isWaiting { try await Task.sleep(for: .milliseconds(4)) }
        }
        await writer.finishWriting()
        guard writer.status == .completed else { throw stopped(writer) }
    }

    static func picture(_ clip: any TransitionClipProtocol, at frame: UInt32) -> CGImage? {
        let side = Int(clip.side())
        guard let bytes = CGDataProvider(data: clip.opaqueRgba(index: frame) as CFData) else { return nil }
        return CGImage(
            width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
            provider: bytes, decode: nil, shouldInterpolate: true, intent: .defaultIntent
        )
    }

    private static func stopped(_ writer: AVAssetWriter) -> Failure {
        .stopped(writer.error?.localizedDescription ?? "The video could not be written.")
    }

    private static func pixelBuffer(
        _ rgba: Data,
        side: Int,
        from adaptor: AVAssetWriterInputPixelBufferAdaptor
    ) throws -> CVPixelBuffer {
        var made: CVPixelBuffer?
        guard rgba.count == side * side * 4, let pool = adaptor.pixelBufferPool,
              CVPixelBufferPoolCreatePixelBuffer(nil, pool, &made) == kCVReturnSuccess, let made
        else { throw Failure.picture }
        CVPixelBufferLockBaseAddress(made, [])
        defer { CVPixelBufferUnlockBaseAddress(made, []) }
        guard let base = CVPixelBufferGetBaseAddress(made) else { throw Failure.picture }
        let stride = CVPixelBufferGetBytesPerRow(made)
        rgba.withUnsafeBytes { source in
            for row in 0 ..< side {
                let into = base.advanced(by: row * stride).assumingMemoryBound(to: UInt32.self)
                for column in 0 ..< side {
                    let pixel = UInt32(
                        littleEndian: source.loadUnaligned(fromByteOffset: (row * side + column) * 4, as: UInt32.self)
                    )
                    let swapped = (pixel & 0xFF00_FF00) | ((pixel & 0xFF) << 16) | ((pixel >> 16) & 0xFF)
                    into[column] = swapped.littleEndian
                }
            }
        }
        return made
    }

    private static func soundFormat(rate: UInt32) throws -> SoundFormat {
        var description = AudioStreamBasicDescription(
            mSampleRate: Double(rate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 8,
            mFramesPerPacket: 1,
            mBytesPerFrame: 8,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0
        )
        var made: CMAudioFormatDescription?
        let status = CMAudioFormatDescriptionCreate(
            allocator: nil, asbd: &description, layoutSize: 0, layout: nil,
            magicCookieSize: 0, magicCookie: nil, extensions: nil, formatDescriptionOut: &made
        )
        guard status == noErr, let made else { throw Failure.sound(status) }
        return SoundFormat(description: made, rate: rate)
    }

    private struct SoundFormat {
        let description: CMAudioFormatDescription
        let rate: UInt32
        let bytesPerFrame = 8

        func buffer(_ sound: Data, from first: Int, count: Int) throws -> CMSampleBuffer {
            let length = count * bytesPerFrame
            let start = sound.startIndex + first * bytesPerFrame
            var block: CMBlockBuffer?
            var status = CMBlockBufferCreateWithMemoryBlock(
                allocator: nil, memoryBlock: nil, blockLength: length, blockAllocator: nil,
                customBlockSource: nil, offsetToData: 0, dataLength: length,
                flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block
            )
            guard status == noErr, let block else { throw Failure.sound(status) }
            status = sound[start ..< start + length].withUnsafeBytes { bytes in
                guard let base = bytes.baseAddress else { return kCMBlockBufferNoErr }
                return CMBlockBufferReplaceDataBytes(
                    with: base, blockBuffer: block, offsetIntoDestination: 0, dataLength: length
                )
            }
            guard status == noErr else { throw Failure.sound(status) }
            var made: CMSampleBuffer?
            status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                allocator: nil, dataBuffer: block, formatDescription: description, sampleCount: count,
                presentationTimeStamp: CMTime(value: CMTimeValue(first), timescale: CMTimeScale(rate)),
                packetDescriptions: nil, sampleBufferOut: &made
            )
            guard status == noErr, let made else { throw Failure.sound(status) }
            return made
        }
    }
}

final class SystemLettering: ClipLettering {
    func lineWithin(text: String, size: Float, isBold: Bool, widest: Float) -> ClipLetters {
        let font = UIFont.systemFont(ofSize: CGFloat(size), weight: isBold ? .bold : .regular)
        let white = NSAttributedString.Key(kCTForegroundColorAttributeName as String)
        let style: [NSAttributedString.Key: Any] = [.font: font, white: CGColor(gray: 1, alpha: 1)]
        let whole = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: style))
        let dots = CTLineCreateWithAttributedString(NSAttributedString(string: "\u{2026}", attributes: style))
        let line = CTLineCreateTruncatedLine(whole, Double(widest), .end, dots) ?? whole
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        let width = Int(CTLineGetTypographicBounds(line, &ascent, &descent, nil).rounded(.up))
        let height = Int((ascent + descent).rounded(.up))
        guard width > 0, height > 0, let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
            space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue
        ), let drawn = context.data else {
            return ClipLetters(width: 0, height: 0, alpha: Data())
        }
        context.textPosition = CGPoint(x: 0, y: descent)
        CTLineDraw(line, context)
        return ClipLetters(
            width: UInt32(width),
            height: UInt32(height),
            alpha: Data(bytes: drawn, count: width * height)
        )
    }
}

extension ClipCover {
    init?(_ image: UIImage?) {
        guard let picture = image?.cgImage else { return nil }
        let (width, height) = (picture.width, picture.height)
        guard let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }
        let whole = CGRect(x: 0, y: 0, width: width, height: height)
        context.setFillColor(UIColor.black.cgColor)
        context.fill(whole)
        context.draw(picture, in: whole)
        guard let drawn = context.data else { return nil }
        self.init(
            straightRgba: Data(bytes: drawn, count: width * height * 4),
            width: UInt32(width),
            height: UInt32(height)
        )
    }
}
