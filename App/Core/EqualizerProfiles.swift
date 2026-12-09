import Foundation

/// Where the sound is going, as the platform reports it: a pair of headphones, the phone's
/// speaker, a car, a desktop's sound card. `id` is what the platform keeps for it (a
/// Bluetooth port's UID, a sound server's sink name), `name` what it is called.
struct OutputDevice: Equatable, Sendable {
    let id: String
    let name: String
}

/// What the equaliser is set to: one output's own, while it is the one playing.
struct EqualizerCurve: Codable, Equatable, Sendable {
    var isOn: Bool
    var bands: [Float]
    var preamp: Float
    var presetName: String

    static let off = EqualizerCurve(
        isOn: false, bands: Array(repeating: 0, count: Equalizer.bandCount), preamp: 0, presetName: "Flat"
    )
}

/// Each output's own equaliser, switched to as the sound moves (asked for 12-01): a curve
/// made for one pair of headphones stacked on another's own bass made them boom.
///
/// The first output met keeps what was set before there were profiles, so a curve made for
/// the headphones in use stays with them; every other output starts with the equaliser off,
/// and from then on each keeps whatever is set while it plays.
struct EqualizerProfiles: Codable, Equatable, Sendable {
    struct Entry: Codable, Equatable, Sendable {
        var name: String
        var curve: EqualizerCurve
    }

    private(set) var entries: [String: Entry] = [:]

    /// Leaving `old` with `current` set, for `new`: `current` is kept as `old`'s, and what
    /// `new` plays with comes back, with whether `new` was met for the first time.
    mutating func switching(from old: OutputDevice?, current: EqualizerCurve, to new: OutputDevice)
        -> (curve: EqualizerCurve, isNew: Bool) {
        if let old { entries[old.id] = Entry(name: old.name, curve: current) }
        if var known = entries[new.id], known.curve.bands.count == Equalizer.bandCount {
            known.name = new.name
            entries[new.id] = known
            return (known.curve, false)
        }
        let curve = entries.isEmpty ? current : .off
        entries[new.id] = Entry(name: new.name, curve: curve)
        return (curve, true)
    }

    mutating func remember(_ curve: EqualizerCurve, for device: OutputDevice) {
        entries[device.id] = Entry(name: device.name, curve: curve)
    }

    /// Every output with a curve of its own, by name.
    var all: [Entry] {
        entries.values.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }
}

/// A curve from text, pasted or from a file: AutoEQ's downloads (FixedBandEQ, ParametricEQ,
/// GraphicEQ), Equalizer APO's filter lines, or just ten numbers, one per band.
///
/// A ten-band curve on these bands is taken as it is. Anything else (a parametric curve's
/// shelves and bells at their own frequencies, a GraphicEQ's hundred points) is the shape to
/// match: the ten bands are set so the EQ's own response passes through it at each band.
enum EqualizerImport {
    struct Curve: Equatable, Sendable {
        var bands: [Float]
        var preamp: Float?
        /// Which kind of text it was, for the log.
        var format: String
    }

    static func parse(_ text: String) -> Curve? {
        var preamp: Float?
        var filters: [Filter] = []
        var graphic: [(Double, Double)] = []
        var rest: [String] = []

        for raw in text.components(separatedBy: .newlines) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            let lower = line.lowercased()
            if lower.hasPrefix("preamp") {
                preamp = numbers(in: line).first.map(Float.init)
            } else if lower.hasPrefix("graphiceq") {
                let points = line.drop { $0 != ":" }.dropFirst()
                for pair in points.split(separator: ";") {
                    let values = numbers(in: String(pair))
                    if values.count >= 2 { graphic.append((values[0], values[1])) }
                }
            } else if lower.hasPrefix("filter") {
                if let filter = Filter(line) { filters.append(filter) }
            } else {
                rest.append(line)
            }
        }

        if !filters.isEmpty {
            if let bands = tenBands(filters) {
                return Curve(bands: bands, preamp: preamp, format: "ten-band filters")
            }
            let bands = fit { frequency in filters.reduce(0) { $0 + $1.response(at: frequency) } }
            return Curve(bands: bands, preamp: preamp, format: "parametric (\(filters.count) filters)")
        }
        if graphic.count >= 2 {
            let points = graphic.sorted { $0.0 < $1.0 }
            return Curve(bands: fit { interpolate(points, at: $0) }, preamp: preamp, format: "GraphicEQ (\(points.count) points)")
        }
        // Ten numbers and nothing else: one per band, low to high.
        let plain = numbers(in: rest.joined(separator: " "))
        if plain.count == Equalizer.bandCount {
            return Curve(bands: plain.map { clamp(Float($0)) }, preamp: preamp, format: "ten numbers")
        }
        return nil
    }

    /// The curve as AutoEQ's FixedBandEQ text, which `parse` reads back as it is, and which
    /// Equalizer APO and other apps read too.
    static func text(bands: [Float], preamp: Float) -> String {
        var lines = [String(format: "Preamp: %.1f dB", preamp)]
        for (index, gain) in bands.enumerated() where index < Equalizer.frequencies.count {
            lines.append(String(format: "Filter %d: ON PK Fc %d Hz Gain %.1f dB Q 1.41",
                                index + 1, Int(Equalizer.frequencies[index]), gain))
        }
        return lines.joined(separator: "\n") + "\n"
    }

    /// "Apple AirPods Max FixedBandEQ.txt" is "Apple AirPods Max".
    static func name(fromFile file: String) -> String {
        var name = URL(fileURLWithPath: file).deletingPathExtension().lastPathComponent
        for suffix in [" FixedBandEQ", " ParametricEQ", " GraphicEQ"] where name.hasSuffix(suffix) {
            name.removeLast(suffix.count)
        }
        return name.trimmingCharacters(in: .whitespaces)
    }

    // MARK: - Reading

    /// One `Filter 1: ON PK Fc 105 Hz Gain 6.2 dB Q 0.70` line. A filter switched off, or of a
    /// kind that is not a bell or a shelf, is not one.
    private struct Filter {
        enum Kind { case bell, lowShelf, highShelf }

        let kind: Kind
        let frequency: Double
        let gain: Double
        let q: Double

        init?(_ line: String) {
            let tokens = line.split(whereSeparator: \.isWhitespace).map(String.init)
            guard let on = tokens.firstIndex(where: { $0.uppercased() == "ON" }), on + 1 < tokens.count else { return nil }
            switch tokens[on + 1].uppercased() {
            case "PK", "PEQ": kind = .bell
            case "LSC", "LS", "LSQ": kind = .lowShelf
            case "HSC", "HS", "HSQ": kind = .highShelf
            default: return nil
            }
            func value(after key: String) -> Double? {
                guard let index = tokens.firstIndex(where: { $0.lowercased() == key }), index + 1 < tokens.count else { return nil }
                return Double(tokens[index + 1])
            }
            guard let frequency = value(after: "fc"), frequency > 0, let gain = value(after: "gain") else { return nil }
            self.frequency = frequency
            self.gain = gain
            // A shelf with no Q given is Equalizer APO's default slope, near enough 0.71.
            q = value(after: "q").flatMap { $0 > 0 ? $0 : nil } ?? (kind == .bell ? 1.41 : 0.71)
        }

        func response(at frequency: Double) -> Double {
            let rate = EqualizerImport.sampleRate
            switch kind {
            case .bell:
                // Q to bandwidth in octaves, the way the cookbook relates them.
                let octaves = 2 / log(2) * asinh(1 / (2 * q))
                return Biquad.peaking(frequency: self.frequency, gain: gain, octaves: octaves, sampleRate: rate)
                    .response(at: frequency, sampleRate: rate)
            case .lowShelf:
                return Biquad.lowShelf(frequency: self.frequency, gain: gain, q: q, sampleRate: rate)
                    .response(at: frequency, sampleRate: rate)
            case .highShelf:
                return Biquad.highShelf(frequency: self.frequency, gain: gain, q: q, sampleRate: rate)
                    .response(at: frequency, sampleRate: rate)
            }
        }
    }

    private static let sampleRate = 48_000.0

    /// The filters as they are, when they are bells on these ten bands: AutoEQ's
    /// FixedBandEQ, or this app's own export.
    private static func tenBands(_ filters: [Filter]) -> [Float]? {
        var bands = [Float](repeating: 0, count: Equalizer.bandCount)
        var used = Set<Int>()
        for filter in filters {
            guard filter.kind == .bell, (1.2...1.7).contains(filter.q),
                  let index = Equalizer.frequencies.firstIndex(where: { abs($0 - filter.frequency) / $0 < 0.1 }),
                  used.insert(index).inserted
            else { return nil }
            bands[index] = clamp(Float(filter.gain))
        }
        return bands
    }

    /// The ten gains whose combined response meets `target` at each band's centre. The bells
    /// overlap, so a band's own gain is not the curve's height there; a few rounds of
    /// correcting each by what is still missing settles it.
    static func fit(_ target: (Double) -> Double) -> [Float] {
        let centres = Equalizer.frequencies
        let goal = centres.map(target)
        var gains = goal
        for _ in 0..<60 {
            let response = centres.map { frequency in
                zip(centres, gains).reduce(0.0) { sum, band in
                    sum + Biquad.peaking(frequency: band.0, gain: band.1, octaves: Equalizer.bandwidthOctaves, sampleRate: sampleRate)
                        .response(at: frequency, sampleRate: sampleRate)
                }
            }
            for index in gains.indices {
                gains[index] = min(max(gains[index] + goal[index] - response[index], -24), 24)
            }
        }
        return gains.map { clamp(Float(($0 * 10).rounded() / 10)) }
    }

    /// Linear on a log-frequency axis, held flat past either end.
    private static func interpolate(_ points: [(Double, Double)], at frequency: Double) -> Double {
        guard let first = points.first, let last = points.last else { return 0 }
        if frequency <= first.0 { return first.1 }
        if frequency >= last.0 { return last.1 }
        let upper = points.firstIndex { $0.0 >= frequency } ?? points.count - 1
        let (f0, g0) = points[upper - 1]
        let (f1, g1) = points[upper]
        let t = (log(frequency) - log(f0)) / (log(f1) - log(f0))
        return g0 + (g1 - g0) * t
    }

    private static func numbers(in text: String) -> [Double] {
        text.split { !($0.isNumber || $0 == "." || $0 == "-" || $0 == "+") }.compactMap { Double($0) }
    }

    private static func clamp(_ gain: Float) -> Float {
        min(max(gain, Equalizer.gainRange.lowerBound), Equalizer.gainRange.upperBound)
    }
}
