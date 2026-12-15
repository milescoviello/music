import SwiftUI

/// The player's Analysis page, beside the lyrics: the song's spectrogram with its sections,
/// beats, bars and chords under the playhead (a tap moves there), the figures, the notes,
/// energy and changes over the song, and the sections, each a tap away. The server's
/// analysis, the same the desktop shows; all of it estimated from the audio.
struct AnalysisView: View {
    @Environment(AppState.self) private var appState
    let song: Song

    var body: some View {
        let store = appState.trackAnalyses
        Group {
            switch store.state(for: song.id) {
            case .reading:
                ProgressView("Reading the Analysis")
                    .tint(.white)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            case .notYet:
                unavailable("Not Analysed Yet", "waveform",
                            "The server hasn't reached this song yet. The phone analyses it itself when it holds a copy and isn't hot or in Low Power Mode.")
            case .unreachable:
                unavailable("Can't Reach the Server", "wifi.exclamationmark",
                            "The analysis comes from the server, and it isn't answering.")
            case .unreadable:
                unavailable("Can't Read the Analysis", "exclamationmark.triangle",
                            "The server's analysis of this song couldn't be read.")
            case .found(let found):
                AnalysisPage(found: found, songID: song.id)
            }
        }
        .foregroundStyle(.white)
        .task(id: song.id) { store.request(song.id) }
    }

    private func unavailable(_ title: String, _ symbol: String, _ text: String) -> some View {
        ContentUnavailableView(title, systemImage: symbol, description: Text(text))
            .foregroundStyle(.white.opacity(0.8))
    }
}

private struct AnalysisPage: View {
    let found: TrackAnalysisStore.Found
    let songID: String

    private var analysis: TrackAnalysis { found.analysis }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                Text(found.isMadeHere ? "Estimated from the audio on this phone, as the server hasn't analysed it yet · no tags or voice"
                     : found.isKept ? "Estimated from the audio · the copy kept, the server out of reach"
                     : "Estimated from the audio")
                    .font(.caption)
                    .foregroundStyle(.white.opacity(0.6))
                AnalysisTimeline(analysis: analysis, picture: found.picture?.image)
                    .frame(height: 190)
                ForEach(found.facts, id: \.title) { group in
                    FactGroupView(group: group)
                }
                charts
                sections
                MoreLikeThis(songID: songID)
            }
            .padding(.horizontal, Metrics.gutter)
            .padding(.vertical, 12)
        }
    }

    private var charts: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Over the Song").font(.headline)
            caption("How much each note sounds")
            PitchBars(values: analysis.summary.pitchClasses)
                .frame(height: 90)
            caption("Energy, 0:00 to \(Int(analysis.duration).asDuration)")
            CurveShape(values: analysis.energy.values, floor: max(analysis.energy.values.min() ?? -60, -60))
                .fill(Color.appTint.opacity(0.5))
                .frame(height: 60)
            caption("Where the music changes")
            CurveShape(values: analysis.novelty.values, floor: 0, top: 1)
                .fill(Color.appTint.opacity(0.5))
                .frame(height: 44)
        }
    }

    private var sections: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Sections").font(.headline)
            caption("Parts that sound alike share a letter")
            VStack(spacing: 0) {
                ForEach(Array(zip(analysis.sections.indices, found.sectionTitles)), id: \.0) { index, title in
                    SectionRow(section: analysis.sections[index], title: title)
                    if index < analysis.sections.count - 1 {
                        Divider().overlay(.white.opacity(0.12))
                    }
                }
            }
            .background(.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
    }

    private func caption(_ text: String) -> some View {
        Text(text).font(.caption).foregroundStyle(.white.opacity(0.6))
    }
}

/// A group of figures, as the desktop lists them: each a name over its value.
private struct FactGroupView: View {
    let group: AnalysisFactGroup

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(group.title).font(.headline)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(group.rows.enumerated()), id: \.offset) { index, fact in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(fact.title)
                            .font(.caption)
                            .foregroundStyle(.white.opacity(0.6))
                        Text(fact.value)
                            .textSelection(.enabled)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .accessibilityElement(children: .combine)
                    if index < group.rows.count - 1 {
                        Divider().overlay(.white.opacity(0.12))
                    }
                }
            }
            .background(.white.opacity(0.08), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
    }
}

private struct SectionRow: View {
    @Environment(AppState.self) private var appState
    let section: TrackAnalysis.Section
    let title: String

    var body: some View {
        Button {
            appState.player.seek(to: section.start)
        } label: {
            HStack(spacing: 10) {
                RoundedRectangle(cornerRadius: 2)
                    .fill(AnalysisColors.group(section.group))
                    .frame(width: 4, height: 28)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                    Text("\(Int(section.start).asDuration) – \(Int(section.end).asDuration)")
                        .font(.caption)
                        .foregroundStyle(.white.opacity(0.6))
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityHint("Plays from here")
    }
}

/// The twelve notes as bars, C first, the loudest full height.
private struct PitchBars: View {
    let values: [Double]

    var body: some View {
        HStack(alignment: .bottom, spacing: 4) {
            ForEach(Array(TrackAnalysis.pitchClasses.enumerated()), id: \.offset) { index, name in
                VStack(spacing: 3) {
                    GeometryReader { proxy in
                        let value = index < values.count ? min(max(values[index], 0), 1) : 0
                        VStack {
                            Spacer(minLength: 0)
                            RoundedRectangle(cornerRadius: 2)
                                .fill(Color.appTint.opacity(0.4 + 0.6 * value))
                                .frame(height: proxy.size.height * value)
                        }
                    }
                    Text(name).font(.caption2).foregroundStyle(.white.opacity(0.6))
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("How much each note sounds")
    }
}

/// A curve over the song as a filled area, `floor` at the bottom and `top` at the top (the
/// curve's own highest when nil).
struct CurveShape: Shape {
    let values: [Double]
    let floor: Double
    var top: Double?

    func path(in rect: CGRect) -> Path {
        var path = Path()
        guard values.count > 1 else { return path }
        let high = top ?? values.max() ?? 1
        let span = max(high - floor, 1e-9)
        path.move(to: CGPoint(x: rect.minX, y: rect.maxY))
        for (index, value) in values.enumerated() {
            let x = rect.minX + rect.width * Double(index) / Double(values.count - 1)
            let level = min(max((value - floor) / span, 0), 1)
            path.addLine(to: CGPoint(x: x, y: rect.maxY - rect.height * level))
        }
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}

enum AnalysisColors {
    static func group(_ letter: String) -> Color {
        let rgb = AnalysisPalette.group(letter)
        return Color(red: rgb.red, green: rgb.green, blue: rgb.blue)
    }
}

/// More like this, from the server: near in sound, then in tempo and key, each with why. A
/// tap plays the list from there.
private struct MoreLikeThis: View {
    let songID: String
    @State private var items: [Item]?
    @State private var unreadable = false

    private struct Item: Decodable {
        let song: Song
        let why: [String]

        /// What else it shares, beyond the sound every one of them shares.
        var reasons: String {
            why.filter { $0 != "a similar sound" }.joined(separator: " · ")
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("More Like This").font(.headline)
            Text("Near in sound, then in tempo and key")
                .font(.caption)
                .foregroundStyle(.white.opacity(0.6))
            if unreadable {
                Text("The server's answer couldn't be read")
                    .font(.subheadline)
                    .foregroundStyle(.white.opacity(0.6))
            } else if let items {
                if items.isEmpty {
                    Text("Nothing from the server for this song yet")
                        .font(.subheadline)
                        .foregroundStyle(.white.opacity(0.6))
                } else {
                    let songs = items.map(\.song)
                    VStack(spacing: 0) {
                        ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                            VStack(alignment: .leading, spacing: 0) {
                                PlayableSongRow(songs: songs, index: index, source: "More Like This")
                                if !item.reasons.isEmpty {
                                    Text(item.reasons)
                                        .font(.caption)
                                        .foregroundStyle(Color.appTint)
                                        .padding(.leading, 12)
                                        .padding(.bottom, 6)
                                }
                            }
                        }
                    }
                }
            } else {
                ProgressView().tint(.white)
            }
        }
        .task(id: songID) {
            items = nil
            unreadable = false
            let id = songID
            let json = await Task.detached(priority: .utility) { moreLikeThisJson(songId: id) }.value
            guard let json else {
                items = []
                return
            }
            do {
                items = try JSONDecoder().decode([Item].self, from: Data(json.utf8))
            } catch {
                unreadable = true
            }
        }
    }
}

