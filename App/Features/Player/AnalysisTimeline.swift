import SwiftUI

/// The song along its length, as on the desktop: the spectrogram, low notes at the bottom,
/// with its frequencies marked; the sections in their groups' colours, named; the beats over
/// them, the bars longer; the chords; the time; and the playhead. Pinch, or the buttons,
/// zoom in, and the timeline then scrolls sideways; a tap moves the song there.
struct AnalysisTimeline: View {
    @Environment(AppState.self) private var appState
    let analysis: TrackAnalysis
    /// The spectrogram drawn once (`SpectrogramPicture`), not at every frame of a pinch.
    let picture: CGImage?

    @State private var zoom: CGFloat = 1
    @GestureState private var pinch: CGFloat = 1

    static let largestZoom: CGFloat = 16
    private var scale: CGFloat { min(max(zoom * pinch, 1), Self.largestZoom) }

    var body: some View {
        VStack(spacing: 6) {
            zoomRow
            GeometryReader { proxy in
                let width = proxy.size.width * scale
                ScrollView(.horizontal, showsIndicators: scale > 1) {
                    TimelineLanes(analysis: analysis, picture: picture, width: width, height: proxy.size.height)
                        .frame(width: width, height: proxy.size.height)
                        .contentShape(Rectangle())
                        .onTapGesture { location in
                            guard analysis.duration > 0, width > 0 else { return }
                            appState.player.seek(to: analysis.duration * min(max(location.x / width, 0), 1))
                        }
                }
                .scrollDisabled(scale <= 1)
                .overlay(alignment: .topLeading) {
                    FrequencyLabels(spectrogram: analysis.spectrogram,
                                    height: proxy.size.height * TimelineLanes.spectrumShare)
                        .allowsHitTesting(false)
                }
                .simultaneousGesture(
                    MagnifyGesture()
                        .updating($pinch) { value, state, _ in state = value.magnification }
                        .onEnded { value in zoom = min(max(zoom * value.magnification, 1), Self.largestZoom) }
                )
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("The song's spectrogram, sections, beats and chords")
    }

    private var zoomRow: some View {
        HStack(spacing: 14) {
            Text(scale > 1 ? String(format: "%.1f×", scale) : "Pinch to zoom")
                .font(.caption.monospacedDigit())
                .foregroundStyle(.white.opacity(0.6))
            Spacer()
            zoomButton("minus.magnifyingglass", "Zoom out", enabled: scale > 1) { zoom = max(zoom / 2, 1) }
            zoomButton("plus.magnifyingglass", "Zoom in", enabled: scale < Self.largestZoom) {
                zoom = min(zoom * 2, Self.largestZoom)
            }
            zoomButton("arrow.left.and.right", "Whole song", enabled: scale > 1) { zoom = 1 }
        }
    }

    private func zoomButton(_ symbol: String, _ label: String, enabled: Bool, action: @escaping () -> Void) -> some View {
        Button {
            withAnimation(.easeInOut(duration: 0.2), action)
        } label: {
            Image(systemName: symbol)
                .font(.subheadline)
                .frame(width: 32, height: 28)
        }
        .disabled(!enabled)
        .foregroundStyle(enabled ? .white : .white.opacity(0.3))
        .accessibilityLabel(label)
    }
}

/// The lanes at one width: the zoomed timeline is this, wider.
private struct TimelineLanes: View {
    let analysis: TrackAnalysis
    let picture: CGImage?
    let width: CGFloat
    let height: CGFloat

    static let spectrumShare: CGFloat = 0.58
    static let sectionsShare: CGFloat = 0.15
    static let chordsShare: CGFloat = 0.1

    var body: some View {
        VStack(spacing: 3) {
            spectrogram
                .frame(height: height * Self.spectrumShare)
            SectionLane(analysis: analysis)
                .frame(height: height * Self.sectionsShare)
            ChordLane(analysis: analysis)
                .frame(height: height * Self.chordsShare)
            TimeAxis(duration: analysis.duration)
        }
        .overlay { AnalysisPlayhead(duration: analysis.duration) }
    }

    @ViewBuilder
    private var spectrogram: some View {
        if let picture {
            Image(decorative: picture, scale: 1)
                .resizable()
                .interpolation(.high)
                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        } else {
            RoundedRectangle(cornerRadius: 6, style: .continuous).fill(.white.opacity(0.08))
        }
    }
}

enum SpectrogramPicture {
    /// One pixel a level, a column every step in time, the highest band at the top. The
    /// server's picture in detail is 192 bands and 24 columns a second.
    static func image(_ spectrogram: TrackAnalysis.Spectrogram) -> CGImage? {
        guard let cells = spectrogram.cells() else { return nil }
        let bands = spectrogram.bands
        let columns = cells.count / bands
        var pixels = [UInt8](repeating: 255, count: columns * bands * 4)
        let heat = AnalysisPalette.heat
        for column in 0..<columns {
            for band in 0..<bands {
                let level = Int(cells[column * bands + band])
                let at = ((bands - 1 - band) * columns + column) * 4
                pixels[at] = heat[level * 3]
                pixels[at + 1] = heat[level * 3 + 1]
                pixels[at + 2] = heat[level * 3 + 2]
            }
        }
        guard let provider = CGDataProvider(data: Data(pixels) as CFData) else { return nil }
        return CGImage(
            width: columns, height: bands, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: columns * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent
        )
    }
}

/// 100 Hz, 1 kHz and 10 kHz where they fall on the spectrogram.
private struct FrequencyLabels: View {
    let spectrogram: TrackAnalysis.Spectrogram
    let height: CGFloat

    var body: some View {
        ZStack(alignment: .topLeading) {
            ForEach([(100.0, "100 Hz"), (1_000.0, "1 kHz"), (10_000.0, "10 kHz")], id: \.0) { hertz, label in
                if let fraction = spectrogram.heightFraction(ofHertz: hertz) {
                    Text(label)
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(.white.opacity(0.85))
                        .padding(.horizontal, 3)
                        .background(.black.opacity(0.35), in: Capsule())
                        .offset(x: 4, y: height * (1 - fraction) - 6)
                }
            }
        }
        .frame(height: height, alignment: .topLeading)
    }
}

/// The sections, named where there is room, and the beat grid over them: every beat where
/// they are far enough apart to see, the bars longer.
private struct SectionLane: View {
    let analysis: TrackAnalysis

    var body: some View {
        Canvas { context, size in
            let duration = analysis.duration
            guard duration > 0 else { return }
            let x = { (seconds: Double) in size.width * seconds / duration }
            for section in analysis.sections {
                let rect = CGRect(x: x(section.start), y: 0, width: max(x(section.end) - x(section.start) - 1, 1),
                                  height: size.height)
                context.fill(Path(roundedRect: rect, cornerRadius: 3),
                             with: .color(AnalysisColors.group(section.group).opacity(0.85)))
                let name = rect.width > 70 ? "\(section.group) \(section.name)" : section.group
                if rect.width > 14 {
                    let label = Text(name).font(.caption2.weight(.semibold)).foregroundStyle(.white)
                    context.draw(label, at: CGPoint(x: rect.minX + 4, y: rect.midY), anchor: .leading)
                }
            }
            guard let tempo = analysis.tempo else { return }
            var ticks = Path()
            let beatGap = size.width * 60 / tempo.bpm / duration
            if beatGap >= 4 {
                for beat in tempo.beats {
                    ticks.addRect(CGRect(x: x(beat), y: 0, width: 1, height: size.height * 0.2))
                }
            }
            if beatGap * 4 >= 4 {
                for bar in tempo.downbeats {
                    ticks.addRect(CGRect(x: x(bar), y: 0, width: 1, height: size.height * 0.4))
                }
            }
            context.fill(ticks, with: .color(.white.opacity(0.6)))
        }
    }
}

/// The chords along the song, named where there is room.
private struct ChordLane: View {
    let analysis: TrackAnalysis

    var body: some View {
        Canvas { context, size in
            let duration = analysis.duration
            guard duration > 0 else { return }
            for chord in analysis.chords where chord.label != "N" {
                let start = size.width * chord.start / duration
                let width = size.width * (chord.end - chord.start) / duration
                context.fill(Path(CGRect(x: start, y: 2, width: 1, height: size.height - 4)),
                             with: .color(.white.opacity(0.25)))
                if width > 20 {
                    let label = Text(chord.label).font(.caption2).foregroundStyle(.white.opacity(0.85))
                    context.draw(label, at: CGPoint(x: start + 3, y: size.height / 2), anchor: .leading)
                }
            }
        }
    }
}

/// Minutes and seconds along the bottom, at a step that keeps the labels apart at any zoom.
private struct TimeAxis: View {
    let duration: Double

    var body: some View {
        Canvas { context, size in
            guard duration > 0, size.width > 0 else { return }
            let step = TimelineScale.labelStep(duration: duration, width: size.width)
            var seconds = 0.0
            while seconds <= duration {
                let x = size.width * seconds / duration
                context.fill(Path(CGRect(x: x, y: 0, width: 1, height: 4)), with: .color(.white.opacity(0.4)))
                let label = Text(Int(seconds).asDuration).font(.caption2.monospacedDigit())
                    .foregroundStyle(.white.opacity(0.6))
                context.draw(label, at: CGPoint(x: x + 2, y: 5), anchor: .topLeading)
                seconds += step
            }
        }
        .frame(height: 18)
    }
}

/// Where the song is: its own view, so the position's ticks redraw a line and not the page.
private struct AnalysisPlayhead: View {
    @Environment(AppState.self) private var appState
    let duration: Double

    var body: some View {
        GeometryReader { proxy in
            let fraction = duration > 0 ? min(max(appState.player.elapsed / duration, 0), 1) : 0
            Rectangle()
                .fill(Color.appTint)
                .frame(width: 2)
                .offset(x: proxy.size.width * fraction - 1)
        }
        .allowsHitTesting(false)
    }
}
