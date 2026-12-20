import SwiftUI
import UIKit

/// Timing a song's words by hand (`WordTimingSession`): the line being sung, large, with the
/// word to time next lit; one button held while each word is sung; back a word or a line
/// to time it again, played from a little before. Saved to the sonic service, where it
/// counts before any timing found automatically.
struct WordTimingView: View {
    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss

    let song: Song

    @State private var session: WordTimingSession?
    @State private var lyrics: StructuredLyrics?
    @State private var problem: String?
    @State private var isSaving = false
    @State private var saveError: String?

    private var player: RustPlaybackController { appState.player }
    private var isPlayingIt: Bool { player.currentSong?.id == song.id }
    private var now: Int { Int((player.elapsedNow * 1000).rounded()) }

    var body: some View {
        NavigationStack {
            Group {
                if let session {
                    timing(session)
                } else if let problem {
                    ContentUnavailableView("Can't Time Words", systemImage: "text.word.spacing", description: Text(problem))
                } else {
                    ProgressView()
                }
            }
            .navigationTitle("Time Words")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .disabled(isSaving)
                }
                ToolbarItem(placement: .confirmationAction) {
                    if isSaving {
                        ProgressView()
                    } else {
                        Button("Save") { save() }
                            .fontWeight(.semibold)
                            .disabled(!(session?.canSave ?? false))
                    }
                }
            }
        }
        .task { await load() }
    }

    private func timing(_ session: WordTimingSession) -> some View {
        let line = session.place?.line ?? max(0, session.lines.count - 1)
        return VStack(spacing: 18) {
            Text("\(session.timedCount) of \(session.total) words")
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.secondary)

            VStack(spacing: 14) {
                if line > 0 {
                    Text(session.lines[line - 1].text)
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
                words(of: session.lines[line], index: line, in: session)
                    .font(.title.weight(.bold))
                if line + 1 < session.lines.count {
                    Text(session.lines[line + 1].text)
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
            }
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            if let saveError {
                Text(saveError)
                    .font(.footnote)
                    .foregroundStyle(.orange)
                    .multilineTextAlignment(.center)
            }
            if !isPlayingIt {
                Text("Play this song to time its words.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            HStack(spacing: 12) {
                Button {
                    self.session?.undo()
                } label: {
                    Label("Undo", systemImage: "arrow.uturn.backward.circle")
                        .labelStyle(.iconOnly)
                        .frame(width: 44)
                }
                .disabled(!session.canUndo)
                Button {
                    seek(self.session?.backLine())
                } label: {
                    Label("Back a Line", systemImage: "backward.end")
                        .frame(maxWidth: .infinity)
                }
                Button {
                    seek(self.session?.backWord())
                } label: {
                    Label("Back a Word", systemImage: "arrow.uturn.backward")
                        .frame(maxWidth: .infinity)
                }
                Button {
                    player.togglePlayPause()
                } label: {
                    Image(systemName: player.isPlaying ? "pause.fill" : "play.fill")
                        .frame(width: 44)
                }
                .accessibilityLabel(player.isPlaying ? "Pause" : "Play")
            }
            .buttonStyle(.bordered)
            .disabled(!isPlayingIt || isSaving)

            holdButton(session)
        }
        .padding(20)
    }

    /// The line's words: timed ones as they are, the next one lit, the rest faint.
    private func words(of line: WordTimingSession.Line, index: Int, in session: WordTimingSession) -> Text {
        line.words.enumerated().reduce(Text("")) { text, entry in
            let (position, word) = entry
            let isNext = session.place == WordTimingSession.Place(line: index, word: position)
            let styled = Text(word.text + (position + 1 < line.words.count ? " " : ""))
                .foregroundStyle(isNext ? Color.accentColor : word.end != nil ? Color.primary : Color.primary.opacity(0.35))
                .underline(isNext)
            return text + styled
        }
    }

    private func holdButton(_ session: WordTimingSession) -> some View {
        let label = session.isComplete ? "Every Word Timed" : session.isHolding ? "Let Go as the Word Ends" : "Hold as the Word Starts"
        return Text(label)
            .font(.headline)
            .frame(maxWidth: .infinity, minHeight: 120)
            .background(
                RoundedRectangle(cornerRadius: 24)
                    .fill(session.isHolding ? Color.accentColor.opacity(0.55) : Color.primary.opacity(0.12))
            )
            .contentShape(RoundedRectangle(cornerRadius: 24))
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { _ in
                        guard isPlayingIt, !isSaving, self.session?.isHolding == false, self.session?.place != nil else { return }
                        self.session?.press(at: now)
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    }
                    .onEnded { _ in
                        guard self.session?.isHolding == true else { return }
                        self.session?.release(at: now)
                        UIImpactFeedbackGenerator(style: .soft).impactOccurred()
                    }
            )
            .opacity(isPlayingIt && !session.isComplete ? 1 : 0.5)
            .accessibilityLabel(label)
    }

    private func seek(_ milliseconds: Int?) {
        guard let milliseconds else { return }
        player.seek(to: Double(milliseconds) / 1000)
    }

    /// The lyrics shown for the song, kept or from the server; only timed lines can have
    /// their words timed.
    private func load() async {
        var sets = await LyricsStore.shared.load(songID: song.id) ?? []
        if sets.isEmpty { sets = (try? await appState.client.lyrics(songID: song.id)) ?? [] }
        guard let shown = StructuredLyrics.shown(from: sets), !shown.lines.isEmpty else {
            problem = "This song has no lyrics."
            return
        }
        guard shown.synced else {
            problem = "Time its lines first: open the lyrics and choose Time Lines."
            return
        }
        let offset = shown.offset ?? 0
        let lines = shown.lines.map { LyricLine(start: $0.start.map { max(0, $0 - offset) }, value: $0.value) }
        let made = WordTimingSession(lines: lines)
        if made.total == 0 {
            problem = "None of its lines has words to time."
        } else {
            lyrics = shown
            session = made
        }
    }

    private func save() {
        guard let session, let lyrics else { return }
        isSaving = true
        saveError = nil
        Task {
            do {
                try await appState.saveWords(session, from: lyrics, songID: song.id)
                isSaving = false
                dismiss()
            } catch {
                isSaving = false
                saveError = error.localizedDescription
            }
        }
    }
}
