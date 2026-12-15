import Foundation

/// A track's analysis as the server serves it (`music_core::analysis::Analysis`), the parts
/// the player draws: the Analysis page's timeline and curves, and the seek bar's marks. The
/// figures come worded from the core (`TrackAnalysisFound.facts`). Every value is estimated
/// from the audio.
struct TrackAnalysis: Decodable, Equatable, Sendable {
    let duration: Double
    let tempo: Tempo?
    let chords: [Chord]
    let sections: [Section]
    let novelty: Curve
    let energy: Curve
    let spectrogram: Spectrogram
    let vocals: Vocals?
    let summary: Summary

    struct Tempo: Decodable, Equatable, Sendable {
        let bpm: Double
        let beats: [Double]
        /// The first beat of each bar.
        let downbeats: [Double]
    }

    struct Chord: Decodable, Equatable, Sendable {
        let start, end: Double
        /// "C", "Am", or "N" where no chord sounds.
        let label: String
    }

    struct Section: Decodable, Equatable, Sendable {
        let start, end: Double
        /// Sections that sound alike share a letter.
        let group: String
        let name: String
    }

    /// One value every `1 / rate` seconds.
    struct Curve: Decodable, Equatable, Sendable {
        let rate: Double
        let values: [Double]
    }

    /// `bands` levels a column, the lowest band first, a column every `1 / rate` seconds;
    /// 0 for the track's quietest and 255 for its loudest.
    struct Spectrogram: Decodable, Equatable, Sendable {
        let bands: Int
        let rate: Double
        /// The lowest and highest frequencies the bands cover, spaced evenly in log frequency.
        let lowHz: Double
        let highHz: Double
        let data: String

        /// How far up the picture a frequency falls, 0 at the bottom; nil outside it.
        func heightFraction(ofHertz hertz: Double) -> Double? {
            guard lowHz > 0, highHz > lowHz, hertz >= lowHz, hertz <= highHz else { return nil }
            return log(hertz / lowHz) / log(highHz / lowHz)
        }

        /// The levels, column after column; nil unless they fill whole columns.
        func cells() -> [UInt8]? {
            guard bands > 0, let bytes = Data(base64Encoded: data), !bytes.isEmpty,
                  bytes.count.isMultiple(of: bands) else { return nil }
            return [UInt8](bytes)
        }
    }

    struct Vocals: Decodable, Equatable, Sendable {
        /// The part of the track with a voice in it, 0 to 1.
        let share: Double
        let spans: [Span]
        let instrumental: Bool
    }

    struct Span: Decodable, Equatable, Sendable {
        let start, end: Double
    }

    struct Summary: Decodable, Equatable, Sendable {
        /// How much each pitch class sounds, C first, the loudest 1.
        let pitchClasses: [Double]
    }

    /// The twelve notes as keys and chords name them, from C.
    static let pitchClasses = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"]

    /// The section playing at `seconds`.
    func section(at seconds: Double) -> Section? {
        sections.first { seconds >= $0.start && seconds < $0.end }
    }
}

/// The timeline's time labels: a step from a set of round ones, the smallest that keeps
/// labels `spacing` points apart at this width.
enum TimelineScale {
    static let steps: [Double] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600]

    static func labelStep(duration: Double, width: Double, spacing: Double = 56) -> Double {
        guard duration > 0, width > 0 else { return steps.last ?? 600 }
        let seconds = duration * spacing / width
        return steps.first { $0 >= seconds } ?? steps.last ?? 600
    }
}

/// The desktop's colours for the analysis, as 0-1 RGB, so both players look alike.
enum AnalysisPalette {
    /// One colour per group of sections that sound alike, by letter.
    static func group(_ letter: String) -> (red: Double, green: Double, blue: Double) {
        let colours: [(Double, Double, Double)] = [
            (0.36, 0.62, 0.98), (0.98, 0.62, 0.28), (0.46, 0.82, 0.52), (0.80, 0.48, 0.92),
            (0.96, 0.82, 0.32), (0.32, 0.82, 0.84), (0.96, 0.46, 0.62), (0.70, 0.70, 0.72),
        ]
        let index = letter.unicodeScalars.first.map { Int($0.value) - 65 } ?? 0
        let colour = colours[max(index, 0) % colours.count]
        return (colour.0, colour.1, colour.2)
    }

    /// The spectrogram's levels as colours, quiet to loud: near black through deep red and
    /// orange to pale yellow. Indexed by level, three bytes each.
    static let heat: [UInt8] = {
        let stops: [(Double, (Double, Double, Double))] = [
            (0.0, (8, 6, 20)), (0.3, (84, 16, 110)), (0.55, (190, 50, 80)),
            (0.8, (250, 140, 40)), (1.0, (252, 245, 180)),
        ]
        var table: [UInt8] = []
        table.reserveCapacity(256 * 3)
        for level in 0..<256 {
            let x = Double(level) / 255
            let i = min(stops.lastIndex { $0.0 <= x } ?? 0, stops.count - 2)
            let (a, ca) = stops[i]
            let (b, cb) = stops[i + 1]
            let t = min(max((x - a) / (b - a), 0), 1)
            for (p, q) in [(ca.0, cb.0), (ca.1, cb.1), (ca.2, cb.2)] {
                table.append(UInt8((p + (q - p) * t).rounded()))
            }
        }
        return table
    }()
}
