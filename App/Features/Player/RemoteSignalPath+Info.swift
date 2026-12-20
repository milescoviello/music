import Foundation

extension RemoteSignalPath {
    /// This device's path, as it goes out with its state.
    init(_ info: SignalPathInfo) {
        self.init(
            verdict: Self.word(info.verdict),
            highResolution: info.highResolution,
            summary: info.summary,
            steps: info.steps.map { Step(kind: Self.word($0.kind), title: $0.title, detail: $0.detail, effect: Self.word($0.effect)) }
        )
    }

    /// As the light and its sheet show it; nil for a verdict this app doesn't know. A step
    /// of a kind or effect it doesn't know is left out.
    var info: SignalPathInfo? {
        guard let verdict = Self.verdicts.first(where: { Self.word($0) == verdict }) else { return nil }
        let steps = steps.compactMap { step -> SignalStep? in
            guard let kind = Self.kinds.first(where: { Self.word($0) == step.kind }),
                  let effect = Self.effects.first(where: { Self.word($0) == step.effect })
            else { return nil }
            return SignalStep(kind: kind, title: step.title, detail: step.detail, effect: effect)
        }
        return SignalPathInfo(verdict: verdict, highResolution: highResolution, summary: summary, steps: steps)
    }

    private static let verdicts: [SignalVerdict] = [.notPlaying, .bitPerfect, .lossless, .lossySource, .lossy]
    private static let effects: [SignalEffect] = [.keeps, .changes, .lossy]
    private static let kinds: [SignalStepKind] = [
        .source, .delivery, .decoder, .resampler, .speed, .leveling, .equalizer, .limiter, .fade, .volume, .output,
    ]

    private static func word(_ verdict: SignalVerdict) -> String {
        switch verdict {
        case .notPlaying: "notPlaying"
        case .bitPerfect: "bitPerfect"
        case .lossless: "lossless"
        case .lossySource: "lossySource"
        case .lossy: "lossy"
        }
    }

    private static func word(_ effect: SignalEffect) -> String {
        switch effect {
        case .keeps: "keeps"
        case .changes: "changes"
        case .lossy: "lossy"
        }
    }

    private static func word(_ kind: SignalStepKind) -> String {
        switch kind {
        case .source: "source"
        case .delivery: "delivery"
        case .decoder: "decoder"
        case .resampler: "resampler"
        case .speed: "speed"
        case .leveling: "leveling"
        case .equalizer: "equalizer"
        case .limiter: "limiter"
        case .fade: "fade"
        case .volume: "volume"
        case .output: "output"
        }
    }
}
