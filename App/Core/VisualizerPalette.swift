import Foundation

/// The 32 colours the visualisers draw with, taken from the cover.
///
/// Each corner of the cover, two fifths of it on a side, gives the five colours it has most
/// of, leaving out near black, near white and colours too like one already found. From each
/// corner's five one is chosen: a colourful one before a grey one, and one whose hue is well
/// away from the previous corner's. The four are set to a low lightness, so they glow on a
/// dark screen rather than glare, and spread over 32 steps, the last corner first.
///
/// The desktop works the same numbers in the same order
/// (`rust/crates/music-player/src/palette.rs`), so a cover gets the same colours on both, to
/// the bit. That is why single and double precision are mixed where they are below.
enum VisualizerPalette {
    static let size = 32

    /// A colour, 0 to 255 per channel, unrounded until the last step.
    struct RGB: Sendable, Equatable {
        var r: Double
        var g: Double
        var b: Double

        init(_ r: Double, _ g: Double, _ b: Double) {
            self.r = r
            self.g = g
            self.b = b
        }

        var rounded: RGB { RGB(r.rounded(), g.rounded(), b.rounded()) }
    }

    /// Hue in degrees, saturation and lightness in percent, unrounded.
    struct HSL: Sendable, Equatable {
        var h: Double
        var s: Double
        var l: Double

        init(h: Double, s: Double, l: Double) {
            self.h = h
            self.s = s
            self.l = l
        }

        init(_ colour: RGB) {
            let (r, g, b) = (colour.r / 255, colour.g / 255, colour.b / 255)
            let high = max(r, g, b)
            let low = min(r, g, b)
            let lightness = (low + high) / 2
            guard high != low else {
                self.init(h: 0, s: 0, l: lightness * 100)
                return
            }
            let spread = high - low
            let sector: Double
            if r == high {
                sector = (g - b) / spread
            } else if g == high {
                sector = 2 + (b - r) / spread
            } else {
                sector = 4 + (r - g) / spread
            }
            var h = min(sector * 60, 360)
            if h < 0 { h += 360 }
            let s = lightness <= 0.5 ? spread / (high + low) : spread / (2 - high - low)
            self.init(h: h, s: s * 100, l: lightness * 100)
        }

        var rgb: RGB {
            let (h, s, l) = (self.h / 360, self.s / 100, self.l / 100)
            if s == 0 { return RGB(l * 255, l * 255, l * 255) }
            let high = l < 0.5 ? l * (1 + s) : l + s - l * s
            let low = 2 * l - high
            func channel(_ start: Double) -> Double {
                var at = start
                if at < 0 { at += 1 }
                if at > 1 { at -= 1 }
                let level: Double
                if 6 * at < 1 {
                    level = low + (high - low) * 6 * at
                } else if 2 * at < 1 {
                    level = high
                } else if 3 * at < 2 {
                    level = low + (high - low) * (2.0 / 3.0 - at) * 6
                } else {
                    level = low
                }
                return level * 255
            }
            return RGB(channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0))
        }

        func withLightness(_ value: Double) -> HSL {
            HSL(h: h, s: s, l: min(max(value, 0), 100))
        }
    }

    /// The visualiser's colours from a corner list (`cornerColours`): one chosen per corner,
    /// last corner first, spread over `size`.
    static func gradient(fromCornerColours colours: [RGB]) -> [RGB] {
        spread(Array(chooseFour(colours).reversed()))
    }

    // MARK: - Choosing one colour per corner

    private static let perCorner = 5
    private static let cornerCount = 4

    /// What a missing corner colour counts as.
    private static let pad = RGB(221, 221, 221)

    /// One of five for each corner of `colours`, five per corner in corner order (missing
    /// ones count as light grey), each at 30 % lightness if it is strongly saturated and
    /// 33 % if not, whole numbers per channel.
    static func chooseFour(_ colours: [RGB]) -> [RGB] {
        let wanted = perCorner * cornerCount
        let padded = colours.count < wanted ? colours + Array(repeating: pad, count: wanted - colours.count) : colours
        let rated = padded.prefix(wanted).map(Rated.init)
        var previous: Rated?
        var four: [HSL] = stride(from: 0, to: wanted, by: perCorner).map { start in
            let chosen = choose(Array(rated[start..<start + perCorner]), after: previous)
            previous = chosen
            let hsl = HSL(chosen.colour)
            return hsl.withLightness(hsl.s > 80 ? 30 : 33)
        }
        for (first, second) in [(0, 1), (2, 3)] where difference(four[first].rgb, four[second].rgb) < 15 {
            pushApart(&four, first, second)
        }
        return four.map { $0.rgb.rounded }
    }

    /// A colour with what choosing goes by: its brightest channel and how far its dimmest
    /// falls short of that (HSV's value and saturation), both in percent, and its hue.
    private struct Rated {
        let colour: RGB
        let brightness: Double
        let colourfulness: Double
        let hue: Double

        init(_ colour: RGB) {
            self.colour = colour
            let high = max(colour.r, colour.g, colour.b) / 255
            let low = min(colour.r, colour.g, colour.b) / 255
            brightness = high * 100
            colourfulness = high > 0 ? (high - low) / high * 100 : 0
            hue = HSL(colour).h
        }

        func hue(from other: Rated) -> Double {
            let apart = abs(other.hue - hue)
            return min(apart, 360 - apart)
        }
    }

    /// Which of a corner's five a round looks at.
    private enum Among {
        case all, firstTwo, second, allButFirst
    }

    /// One round of choosing: the colours it looks at and the colourfulness and brightness
    /// they need, inclusive, in percent.
    private struct Round {
        let among: Among
        let colourfulness: ClosedRange<Double>
        let brightness: ClosedRange<Double>

        func candidates(_ corner: [Rated]) -> ArraySlice<Rated> {
            switch among {
            case .all: corner[...]
            case .firstTwo: corner[..<2]
            case .second: corner[1..<2]
            case .allButFirst: corner[1...]
            }
        }

        func passes(_ colour: Rated) -> Bool {
            colourfulness.contains(colour.colourfulness) && brightness.contains(colour.brightness)
        }
    }

    /// Colourful first, then the corner's first two if mildly coloured, then muted but
    /// light, then colourful again among all but the first, and at last anything not extreme.
    private static let rounds = [
        Round(among: .all, colourfulness: 15...100, brightness: 20...99),
        Round(among: .firstTwo, colourfulness: 2...40, brightness: 30...95),
        Round(among: .second, colourfulness: 2...40, brightness: 60...95),
        Round(among: .allButFirst, colourfulness: 30...100, brightness: 25...100),
        Round(among: .allButFirst, colourfulness: 15...100, brightness: 25...100),
        Round(among: .all, colourfulness: 5...90, brightness: 5...90),
    ]

    /// The first round that any colour passes decides: of those that pass, the first more
    /// than 20° of hue from the previous corner's choice, or failing that the furthest. With
    /// no previous choice, the first that passes. No round passed: the corner's first colour.
    private static func choose(_ corner: [Rated], after previous: Rated?) -> Rated {
        for round in rounds {
            let passing = round.candidates(corner).filter(round.passes)
            guard let first = passing.first else { continue }
            guard let previous else { return first }
            return furthestInHue(passing, from: previous)
        }
        return corner[0]
    }

    private static func furthestInHue(_ passing: [Rated], from previous: Rated) -> Rated {
        var furthest = passing[0]
        var most = -1.0
        for candidate in passing {
            let apart = candidate.hue(from: previous)
            if apart > 20 { return candidate }
            if apart > most {
                most = apart
                furthest = candidate
            }
        }
        return furthest
    }

    /// The mean difference of the channels, in percent.
    private static func difference(_ a: RGB, _ b: RGB) -> Double {
        (abs(a.r - b.r) / 255 + abs(a.g - b.g) / 255 + abs(a.b - b.b) / 255) / 3 * 100
    }

    /// Ten points of lightness more for the lighter of the two and ten less for the other
    /// (the first counts as the darker when they are level).
    private static func pushApart(_ colours: inout [HSL], _ first: Int, _ second: Int) {
        let (lighter, darker) = colours[first].l > colours[second].l ? (first, second) : (second, first)
        colours[lighter] = colours[lighter].withLightness(colours[lighter].l + 10)
        colours[darker] = colours[darker].withLightness(colours[darker].l - 10)
    }

    /// `stops` evenly over `size` colours, both ends exact: each channel worked in single
    /// precision between its two nearest stops, then cut to a whole number.
    private static func spread(_ stops: [RGB]) -> [RGB] {
        func channel(_ of: (RGB) -> Double) -> [Double] {
            let at = stops.map { Float(of($0) / 255) }
            let last = size - 1
            let step = Float(at.count - 1) / Float(last)
            return (0..<size).map { index in
                let level: Float
                if index == 0 {
                    level = at[0]
                } else if index == last {
                    level = at[at.count - 1]
                } else {
                    let position = Float(index) * step
                    let below = position.rounded(.down)
                    let above = position.rounded(.up)
                    level = (position - below) * (at[Int(above)] - at[Int(below)]) + at[Int(below)]
                }
                return Double(Int(Double(level) * 255))
            }
        }
        let (reds, greens, blues) = (channel(\.r), channel(\.g), channel(\.b))
        return (0..<size).map { RGB(reds[$0], greens[$0], blues[$0]) }
    }

    // MARK: - The corners' colours

    /// Cells per channel of the colour histogram.
    private static let steps = 30

    /// Five colours from each corner of the cover, clockwise from the top left: the corner's
    /// commonest colours that are not near black or white, none too like one before it,
    /// repeating its first if it has fewer than five. A corner with none but near black or
    /// white gives its commonest colours as they are. `pixels` is 8-bit RGBA, rows top first;
    /// empty if there are fewer than `width` × `height` of them.
    static func cornerColours(pixels: [UInt8], width: Int, height: Int) -> [RGB] {
        guard width > 0, height > 0, pixels.count >= width * height * 4 else { return [] }
        var colours: [RGB] = []
        for corner in corners(width: width, height: height) {
            let histogram = Histogram(pixels: pixels, width: width, corner: corner)
            var found = histogram.commonest(filtered: true)
            if found.isEmpty { found = histogram.commonest(filtered: false) }
            guard let first = found.first else { continue }
            colours += (0..<perCorner).map { $0 < found.count ? found[$0] : first }
        }
        return colours
    }

    private struct Corner {
        let x: Range<Int>
        let y: Range<Int>
    }

    private static func corners(width: Int, height: Int) -> [Corner] {
        let (w, h) = (Float(width), Float(height))
        let (left, top) = (Int(w * 0.4), Int(h * 0.4))
        let (right, bottom) = (Int(w - 0.4 * w), Int(h - 0.4 * h))
        return [
            Corner(x: 0..<left, y: 0..<top),
            Corner(x: right..<width, y: 0..<top),
            Corner(x: right..<width, y: bottom..<height),
            Corner(x: 0..<left, y: bottom..<height),
        ]
    }

    /// A cluster of a corner's pixels: how many, and their mean colour, 0 to 1 per channel.
    private struct Peak {
        let count: Int
        let colour: (Double, Double, Double)

        func distance(to other: (Double, Double, Double)) -> Double {
            let (dr, dg, db) = (colour.0 - other.0, colour.1 - other.1, colour.2 - other.2)
            return (dr * dr + dg * dg + db * db).squareRoot()
        }
    }

    /// A corner's pixels counted into `steps`³ cells of colour, with each cell's channel sums.
    private struct Histogram {
        private var counts = [Int](repeating: 0, count: steps * steps * steps)
        private var sums = [(Double, Double, Double)](repeating: (0, 0, 0), count: steps * steps * steps)

        private static func cell(_ r: Int, _ g: Int, _ b: Int) -> Int {
            r + g * steps + b * steps * steps
        }

        init(pixels: [UInt8], width: Int, corner: Corner) {
            let scale = Double(steps - 1)
            for y in corner.y {
                for x in corner.x {
                    let at = (y * width + x) * 4
                    let (r, g, b) = (Double(pixels[at]) / 255, Double(pixels[at + 1]) / 255, Double(pixels[at + 2]) / 255)
                    let index = Self.cell(Int(r * scale), Int(g * scale), Int(b * scale))
                    counts[index] += 1
                    sums[index].0 += r
                    sums[index].1 += g
                    sums[index].2 += b
                }
            }
        }

        /// Up to five of the corner's commonest colours, as whole bytes. `filtered` leaves
        /// out near black and near white and thins out colours too alike.
        func commonest(filtered: Bool) -> [RGB] {
            var peaks = peaks()
            if filtered {
                peaks = thinned(peaks.filter { $0.distance(to: (0, 0, 0)) >= 0.25 && $0.distance(to: (1, 1, 1)) >= 0.25 })
            }
            // Through single precision, as the colours were kept: 200/255 times 255
            // truncates to 199 in double precision and to 200 through single.
            func byte(_ value: Double) -> Double { Double(Int(Double(Float(value)) * 255)) }
            return peaks.prefix(perCorner).map { RGB(byte($0.colour.0), byte($0.colour.1), byte($0.colour.2)) }
        }

        /// The cells no neighbour outnumbers, commonest first; equal counts in the order
        /// red, then green, then blue, each from dark to light.
        private func peaks() -> [Peak] {
            var peaks: [Peak] = []
            for r in 0..<steps {
                for g in 0..<steps {
                    for b in 0..<steps {
                        let index = Self.cell(r, g, b)
                        let count = counts[index]
                        guard count > 0, !outnumbered(r, g, b, count) else { continue }
                        let total = Double(count)
                        let sum = sums[index]
                        peaks.append(Peak(count: count, colour: (sum.0 / total, sum.1 / total, sum.2 / total)))
                    }
                }
            }
            return peaks.enumerated()
                .sorted { $0.element.count != $1.element.count ? $0.element.count > $1.element.count : $0.offset < $1.offset }
                .map(\.element)
        }

        private func outnumbered(_ r: Int, _ g: Int, _ b: Int, _ count: Int) -> Bool {
            func near(_ at: Int) -> ClosedRange<Int> { max(at - 1, 0)...min(at + 1, steps - 1) }
            return near(r).contains { nr in
                near(g).contains { ng in near(b).contains { nb in counts[Self.cell(nr, ng, nb)] > count } }
            }
        }
    }

    /// More than five peaks: dropped, at a distance that grows by 0.05 a round from 0.1, are
    /// those too near any peak before them, for as long as more than five would be left.
    private static func thinned(_ peaks: [Peak]) -> [Peak] {
        guard peaks.count > perCorner else { return peaks }
        var kept = peaks
        var distance = Float(0.1)
        for _ in 0..<10 {
            let apart = apart(kept, distance: Double(distance))
            if apart.count <= perCorner { break }
            kept = apart
            distance = Float(Double(distance) + 0.05)
        }
        return kept
    }

    /// The peaks no earlier peak, kept or not, is within `distance` of.
    private static func apart(_ peaks: [Peak], distance: Double) -> [Peak] {
        peaks.enumerated()
            .filter { index, peak in peaks[..<index].allSatisfy { peak.distance(to: $0.colour) >= distance } }
            .map(\.element)
    }
}
