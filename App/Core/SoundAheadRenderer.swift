import AVFoundation

/// AirPlay 2 buffers what comes through these two and nothing else: sound played as it is made goes to
/// the speakers in real time.
final class SoundAheadRenderer: SoundAhead, @unchecked Sendable {
    private let lock = NSLock()
    private let starting = DispatchQueue(label: "Music sound ahead")
    private var renderer = AVSampleBufferAudioRenderer()
    private var clock = AVSampleBufferRenderSynchronizer()
    private var isPlaying = false
    private var gain: Float = 1
    private var lost: NSObjectProtocol?

    init() {
        connect()
    }

    private func connect() {
        clock.addRenderer(renderer)
        renderer.volume = gain
        if let lost { NotificationCenter.default.removeObserver(lost) }
        lost = NotificationCenter.default.addObserver(
            forName: .AVSampleBufferAudioRendererWasFlushedAutomatically,
            object: renderer,
            queue: nil
        ) { _ in soundSentWasLost() }
    }

    func wantsMore() -> Bool {
        lock.withLock { renderer.isReadyForMoreMediaData }
    }

    func enqueue(interleavedStereoF32Le: Data, firstFrame: Int64, rate: UInt32) {
        guard let sound = try? StereoSound(rate: rate).buffer(interleavedStereoF32Le, at: firstFrame) else { return }
        lock.withLock { renderer.enqueue(sound) }
    }

    func setPlaying(playing: Bool) {
        lock.withLock {
            isPlaying = playing
            if !playing { clock.rate = 0 }
        }
        guard playing else { return }
        // Starting the audio session can take a second, and the player waits for this call.
        starting.async { [self] in
            _ = AudioSessionCoordinator.startSession()
            lock.withLock {
                if isPlaying { clock.rate = 1 }
            }
        }
    }

    func setGain(gain: Float) {
        lock.withLock {
            self.gain = gain
            renderer.volume = gain
        }
    }

    func flushUntil(nextFrame: Int64, rate: UInt32) {
        lock.withLock {
            if renderer.status == .failed {
                renderer = AVSampleBufferAudioRenderer()
                clock = AVSampleBufferRenderSynchronizer()
                connect()
            }
            let next = CMTime(value: nextFrame, timescale: CMTimeScale(rate))
            clock.setRate(0, time: next)
            renderer.flush()
            if isPlaying { clock.setRate(1, time: next) }
        }
    }

    func heardFrame(rate: UInt32) -> Int64 {
        let now = lock.withLock { clock.currentTime() }
        return CMTimeConvertScale(now, timescale: CMTimeScale(rate), method: .default).value
    }
}
