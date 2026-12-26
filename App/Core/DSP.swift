import Foundation

enum Decibels {
    static func from(linear value: Double) -> Double {
        value > 0 ? 20 * log10(value) : -.infinity
    }
}

enum LoudnessLeveling {
    /// "+4 dB from the reference" is −14 LUFS, where most streaming services normalise.
    static let defaultPreamp = 4.0
    static let preampOptions: [Double] = [6, 5, 4, 3, 2, 1, 0]
}

/// Robert Bristow-Johnson's "Audio EQ Cookbook": a preset means the same here as in other equalizers.
struct Biquad: Equatable, Sendable {
    var b0: Float = 1
    var b1: Float = 0
    var b2: Float = 0
    var a1: Float = 0
    var a2: Float = 0

    static let identity = Biquad()

    var isIdentity: Bool { self == .identity }

    static func peaking(
        frequency: Double,
        gain decibels: Double,
        octaves: Double,
        sampleRate: Double
    ) -> Biquad {
        // A band at or past Nyquist cannot be built, and one just below it is unstable.
        guard abs(decibels) > 0.001, sampleRate > 0, frequency < sampleRate * 0.45 else {
            return .identity
        }

        let a = pow(10, decibels / 40)
        let w0 = 2 * Double.pi * frequency / sampleRate
        let sinW0 = sin(w0)
        let alpha = sinW0 * sinh(log(2) / 2 * octaves * w0 / sinW0)
        let cosW0 = cos(w0)

        return normalised(
            b0: 1 + alpha * a, b1: -2 * cosW0, b2: 1 - alpha * a,
            a0: 1 + alpha / a, a1: -2 * cosW0, a2: 1 - alpha / a
        )
    }

    static func highShelf(
        frequency: Double,
        gain decibels: Double,
        q: Double,
        sampleRate: Double
    ) -> Biquad {
        let a = pow(10, decibels / 40)
        let w0 = 2 * Double.pi * frequency / sampleRate
        let cosW0 = cos(w0)
        let alpha = sin(w0) / (2 * q)
        let root = 2 * sqrt(a) * alpha

        return normalised(
            b0: a * ((a + 1) + (a - 1) * cosW0 + root),
            b1: -2 * a * ((a - 1) + (a + 1) * cosW0),
            b2: a * ((a + 1) + (a - 1) * cosW0 - root),
            a0: (a + 1) - (a - 1) * cosW0 + root,
            a1: 2 * ((a - 1) - (a + 1) * cosW0),
            a2: (a + 1) - (a - 1) * cosW0 - root
        )
    }

    static func lowShelf(
        frequency: Double,
        gain decibels: Double,
        q: Double,
        sampleRate: Double
    ) -> Biquad {
        let a = pow(10, decibels / 40)
        let w0 = 2 * Double.pi * frequency / sampleRate
        let cosW0 = cos(w0)
        let alpha = sin(w0) / (2 * q)
        let root = 2 * sqrt(a) * alpha

        return normalised(
            b0: a * ((a + 1) - (a - 1) * cosW0 + root),
            b1: 2 * a * ((a - 1) - (a + 1) * cosW0),
            b2: a * ((a + 1) - (a - 1) * cosW0 - root),
            a0: (a + 1) + (a - 1) * cosW0 + root,
            a1: -2 * ((a - 1) + (a + 1) * cosW0),
            a2: (a + 1) + (a - 1) * cosW0 - root
        )
    }

    static func highPass(frequency: Double, q: Double, sampleRate: Double) -> Biquad {
        let w0 = 2 * Double.pi * frequency / sampleRate
        let cosW0 = cos(w0)
        let alpha = sin(w0) / (2 * q)

        return normalised(
            b0: (1 + cosW0) / 2, b1: -(1 + cosW0), b2: (1 + cosW0) / 2,
            a0: 1 + alpha, a1: -2 * cosW0, a2: 1 - alpha
        )
    }

    private static func normalised(
        b0: Double, b1: Double, b2: Double,
        a0: Double, a1: Double, a2: Double
    ) -> Biquad {
        Biquad(
            b0: Float(b0 / a0), b1: Float(b1 / a0), b2: Float(b2 / a0),
            a1: Float(a1 / a0), a2: Float(a2 / a0)
        )
    }

    func response(at frequency: Double, sampleRate: Double) -> Double {
        let w = 2 * Double.pi * frequency / sampleRate
        let (c1, s1, c2, s2) = (cos(w), sin(w), cos(2 * w), sin(2 * w))
        let numRe = Double(b0) + Double(b1) * c1 + Double(b2) * c2
        let numIm = -(Double(b1) * s1 + Double(b2) * s2)
        let denRe = 1 + Double(a1) * c1 + Double(a2) * c2
        let denIm = -(Double(a1) * s1 + Double(a2) * s2)
        let magnitude = sqrt((numRe * numRe + numIm * numIm) / (denRe * denRe + denIm * denIm))
        return Decibels.from(linear: magnitude)
    }
}

enum Equalizer {
    /// Plexamp's own band table.
    static let frequencies: [Double] = [31.25, 62.5, 125, 250, 500, 1_000, 2_000, 4_000, 8_000, 16_000]
    static let bandCount = 10
    static let labels = ["31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"]
    static let gainRange: ClosedRange<Float> = -12...12
    /// Neighbouring bells meet at their half-gain points, so equal boosts sum to a near-flat shelf; it is also
    /// the Q of 1.41 that AutoEQ's ten-band corrections are computed for.
    static let bandwidthOctaves = 1.0

    static func resample(_ gains: [Float], from source: [Double]) -> [Float] {
        guard gains.count == source.count, let first = gains.first, let last = gains.last else {
            return Array(repeating: 0, count: bandCount)
        }
        let points = zip(source.map(log2), gains).sorted { $0.0 < $1.0 }

        return frequencies.map { frequency in
            let x = log2(frequency)
            guard let upper = points.firstIndex(where: { $0.0 >= x }) else { return last }
            guard upper > 0 else { return first }
            let (x0, y0) = points[upper - 1]
            let (x1, y1) = points[upper]
            let t = Float((x - x0) / (x1 - x0))
            return y0 + (y1 - y0) * t
        }
    }
}

/// ITU-R BS.1770.
enum LoudnessMeter {
    static let window = 0.4
    static let hop = 0.1

    static func momentary(channels: [[Float]], sampleRate: Double) -> [Float] {
        guard var meter = MomentaryLoudness(sampleRate: sampleRate, channels: channels.count) else { return [] }
        meter.add(channels)
        return meter.finish()
    }

    /// BS.1770's gates: −70 LUFS absolute, then −10 LU relative.
    static func integrated(_ levels: [Float]) -> Double? {
        let audible = levels.filter { $0 > -70 }
        guard !audible.isEmpty else { return nil }
        let meanPower = audible.reduce(0.0) { $0 + pow(10, Double($1) / 10) } / Double(audible.count)
        let gate = 10 * log10(meanPower) - 10
        let kept = audible.filter { Double($0) > gate }
        guard !kept.isEmpty else { return nil }
        let keptPower = kept.reduce(0.0) { $0 + pow(10, Double($1) / 10) } / Double(kept.count)
        return 10 * log10(keptPower)
    }
}

/// Block by block, a whole track is measured in the memory of one block.
struct MomentaryLoudness {
    private let shelf: Biquad
    private let highPass: Biquad
    private let windowFrames: Int
    private let hopFrames: Int
    private var state: [(Float, Float, Float, Float)]
    private var total: Double = 0
    private var frames = 0
    private var nextStart = 0
    private var open: [(start: Int, total: Double)] = []
    private var power: [Double] = []
    private var levels: [Float] = []

    init?(sampleRate: Double, channels: Int) {
        guard sampleRate > 0, channels > 0 else { return nil }
        shelf = Biquad.highShelf(frequency: 1_500, gain: 4, q: 1 / 2.squareRoot(), sampleRate: sampleRate)
        highPass = Biquad.highPass(frequency: 38, q: 0.5, sampleRate: sampleRate)
        windowFrames = max(1, Int(LoudnessMeter.window * sampleRate))
        hopFrames = max(1, Int(LoudnessMeter.hop * sampleRate))
        state = Array(repeating: (0, 0, 0, 0), count: channels)
    }

    mutating func add(_ channels: [[Float]]) {
        guard let length = channels.first?.count, length > 0 else { return }
        if power.count < length { power = [Double](repeating: 0, count: length) }
        for index in 0..<length { power[index] = 0 }

        for (channel, samples) in channels.prefix(state.count).enumerated() {
            var z = state[channel]
            for index in 0..<min(length, samples.count) {
                let x = samples[index]
                let y1 = shelf.b0 * x + z.0
                z.0 = shelf.b1 * x - shelf.a1 * y1 + z.1
                z.1 = shelf.b2 * x - shelf.a2 * y1
                let y2 = highPass.b0 * y1 + z.2
                z.2 = highPass.b1 * y1 - highPass.a1 * y2 + z.3
                z.3 = highPass.b2 * y1 - highPass.a2 * y2
                power[index] += Double(y2 * y2)
            }
            state[channel] = z
        }

        for index in 0..<length {
            if frames == nextStart {
                open.append((frames, total))
                nextStart += hopFrames
            }
            total += power[index]
            frames += 1
            // Windows fill in the order they began, so only the oldest can be full.
            if let oldest = open.first, frames - oldest.start == windowFrames {
                close(oldest)
                open.removeFirst()
            }
        }
    }

    mutating func finish() -> [Float] {
        for window in open { close(window) }
        open.removeAll()
        return levels
    }

    private mutating func close(_ window: (start: Int, total: Double)) {
        let mean = (total - window.total) / Double(frames - window.start)
        levels.append(Float(mean > 0 ? -0.691 + 10 * log10(mean) : -120))
    }
}

struct LoudnessRamp: Codable, Hashable, Sendable {
    var levels: [Float]
    var hop: Double = LoudnessMeter.hop

    /// Never there in the measured span: no overlap rather than a guessed one.
    func time(toReach threshold: Double) -> Double {
        let target = Float(threshold)
        for (index, level) in levels.enumerated() where level >= target {
            guard index > 0 else { return 0 }
            let previous = levels[index - 1]
            let fraction = previous < level ? Double((target - previous) / (level - previous)) : 0
            return (Double(index - 1) + min(max(fraction, 0), 1)) * hop
        }
        return 0
    }
}

enum SweetFades {
    static let analysedSeconds = 15.0

    static func threshold(loudness: Double) -> Double {
        loudness + 2
    }
}
