import CoreGraphics
import Foundation
import Observation

/// The playing track's analysis for the player: the engine's (`trackAnalysis`), which the
/// desktop shows too, asked of the server once per track and kept on disk for when it
/// cannot be reached. The engine says when an answer arrives; the document is decoded off
/// the main actor, once per answer.
@MainActor
@Observable
final class TrackAnalysisStore {
    enum State: Equatable {
        case reading
        case found(Found)
        /// The server has not analysed the track yet.
        case notYet
        /// The server could not be reached and no copy is kept.
        case unreachable
        /// The document came but would not decode here.
        case unreadable
    }

    struct Found: Equatable {
        let analysis: TrackAnalysis
        let facts: [AnalysisFactGroup]
        /// Each section's row title, in order: "Chorus (C)".
        let sectionTitles: [String]
        /// The copy kept from an earlier answer, the server out of reach.
        let isKept: Bool
        /// Made on this phone, as the server has not analysed the track yet.
        var isMadeHere = false
        /// The spectrogram, drawn once off the main actor: in detail it is a million cells.
        var picture: SpectrogramImage?
    }

    struct SpectrogramImage: Equatable, @unchecked Sendable {
        let image: CGImage

        static func == (a: SpectrogramImage, b: SpectrogramImage) -> Bool { a.image === b.image }
    }

    private(set) var states: [String: State] = [:]
    /// Counts the engine's word that analysis data arrived (a track's, or queued songs' keys),
    /// for views that ask again when it does.
    private(set) var arrivals = 0

    /// The tracks asked about lately, newest last; only theirs are held.
    @ObservationIgnored private var asked: [String] = []
    @ObservationIgnored private var listener: AnalysisArrivals?
    @ObservationIgnored private var guards: [NSObjectProtocol] = []
    private static let held = 4

    /// The phone analyses the song playing itself, when the server has not, only while it is
    /// cool and not in Low Power Mode; the engine is told whenever either changes.
    init() {
        Self.allowLocalAnalysis()
        let center = NotificationCenter.default
        for name in [ProcessInfo.thermalStateDidChangeNotification, Notification.Name.NSProcessInfoPowerStateDidChange] {
            guards.append(center.addObserver(forName: name, object: nil, queue: .main) { _ in
                Self.allowLocalAnalysis()
            })
        }
    }

    nonisolated private static func allowLocalAnalysis() {
        let info = ProcessInfo.processInfo
        setLocalAnalysis(allowed: info.thermalState.rawValue <= ProcessInfo.ThermalState.fair.rawValue
            && !info.isLowPowerModeEnabled)
    }

    /// The track's analysis as a log's status line says it: where it came from, or why there
    /// is none. Asks for nothing.
    func summary(for songID: String) -> String {
        switch states[songID] {
        case .found(let found): found.isMadeHere ? "Made on this phone" : found.isKept ? "Kept from before" : "From the server"
        case .notYet: "Not analysed yet"
        case .unreachable: "The service did not answer"
        case .unreadable: "Would not decode"
        case .reading: "Being read"
        case nil: "Not asked for"
        }
    }

    func state(for songID: String) -> State {
        states[songID] ?? .reading
    }

    /// Asks the engine, which asks the server when it is due.
    func request(_ songID: String) {
        if listener == nil {
            let arrivals = AnalysisArrivals(self)
            listener = arrivals
            registerAnalysisListener(listener: arrivals)
        }
        asked.removeAll { $0 == songID }
        asked.append(songID)
        for gone in asked.dropLast(Self.held) {
            states[gone] = nil
        }
        asked = Array(asked.suffix(Self.held))
        refresh(songID)
    }

    fileprivate func arrived() {
        arrivals += 1
        for songID in asked {
            refresh(songID)
        }
    }

    private func refresh(_ songID: String) {
        switch trackAnalysis(songId: songID) {
        case .server(let found):
            decode(found, isKept: false, for: songID)
        case .kept(let found):
            decode(found, isKept: true, for: songID)
        case .here(let found):
            decode(found, isKept: false, isMadeHere: true, for: songID)
        case .notYet:
            states[songID] = .notYet
        case .unreachable:
            states[songID] = .unreachable
        case .reading, nil:
            break
        }
    }

    private func decode(_ found: TrackAnalysisFound, isKept: Bool, isMadeHere: Bool = false, for songID: String) {
        if case .found(let held) = states[songID], held.isKept == isKept, held.isMadeHere == isMadeHere { return }
        let json = Data(found.documentJson.utf8)
        Task {
            let decoded = await Task.detached(priority: .utility) { () -> (TrackAnalysis, SpectrogramImage?)? in
                guard let analysis = try? JSONDecoder().decode(TrackAnalysis.self, from: json) else { return nil }
                return (analysis, SpectrogramPicture.image(analysis.spectrogram).map(SpectrogramImage.init))
            }.value
            guard asked.contains(songID) else { return }
            guard let (analysis, picture) = decoded else {
                states[songID] = .unreadable
                return
            }
            states[songID] = .found(Found(
                analysis: analysis,
                facts: found.facts,
                sectionTitles: found.sectionTitles,
                isKept: isKept,
                isMadeHere: isMadeHere,
                picture: picture
            ))
        }
    }
}

/// The engine's word that an analysis arrived, across the bridge: it calls on its own
/// thread, and the store lives on the main actor.
private final class AnalysisArrivals: AnalysisListener, @unchecked Sendable {
    private weak var store: TrackAnalysisStore?

    init(_ store: TrackAnalysisStore) {
        self.store = store
    }

    func onTrackAnalysis() {
        Task { @MainActor in store?.arrived() }
    }
}
