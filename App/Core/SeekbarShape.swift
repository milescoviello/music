import Foundation

/// The seek bar's shape: a track's loudness over its length as bar heights in points (Rust:
/// `music_core::seekbar_shape`).
///
/// Readings at or below −35 count as silence. Above, each is put on a 0 to 100 scale and
/// squared for contrast (× 1.5 / 100); the loudest is set to 90/2.2, everything is curved by
/// a 1.2 power over 2.4, and the result is scaled so the loudest bar is `maximumHeight`
/// tall. A reading that comes out infinite or not a number stands at 3.
enum SeekbarShape {
    static let floor: Float = -35
    static let maximumHeight: Float = 35

    /// Bar heights for loudness readings (LUFS), one each.
    static func heights(fromLevels levels: [Float]) -> [Float] {
        let contrasted = levels.map(contrasted)
        let scaled: [Float]
        if let top = contrasted.max(), top != 0 {
            scaled = contrasted.map { $0 * (90 / 2.2) / top }
        } else {
            scaled = contrasted
        }
        let curved = scaled.map { pow($0, 1.2) / 2.4 }
        guard let peak = curved.max(), peak != 0 else { return curved.map { _ in 0 } }
        return curved.map { $0 * (maximumHeight / peak) }
    }

    private static func contrasted(_ level: Float) -> Float {
        var value = (max(level, floor) - floor) * (100 / -floor)
        value *= value / 100 * 1.5
        return value.isFinite ? value : 3
    }

    /// `values` spread over `count` points, each on the line between its two nearest
    /// values, so the bar has the same detail whatever the readings had. One value fills
    /// them all.
    static func interpolate(_ values: [Float], to count: Int) -> [Float] {
        guard count > 0, !values.isEmpty else { return [] }
        guard values.count > 1, count > 1 else { return Array(repeating: values[0], count: count) }
        let span = Float(values.count - 1)
        return (0..<count).map { index in
            let position = Float(index) * span / Float(count - 1)
            let below = Int(position)
            let above = min(below + 1, values.count - 1)
            return values[below] + (values[above] - values[below]) * (position - Float(below))
        }
    }
}
