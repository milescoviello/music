import Foundation

/// What a visualiser asks of the audio, from its program's settings.
///
/// `alpha` is the weight each frame gives the new level against the smoothed one, 0.3
/// unless a program says otherwise.
struct VisualizerData: Sendable, Equatable {
    var frequencyHistory = false
    var frequency = true
    var peaks = false
    var alpha: Float = 0.3

    /// Whether the spectrum is read at all: a program that draws only the track's loudness
    /// (known in advance) needs none.
    var wantsSpectrum: Bool { frequencyHistory || frequency || peaks }
}

/// The 64 bands every visualiser reads, from one FFT's magnitudes (Rust:
/// `music_player::spectrum`).
///
/// The bins up to 8 kHz are spread over the bands on a log scale, each band at least one
/// bin wide. A band's level is its loudest bin, weighted for how loud that pitch sounds
/// (ITU-R 468, at the band's top edge) and lifted 2.5 times, then put on a decibel scale
/// with 61 dB of range below full scale; full scale and above all read as the top. Every
/// program was tuned to these numbers, so they stay as they are.
enum VisualizerSpectrum {
    static let bandCount = 64
    /// 512 samples in, 256 magnitudes out.
    static let fftSize = 512
    static let binCount = fftSize / 2

    private static let topHz = 8000.0
    /// What a band reads at full scale and above: 61/129.
    private static let fullScale: Float = 0.4728682

    /// The band levels for one FFT, each 0 to 61/129, into `output` (one per band).
    static func bands(magnitudes: [Float], sampleRate: Int, into output: inout [Float]) {
        let bins = magnitudes.count
        guard bins > 1, output.count > 1, sampleRate > 0 else {
            for index in output.indices { output[index] = 0 }
            return
        }
        for (band, (start, end)) in edges(bins: bins, sampleRate: sampleRate, count: output.count).enumerated() {
            var loudest: Float = 0
            if start + 1 <= min(end, bins - 1) {
                for magnitude in magnitudes[(start + 1)...min(end, bins - 1)] where magnitude > loudest {
                    loudest = magnitude
                }
            }
            let topHz = Int(Float(end) / Float(bins) * Float(sampleRate) * 0.5)
            output[band] = decibelLevel(loudnessGain(topHz) * loudest * 2.5)
        }
    }

    /// Each band's bins: after `start`, up to and including `end`. A band ends at bin
    /// 2^(band × log2(usable) / (bands − 1)), where `usable` is the bins up to 8 kHz, and
    /// starts where the one before ended.
    private static func edges(bins: Int, sampleRate: Int, count: Int) -> [(Int, Int)] {
        let halfRate = Double(sampleRate) * 0.5
        let usable = Int(Double(bins) / (halfRate / topHz))
        let exponent = log2(Double(usable))
        var edges: [(Int, Int)] = []
        var start = 0
        for band in 0..<count {
            var end = Int(pow(2, Double(band) * exponent / Double(count - 1)))
            if end >= usable { end = usable - 1 }
            if end <= start { end = start + 1 }
            edges.append((start, end))
            start = end
        }
        return edges
    }

    /// A weighted peak as the bands show it: decibels from 35 below 96, over 86, over 1.5.
    private static func decibelLevel(_ value: Float) -> Float {
        guard value < 1 else { return fullScale }
        let decibels = (log10f(value) * 20 + 96) - 35
        return decibels > 0 ? decibels / 86 / 1.5 : 0
    }

    /// ITU-R 468's weighting curve as a linear gain, 1 at 1 kHz (with the standard's
    /// +18.2 dB): it lifts the presence region, +12 dB around 6 kHz, so treble moves the
    /// bars more than a flat spectrum would.
    static func loudnessGain(_ frequency: Int) -> Float {
        let f = Double(frequency)
        let f2 = Double(Float(frequency) * Float(frequency))
        let f4 = f2 * f2
        // Term by term: as one expression this is too much for the type checker.
        let a: Double = -4.737338981378384e-24 * f4 * f2
        let b: Double = 2.043828333606125e-15 * f4
        let c: Double = 1.363894795463638e-07 * f2
        let real = Float(a + b - c + 1)
        let d: Double = 5.559488023498642e-04 * f
        let e: Double = 1.306612257412824e-19 * f4 * f
        let g: Double = f2 * 2.118150887518656e-11 * f
        let imaginary = Float(d + (e - g))
        let magnitude = Double((real * real + imaginary * imaginary).squareRoot())
        guard magnitude > 0 else { return 0 }
        return Float(f * 1.0130572010774149e-03 / magnitude)
    }
}

/// The frame-by-frame state behind the textures (Rust: `music_player::viz::HostState`):
/// each band's level (`followLevel`), its smoothed value (level × alpha + smoothed ×
/// (1 − alpha), the frequency texture's first row, what every program reads), its peak
/// (`followPeak`, the second row, for programs that ask), and for programs that want
/// history a ring of 32 smoothed rows, one written every second frame. Tuned per 60 Hz
/// frame; the renderer runs at 60.
struct VisualizerHostState: Sendable {
    static let bands = VisualizerSpectrum.bandCount
    static let historyRows = 32

    /// Frames a fall lasts after a new high, for the levels and the peaks alike.
    private static let fallFrames = 100
    private static let peakGravity: Float = 0.0001

    private var levels = [Float](repeating: 0, count: bands)
    private var levelFalls = [Int](repeating: 0, count: bands)
    private var peakFalls = [Int](repeating: 0, count: bands)

    /// 64 smoothed levels then 64 peaks: the frequency texture's two rows, as they are.
    private(set) var frequencyTexels = [Float](repeating: 0, count: bands * 2)
    /// 32 rows of 64, the ring the history programs walk back through.
    private(set) var historyTexels = [Float](repeating: 0, count: bands * historyRows)
    /// The row written last, or -1 before the first.
    private(set) var historyIndex = -1
    /// Frames since history began, -1 before the first: a row is written on the even ones.
    private var historyFrames = -1

    init() {}

    /// A program chosen: one without history starts its ring afresh; one with history but
    /// no live spectrum starts its levels afresh. Smoothed values and peaks carry over.
    mutating func select(_ data: VisualizerData) {
        if !data.frequencyHistory {
            historyTexels = [Float](repeating: 0, count: Self.bands * Self.historyRows)
            historyIndex = -1
            historyFrames = -1
        } else if !data.frequency {
            levels = [Float](repeating: 0, count: Self.bands)
            levelFalls = [Int](repeating: 0, count: Self.bands)
        }
    }

    /// One frame, given this frame's band levels (`bands` of them).
    mutating func tick(bands: [Float], data: VisualizerData) {
        guard data.wantsSpectrum, bands.count == Self.bands else { return }
        for index in 0..<Self.bands {
            Self.followLevel(&levels[index], &levelFalls[index], bands[index])
        }
        let alpha = data.alpha
        for index in 0..<Self.bands {
            frequencyTexels[index] = Float(
                Double(levels[index] * alpha) + Double(frequencyTexels[index]) * (1 - Double(alpha))
            )
        }
        if data.peaks {
            for index in 0..<Self.bands {
                Self.followPeak(&frequencyTexels[Self.bands + index], &peakFalls[index], frequencyTexels[index])
            }
        }
        if data.frequencyHistory {
            historyFrames += 1
            if historyFrames & 1 == 0 {
                historyIndex = (historyIndex + 1) % Self.historyRows
                let row = historyIndex * Self.bands
                historyTexels.replaceSubrange(row..<row + Self.bands, with: frequencyTexels[0..<Self.bands])
            }
        }
    }

    /// A level after this frame's `value`: a new high is taken at once and starts a fall;
    /// while it lasts, the level drops `t² × 0.4` below where it was (`t` frames into the
    /// fall) but never below the music. When the fall has run its frames the level stays
    /// until the music passes it.
    private static func followLevel(_ level: inout Float, _ framesLeft: inout Int, _ value: Float) {
        if level < value {
            level = value
            framesLeft = fallFrames
        } else if framesLeft > 0 {
            let t = Float(fallFrames - framesLeft)
            level = max(value, level - t * t * 0.4)
            framesLeft -= 1
        }
    }

    /// A peak over the smoothed level, as `followLevel` but far slower (`t² × 0.00005`),
    /// the drop worked in double precision.
    private static func followPeak(_ peak: inout Float, _ framesLeft: inout Int, _ smoothed: Float) {
        if peak < smoothed {
            peak = smoothed
            framesLeft = fallFrames
        } else if framesLeft > 0 {
            let t = Double(fallFrames - framesLeft)
            let dropped = Float(Double(peak) - Double(peakGravity) * 0.5 * t * t)
            peak = max(smoothed, dropped)
            framesLeft -= 1
        }
    }
}

/// The palette and loudness change after a track change: 60 frames from the previous
/// track's row to the new one (the programs ease it). 1 when settled on the new row.
struct VisualizerCrossfade: Sendable {
    private static let frames = 60
    /// The frame of the change running, 0 to 60; nil when settled.
    private var frame: Int?

    var value: Float { frame.map { Float($0) / Float(Self.frames) } ?? 1 }

    /// Starts a change; one already running carries on, and reaches the newest row anyway.
    mutating func start() {
        if frame == nil { frame = 0 }
    }

    mutating func advance() {
        guard let frame else { return }
        self.frame = frame < Self.frames ? frame + 1 : nil
    }
}

/// The track's loudness over its length, for the programs that draw the whole track.
enum VisualizerLoudness {
    static let texels = 128

    /// Loudness readings (LUFS-like) to 128 texels, 0 to about 0.82: below −35 is silence;
    /// above, `x = (reading + 35) × 2.857143` gives `x² / 100 × 1.5`, so the loud end
    /// stretches. The loudest becomes 40.90909, fewer readings than texels are spread over
    /// them, and each texel is a fiftieth.
    static func texels(from readings: [Float]) -> [Float] {
        guard !readings.isEmpty else { return [] }
        var shaped = readings.map(stretched)
        if let loudest = shaped.max(), loudest != 0 {
            let scale = 40.909088134765625 / loudest
            for index in shaped.indices { shaped[index] *= scale }
        }
        if shaped.count < texels {
            shaped = interpolate(shaped, count: texels)
        }
        var out = [Float](repeating: 0, count: Self.texels)
        for index in 0..<min(shaped.count, Self.texels) {
            out[index] = shaped[index] / 50
        }
        return out
    }

    private static func stretched(_ reading: Float) -> Float {
        guard reading >= -35 else { return 0 }
        let x = (reading + 35) * 2.857142925262451
        let value = x * (x / 100) * 1.5
        return value.isNaN ? 0 : value
    }

    /// `values` spread evenly over `count`, both ends kept exactly, each in between on the
    /// line between its two nearest values. Fewer than two values give zeros.
    static func interpolate(_ values: [Float], count: Int) -> [Float] {
        var output = [Float](repeating: 0, count: count)
        guard values.count > 1, count > 0 else { return output }
        let last = count - 1
        output[0] = values[0]
        if last > 1 {
            let step = Float(values.count - 1) / Float(last)
            for index in 1..<last {
                let position = Float(index) * step
                let below = position.rounded(.down)
                let above = position.rounded(.up)
                output[index] = (position - below) * (values[Int(above)] - values[Int(below)]) + values[Int(below)]
            }
        }
        if last > 0 { output[last] = values[values.count - 1] }
        return output
    }
}
