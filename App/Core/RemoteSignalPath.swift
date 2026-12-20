import Foundation

/// The signal path a player sends with its state (`RemoteState.signalPath`), in the engine's
/// words (`music_engine::signal_path::SignalPath`), for the device controlling it to show.
/// Kinds, effects and verdicts stay words here, so a player newer than this app still
/// decodes.
struct RemoteSignalPath: Codable, Equatable, Sendable {
    struct Step: Codable, Equatable, Sendable {
        var kind: String
        var title: String
        var detail: String
        var effect: String
    }

    var verdict: String
    var highResolution: Bool
    var summary: String
    var steps: [Step]
}
