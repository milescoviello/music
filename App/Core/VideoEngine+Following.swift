import Foundation

extension VideoEngine {
    /// A seek lands up to a quarter second off: held to less, a paused picture would be moved for ever.
    private static let pausedWithin = 0.5

    func follow(place: Double, playing: Bool, speed: Float) {
        let target = min(max(0, place), length.map { max(0, $0 - 0.25) } ?? .infinity)
        let plays = playing && target == place
        if plays != wantsPlaying { plays ? play() : pause() }
        guard let picture = steadyPosition else { return }
        let behind = target - picture
        guard plays else {
            if abs(behind) > Self.pausedWithin { seek(to: target) }
            return
        }
        switch sync.step(secondsBehind: behind) {
        case .seek:
            Task { await Diagnostics.shared.record("video", String(format: "the picture was %.1f s behind: moved", behind)) }
            seek(to: target)
        case let .rate(rate):
            setRate(Float(rate) * speed)
        }
    }
}
