import Foundation

/// Measured from a file on the phone, a download or a cached stream, never from a
/// stream in flight: the end of a track is only readable once the whole file is here.
struct TrackShape: Codable, Hashable, Sendable {
    var intro: LoudnessRamp
    /// Index 0 is the last measurement, the track's end. See `LoudnessRamp`.
    var outro: LoudnessRamp
    var measuredLoudness: Double?
    /// The same as the sonic service's `/levels?points=128` and Plex's `?subsample=128`, so
    /// `SeekbarShape` draws either the same way. Optional: shapes measured before it
    /// existed have none, and are measured again.
    var levels: [Float]?

    static let levelPoints = 128
    /// Where Plex's readings bottom out. `SeekbarShape` draws nothing below −35 anyway;
    /// this keeps a long silence from dragging a bucket's mean down with it.
    static let levelFloor: Float = -40

    static func levels(fromMomentary readings: [Float], points: Int = levelPoints) -> [Float] {
        let floored = readings.map { max($0, levelFloor) }
        guard points > 0, floored.count > points else { return rounded(floored) }
        return rounded((0..<points).map { bucket in
            let span = floored[bucket * floored.count / points..<(bucket + 1) * floored.count / points]
            return span.reduce(0, +) / Float(span.count)
        })
    }

    static func measure(momentary readings: [Float], hop: Double = LoudnessMeter.hop) -> TrackShape? {
        guard !readings.isEmpty, hop > 0 else { return nil }
        let rampReadings = Int((SweetFades.analysedSeconds / hop).rounded())
        return TrackShape(
            intro: LoudnessRamp(levels: rounded(Array(readings.prefix(rampReadings))), hop: hop),
            // Measured forwards like everything else, read backwards from the end.
            outro: LoudnessRamp(levels: rounded(readings.suffix(rampReadings).reversed()), hop: hop),
            measuredLoudness: LoudnessMeter.integrated(readings),
            levels: levels(fromMomentary: readings)
        )
    }

    static func measure(channels: [[Float]], sampleRate: Double) -> TrackShape? {
        measure(momentary: LoudnessMeter.momentary(channels: channels, sampleRate: sampleRate))
    }

    /// A tenth of a decibel is far finer than any threshold this is compared against,
    /// and it keeps a stored shape to a kilobyte or so.
    private static func rounded(_ levels: [Float]) -> [Float] {
        levels.map { ($0 * 10).rounded() / 10 }
    }
}

extension TrackShape {
    static func fromLevels(_ levels: [Float], hop: Double) -> TrackShape? {
        guard hop > 0, levels.count >= 2 else { return nil }
        let span = max(1, min(levels.count, Int((SweetFades.analysedSeconds / hop).rounded())))
        return TrackShape(
            intro: LoudnessRamp(levels: Array(levels.prefix(span)), hop: hop),
            outro: LoudnessRamp(levels: Array(levels.suffix(span).reversed()), hop: hop),
            measuredLoudness: LoudnessMeter.integrated(levels)
        )
    }
}
