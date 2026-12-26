import Foundation

struct SoundEnhancement: Equatable, Sendable {
    enum Part: String, CaseIterable, Identifiable, Sendable {
        case shimmer, room, stage, depth, energy

        var id: String { rawValue }

        var title: String { rawValue.capitalized }

        var about: String {
            switch self {
            case .shimmer: "Air at the top end"
            case .room: "A sense of space around the music"
            case .stage: "Width between the left and the right"
            case .depth: "Weight under the kick drum"
            case .energy: "Quiet passages brought forward"
            }
        }

        var defaultLevel: Double { self == .room ? 0.25 : 0.4 }
    }

    var isOn = false
    private var levels: [Part: Double] = [:]

    init(isOn: Bool = false) {
        self.isOn = isOn
    }

    subscript(part: Part) -> Double {
        get { levels[part] ?? part.defaultLevel }
        set { levels[part] = min(max(newValue, 0), 1) }
    }

    var summary: String {
        guard isOn else { return "off" }
        return "on, " + Part.allCases.map { "\($0.rawValue) \(Int((self[$0] * 100).rounded()))%" }.joined(separator: ", ")
    }
}
