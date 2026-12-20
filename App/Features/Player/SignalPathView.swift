import AVFoundation
import SwiftUI

/// The light at the start of the player's codec line, its colour the signal path's verdict,
/// and the sheet it opens: each step from the file to the speaker. The engine builds the path
/// (`signalPath`); this phone adds its audio route and its equaliser preset. Playing to a
/// computer, the path is the one it sends with its state, marked as its.
struct SignalPathLight: View {
    @Environment(AppState.self) private var appState
    @Environment(RemotePlayers.self) private var remotes
    @State private var path: SignalPathInfo?
    @State private var device: String?
    @State private var showing = false

    var body: some View {
        Button { showing = true } label: {
            Circle()
                .fill(Self.colour(path?.verdict ?? .notPlaying))
                .frame(width: 7, height: 7)
                .padding(6)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(spoken)
        // Once a second while it shows: a fade, a route change or a finished spectrum check
        // all change it, and building it is a few comparisons.
        .task {
            while !Task.isCancelled {
                refresh()
                try? await Task.sleep(for: .seconds(1))
            }
        }
        .sheet(isPresented: $showing) {
            SignalPathSheet(path: path, device: device)
                .presentationDetents([.medium, .large])
        }
    }

    private var spoken: String {
        guard let path else { return "Signal path" }
        guard let device else { return path.summary }
        return "\(path.summary), on \(device)"
    }

    private func refresh() {
        let fresh: SignalPathInfo?
        if let remote = remotes.session {
            fresh = remote.mirror.state.signalPath.flatMap(\.info) ?? Self.unsent
            if device != remote.computer.name { device = remote.computer.name }
        } else {
            fresh = Self.local(appState)
            if device != nil { device = nil }
        }
        if fresh != path { path = fresh }
    }

    /// This phone's path: its audio route and its equaliser preset added to the engine's.
    static func local(_ appState: AppState) -> SignalPathInfo? {
        let session = AVAudioSession.sharedInstance()
        let port = session.currentRoute.outputs.first
        return signalPath(
            outputName: port?.portName ?? "",
            outputKind: kind(port?.portType),
            outputRate: session.sampleRate > 0 ? UInt32(session.sampleRate) : nil,
            equalizerName: appState.audio.equalizer ? appState.audio.presetName : nil
        )
    }

    private static let unsent = SignalPathInfo(
        verdict: .notPlaying, highResolution: false,
        summary: "The computer doesn't send its signal path: update its app.", steps: []
    )

    static func kind(_ port: AVAudioSession.Port?) -> AudioPortKind {
        switch port {
        case .builtInSpeaker?, .builtInReceiver?: .builtIn
        case .headphones?, .lineOut?: .wired
        case .usbAudio?: .usb
        case .bluetoothA2DP?, .bluetoothLE?, .bluetoothHFP?: .bluetooth
        case .airPlay?: .airPlay
        case .carAudio?: .carPlay
        case .HDMI?: .hdmi
        default: .unknown
        }
    }

    static func colour(_ verdict: SignalVerdict) -> Color {
        switch verdict {
        case .notPlaying: .white.opacity(0.3)
        case .bitPerfect: Color(red: 0.35, green: 0.85, blue: 0.63)
        case .lossless: Color(red: 0.66, green: 0.55, blue: 1.0)
        case .lossySource: Color(red: 0.95, green: 0.71, blue: 0.36)
        case .lossy: Color(red: 0.93, green: 0.55, blue: 0.38)
        }
    }
}

/// Each step on its line, its icon tinted by what it does to the samples: as they are,
/// changed by lossless processing, or with something lost.
struct SignalPathSheet: View {
    let path: SignalPathInfo?
    /// The computer it is on, when not this phone.
    var device: String?

    var body: some View {
        NavigationStack {
            List {
                if let path {
                    Section {
                        HStack(spacing: 10) {
                            Circle()
                                .fill(SignalPathLight.colour(path.verdict))
                                .frame(width: 10, height: 10)
                            Text(path.summary).font(.headline)
                            Spacer(minLength: 0)
                            if path.highResolution {
                                Text("High resolution")
                                    .font(.caption2.weight(.bold))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(SignalPathLight.colour(.lossless).opacity(0.25), in: Capsule())
                            }
                        }
                    }
                    Section {
                        ForEach(Array(path.steps.enumerated()), id: \.offset) { _, step in
                            HStack(alignment: .top, spacing: 12) {
                                Image(systemName: Self.symbol(step.kind))
                                    .foregroundStyle(Self.tint(step.effect))
                                    .frame(width: 22)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(step.title).font(.subheadline.weight(.semibold))
                                    Text(step.detail)
                                        .font(.footnote)
                                        .foregroundStyle(.secondary)
                                }
                            }
                            .padding(.vertical, 2)
                        }
                    }
                } else {
                    Text("Nothing is playing")
                        .foregroundStyle(.secondary)
                }
            }
            .navigationTitle(device.map { "Signal path on \($0)" } ?? "Signal path")
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    static func symbol(_ kind: SignalStepKind) -> String {
        switch kind {
        case .source: "waveform"
        case .delivery: "arrow.down.circle"
        case .decoder: "cpu"
        case .resampler: "arrow.triangle.2.circlepath"
        case .speed: "gauge.with.dots.needle.67percent"
        case .leveling: "speaker.wave.2"
        case .equalizer: "slider.vertical.3"
        case .limiter: "rectangle.compress.vertical"
        case .fade: "arrow.left.and.right"
        case .volume: "moon.zzz"
        case .output: "hifispeaker"
        }
    }

    static func tint(_ effect: SignalEffect) -> Color {
        switch effect {
        case .keeps: .primary
        case .changes: SignalPathLight.colour(.lossless)
        case .lossy: SignalPathLight.colour(.lossy)
        }
    }
}
