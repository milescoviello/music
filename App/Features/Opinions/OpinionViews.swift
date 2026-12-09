import SwiftUI

/// Where a score was opened from, for the menus that cannot present the sheet themselves
/// (`OpinionStore.editing`, shown by `playlistPicker(host:)`).
extension OpinionStore {
    func edit(_ item: Opinions.Item, host: String) {
        editing = Editing(item: item, host: host)
    }
}

/// A score as it is shown in a line of text: the listener's in the tint, a placed or guessed one dimmer.
struct ScoreText: View {
    let score: Opinions.Score

    var body: some View {
        Text(score.text)
            .monospacedDigit()
            .foregroundStyle(score.basis == .yours ? Color.appTint : Color.secondary)
            .accessibilityLabel(ScoreWords.spoken(score))
    }
}

enum ScoreWords {
    static func spoken(_ score: Opinions.Score) -> String {
        "\(score.text) out of 10" + (score.basis == .yours ? "" : score.basis == .picks ? ", from picks" : ", a guess")
    }

    /// Where a score comes from, said under it.
    static func basis(_ score: Opinions.Score?, entry: Opinions.Ranking.Entry?, placed: Int) -> String {
        var parts: [String] = []
        switch score?.basis {
        case .yours?: parts.append("Your score")
        case .picks?: parts.append("Where your picks put it")
        case .guess?: parts.append("A guess from your listening and old stars")
        case .stars?: parts.append("A guess from its old stars")
        case nil: parts.append("No score yet")
        }
        if let entry, let rank = entry.rank {
            parts.append("#\(rank) of \(placed) by picks")
        } else if let entry, entry.games > 0 {
            parts.append("\(entry.games) of \(Opinions.Ranking.placedAt) picks to place it")
        }
        return parts.joined(separator: " · ")
    }
}

/// The player's line: the score, or a way to give one.
struct ScoreButton: View {
    @Environment(AppState.self) private var appState

    let song: Song
    var host = "root"

    var body: some View {
        let score = appState.opinions.score(of: song)
        Button {
            appState.opinions.edit(Opinions.Item(song: song), host: host)
        } label: {
            HStack(spacing: 2) {
                Image(systemName: score?.basis == .yours ? "star.fill" : "star")
                if let score {
                    Text(score.text).monospacedDigit()
                } else {
                    Text("Rate")
                }
            }
            .foregroundStyle(score?.basis == .yours ? Color.appTint : .secondary)
            .frame(minHeight: 28)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(score.map { "Score, \(ScoreWords.spoken($0))" } ?? "Rate")
    }
}

/// An album's or an artist's score and note, one row: tap for the sheet.
struct OpinionRow: View {
    @Environment(AppState.self) private var appState

    let item: Opinions.Item
    var serverStars = 0
    /// A card of its own, for a page that is not a list.
    var boxed = false

    var body: some View {
        let opinions = appState.opinions
        let score = opinions.score(of: item, serverStars: serverStars)
        let note = opinions.note(item)
        Button {
            opinions.edit(item, host: "root")
        } label: {
            HStack(spacing: Metrics.itemSpacing) {
                Image(systemName: score?.basis == .yours ? "star.fill" : "star")
                    .font(.title3)
                    .foregroundStyle(Color.appTint)
                    .frame(width: 28)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(score == nil ? "Rate and Note" : "Your Score")
                            .font(.headline)
                        if let score {
                            ScoreText(score: score).font(.headline)
                        }
                    }
                    Text(note ?? (score?.basis == .guess || score?.basis == .stars ? "A guess: tap to rate" : "Add your thoughts"))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                Spacer(minLength: 0)
            }
            .padding(boxed ? 14 : 0)
            .background {
                if boxed {
                    RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.secondary.opacity(0.12))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// A score from 0 to 10 in tenths and a note, for a song, an album or an artist.
struct OpinionSheet: View {
    @Environment(AppState.self) private var appState
    @Environment(\.dismiss) private var dismiss

    let editing: OpinionStore.Editing

    @State private var value = 5.0
    /// Whether a score is being given: one opened on a guess saves nothing unless moved.
    @State private var isScoring = false
    @State private var note = ""
    @State private var isReady = false

    private var item: Opinions.Item { editing.item }
    private var opinions: OpinionStore { appState.opinions }

    var body: some View {
        let current = opinions.score(of: item)
        let entry = item.about == .song ? opinions.entry(item) : nil
        NavigationStack {
            Form {
                Section {
                    VStack(spacing: 10) {
                        // With no score yet, the slider's own number, dim until it is moved: a
                        // lone dash looked like the sheet's drag handle (seen on the Duo, 12-07).
                        Text(isScoring ? Opinions.text(value) : (current?.text ?? Opinions.text(value)))
                            .font(.system(size: 56, weight: .bold, design: .rounded))
                            .monospacedDigit()
                            .foregroundStyle(isScoring ? Color.appTint : .secondary)
                            .contentTransition(.numericText(value: value))
                            .frame(maxWidth: .infinity)
                        Text(isScoring ? "Your score"
                             : current == nil ? "No score yet: move the slider"
                             : ScoreWords.basis(current, entry: entry, placed: opinions.ranking.order.count))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                        HStack(spacing: 12) {
                            nudge(-0.1, "minus")
                            Slider(value: Binding(get: { value }, set: { value = Opinions.tenth($0); isScoring = true }),
                                   in: 0...10, step: 0.1)
                                .accessibilityLabel("Score")
                                .accessibilityValue("\(Opinions.text(value)) out of 10")
                            nudge(0.1, "plus")
                        }
                        .sensoryFeedback(.selection, trigger: Int(value))
                        if let placed = entry?.score, let given = opinions.given(item), abs(placed - given) >= 1 {
                            Button("Your picks put it at \(Opinions.text(placed)): use that") {
                                withAnimation { value = placed; isScoring = true }
                            }
                            .font(.footnote.weight(.medium))
                            .buttonStyle(.borderless)
                        }
                    }
                    .padding(.vertical, 6)
                } header: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(item.title).font(.headline).foregroundStyle(.primary).textCase(nil)
                        if let artist = item.artist, item.about != .artist {
                            Text(artist).textCase(nil)
                        }
                    }
                    .lineLimit(1)
                }

                Section("Your Note") {
                    TextField("Your thoughts on it", text: $note, axis: .vertical)
                        .lineLimit(3...12)
                }

                if opinions.given(item) != nil {
                    Section {
                        Button("Take Back Your Score", role: .destructive) {
                            opinions.setScore(nil, for: item)
                            save(note: true, score: false)
                            dismiss()
                        }
                    } footer: {
                        Text("Picks, or a guess from your listening and old stars, give it a score again.")
                    }
                }
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        save(note: true, score: true)
                        dismiss()
                    }
                }
            }
        }
        .presentationDetents([.medium, .large])
        .onAppear {
            guard !isReady else { return }
            isReady = true
            let given = opinions.given(item)
            value = given ?? current?.value ?? 5
            isScoring = given != nil
            note = opinions.note(item) ?? ""
        }
    }

    private var title: String {
        switch item.about {
        case .song: return "Rate the Song"
        case .album: return "Rate the Album"
        case .artist: return "Rate the Artist"
        }
    }

    private func nudge(_ step: Double, _ symbol: String) -> some View {
        Button {
            withAnimation(.snappy(duration: 0.15)) {
                value = Opinions.tenth((isScoring ? value : (opinions.score(of: item)?.value ?? value)) + step)
                isScoring = true
            }
        } label: {
            Image(systemName: symbol)
                .font(.body.weight(.semibold))
                .frame(width: 36, height: 36)
                .background(Circle().fill(Color.secondary.opacity(0.15)))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(step < 0 ? "A tenth lower" : "A tenth higher")
    }

    private func save(note saveNote: Bool, score saveScore: Bool) {
        if saveScore, isScoring, value != opinions.given(item) {
            opinions.setScore(value, for: item)
        }
        if saveNote {
            opinions.setNote(note, for: item)
        }
    }
}
