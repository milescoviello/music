/// A seek stops the picture for a moment; a little fast or slow goes unseen where there is no sound.
struct PictureSync: Equatable {
    enum Step: Equatable {
        case seek
        case rate(Double)
    }

    private static let seeksBeyond = 1.5
    private static let hurriesBeyond = 0.5
    private static let correctsBeyond = 0.1
    private static let settledWithin = 0.02

    private var correction = 0.0

    mutating func step(secondsBehind behind: Double) -> Step {
        if abs(behind) > Self.seeksBeyond {
            correction = 0
            return .seek
        }
        if correction == 0, abs(behind) > Self.correctsBeyond {
            let size = abs(behind) > Self.hurriesBeyond ? 0.15 : 0.05
            correction = behind > 0 ? size : -size
        } else if correction != 0, abs(behind) < Self.settledWithin || (behind > 0) != (correction > 0) {
            correction = 0
        }
        return .rate(1 + correction)
    }
}
