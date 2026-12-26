import CoreMedia

struct StereoSound {
    struct Failure: LocalizedError {
        let status: OSStatus
        var errorDescription: String? { "The sound could not be prepared (\(status))." }
    }

    static let bytesPerFrame = 8

    let rate: UInt32
    private let description: CMAudioFormatDescription

    init(rate: UInt32) throws {
        self.rate = rate
        var interleavedFloats = AudioStreamBasicDescription(
            mSampleRate: Double(rate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: UInt32(Self.bytesPerFrame),
            mFramesPerPacket: 1,
            mBytesPerFrame: UInt32(Self.bytesPerFrame),
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0
        )
        var made: CMAudioFormatDescription?
        let status = CMAudioFormatDescriptionCreate(
            allocator: nil, asbd: &interleavedFloats, layoutSize: 0, layout: nil,
            magicCookieSize: 0, magicCookie: nil, extensions: nil, formatDescriptionOut: &made
        )
        guard status == noErr, let made else { throw Failure(status: status) }
        description = made
    }

    func buffer(_ interleaved: Data, at frame: Int64) throws -> CMSampleBuffer {
        var block: CMBlockBuffer?
        var status = CMBlockBufferCreateWithMemoryBlock(
            allocator: nil, memoryBlock: nil, blockLength: interleaved.count, blockAllocator: nil,
            customBlockSource: nil, offsetToData: 0, dataLength: interleaved.count,
            flags: kCMBlockBufferAssureMemoryNowFlag, blockBufferOut: &block
        )
        guard status == noErr, let block else { throw Failure(status: status) }
        status = interleaved.withUnsafeBytes { bytes in
            guard let base = bytes.baseAddress else { return kCMBlockBufferNoErr }
            return CMBlockBufferReplaceDataBytes(
                with: base, blockBuffer: block, offsetIntoDestination: 0, dataLength: bytes.count
            )
        }
        guard status == noErr else { throw Failure(status: status) }
        var made: CMSampleBuffer?
        status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: nil, dataBuffer: block, formatDescription: description,
            sampleCount: interleaved.count / Self.bytesPerFrame,
            presentationTimeStamp: CMTime(value: frame, timescale: CMTimeScale(rate)),
            packetDescriptions: nil, sampleBufferOut: &made
        )
        guard status == noErr, let made else { throw Failure(status: status) }
        return made
    }
}
