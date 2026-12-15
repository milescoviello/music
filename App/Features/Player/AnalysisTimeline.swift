import SwiftUI

/// The song along its length, as on the desktop: the spectrogram, low notes at the bottom;
/// the sections in their groups' colours, lettered, with the beats over them and the bars
/// longer; the chords; and the playhead. A tap moves the song there.
struct AnalysisTimeline: View {
    @Environment(AppState.self) private var appState
    let analysis: TrackAnalysis

    var body: some View {
        GeometryReader { proxy in
            VStack(spacing: 4) {
                spectrogram
                    .frame(height: proxy.size.height * 0.64)
                SectionBand(analysis: analysis)
                    .frame(height: proxy.size.height * 0.16)
                ChordLane(analysis: analysis)
            }
            .overlay { AnalysisPlayhead(duration: analysis.duration) }
            .contentShape(Rectangle())
            .onTapGesture { location in
                guard analysis.duration > 0, proxy.size.width > 0 else { return }
                appState.player.seek(to: analysis.duration * min(max(location.x / proxy.size.width, 0), 1))
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("The song's spectrogram, sections, beats and chords")
        .accessibilityHint("Tap to play from there")
    }

    @ViewBuilder
    private var spectrogram: some View {
        if let image = SpectrogramPicture.image(analysis.spectrogram) {
            Image(decorative: image, scale: 1)
                .resizable()
                .interpolation(.medium)
                .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        } else {
            RoundedRectangle(cornerRadius: 6, style: .continuous).fill(.white.opacity(0.08))
        }
    }
}

enum SpectrogramPicture {
    /// One pixel a level, a column every step in time, the highest band at the top.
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

/// The sections, lettered where there is room, and the beat grid over them: every beat
/// where they are far enough apart to see, the bars longer.
private struct SectionBand: View {
    let analysis: TrackAnalysis

    var body: some View {
        Canvas { context, size in
            let duration = analysis.duration
            guard duration > 0 else { return }
            let x = { (seconds: Double) in size.width * seconds / duration }
            for section in analysis.sections {
                let rect = CGRect(x: x(section.start), y: 0, width: max(x(section.end) - x(section.start) - 1, 1),
                                  height: size.height)
                context.fill(Path(rect), with: .color(AnalysisColors.group(section.group).opacity(0.85)))
                if rect.width > 44 {
                    let label = Text("\(section.group) \(section.name)")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.white)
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
            context.fill(ticks, with: .color(.white.opacity(0.7)))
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
                if width > 22 {
                    let label = Text(chord.label).font(.caption2).foregroundStyle(.white.opacity(0.8))
                    context.draw(label, at: CGPoint(x: start + 3, y: size.height / 2), anchor: .leading)
                }
            }
        }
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
