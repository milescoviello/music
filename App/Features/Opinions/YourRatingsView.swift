import SwiftUI

/// Every score they have given and every note they have left: songs, albums and artists, newest
/// first, each with what it said before where it changed. Nothing here changes them: a row
/// opens what it is about, and only its own Rate sheet changes a score or a note. The whole
/// of it can be kept as a file (Export).
struct YourRatingsView: View {
    @Environment(AppState.self) private var appState

    enum Showing: String, CaseIterable, Identifiable {
        case scores = "Ratings"
        case notes = "Notes"
        var id: String { rawValue }
    }

    enum Order: String, CaseIterable, Identifiable {
        case newest = "Newest"
        case highest = "Highest"
        case lowest = "Lowest"
        case name = "A to Z"
        var id: String { rawValue }
    }

    @State private var showing = Showing.scores
    @State private var order = Order.newest
    @State private var about: Opinions.About?
    @State private var query = ""

    private var opinions: OpinionStore { appState.opinions }

    var body: some View {
        List {
            Section {
                Picker("Show", selection: $showing) {
                    ForEach(Showing.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                HStack {
                    Picker("Kind", selection: $about) {
                        Text("Everything").tag(Opinions.About?.none)
                        Text("Songs").tag(Opinions.About?.some(.song))
                        Text("Albums").tag(Opinions.About?.some(.album))
                        Text("Artists").tag(Opinions.About?.some(.artist))
                    }
                    if showing == .scores {
                        Picker("Order", selection: $order) {
                            ForEach(Order.allCases) { Text($0.rawValue).tag($0) }
                        }
                    }
                }
                .pickerStyle(.menu)
            } footer: {
                Text("Yours, as you gave them. Nothing here changes them: a score or a note changes only from its own Rate sheet, and every earlier one is kept.")
            }

            switch showing {
            case .scores: scoreRows
            case .notes: noteRows
            }
        }
        .searchable(text: $query, prompt: "Title or artist")
        .navigationTitle("Your Ratings & Notes")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                ShareLink(item: ExportedRatings(text: opinions.exportText()), preview: SharePreview("Your Ratings & Notes")) {
                    Label("Export", systemImage: "square.and.arrow.up")
                }
            }
        }
        .task { await Diagnostics.shared.record("opened", "your ratings and notes") }
    }

    // MARK: - Ratings

    @ViewBuilder
    private var scoreRows: some View {
        let given = sortedScores()
        if given.isEmpty {
            Text(query.isEmpty ? "No ratings yet. Rate a song, album or artist and it is listed here." : "Nothing rated matches.")
                .foregroundStyle(.secondary)
        } else {
            Section("\(given.count) rated") {
                ForEach(given, id: \.item.subject) { score in
                    row(score.item, detail: detail(of: score)) {
                        Text(Opinions.text(score.value))
                            .font(.headline.monospacedDigit())
                            .foregroundStyle(Color.appTint)
                    }
                }
            }
        }
    }

    /// A rating of what the chosen library holds; every one with no library chosen.
    private func inLibrary(_ item: Opinions.Item) -> Bool {
        appState.libraryFilter?.holds(item) ?? true
    }

    private func sortedScores() -> [Opinions.Given] {
        let shown = opinions.givenScores().filter { matches($0.item) && inLibrary($0.item) }
        switch order {
        case .newest: return shown
        case .highest: return shown.sorted { $0.value != $1.value ? $0.value > $1.value : $0.at > $1.at }
        case .lowest: return shown.sorted { $0.value != $1.value ? $0.value < $1.value : $0.at > $1.at }
        case .name: return shown.sorted { $0.item.title.localizedCaseInsensitiveCompare($1.item.title) == .orderedAscending }
        }
    }

    /// When it was given, and what it was before if it changed.
    private func detail(of score: Opinions.Given) -> String {
        var parts = [subtitle(score.item), score.at.formatted(date: .abbreviated, time: .omitted)]
        let earlier = opinions.said(.score, about: score.item.subject).dropLast().compactMap(\.score)
        if let before = earlier.last, Opinions.tenth(before) != score.value {
            parts.append("was \(Opinions.text(before))")
        }
        return parts.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    // MARK: - Notes

    @ViewBuilder
    private var noteRows: some View {
        let notes = opinions.givenNotes().filter {
            inLibrary($0.item) && (matches($0.item) || $0.text.localizedCaseInsensitiveContains(query))
        }
        if notes.isEmpty {
            Text(query.isEmpty ? "No notes yet. A note left on a song, album or artist is listed here." : "No note matches.")
                .foregroundStyle(.secondary)
        } else {
            Section("\(notes.count) notes") {
                ForEach(notes, id: \.item.subject) { note in
                    VStack(alignment: .leading, spacing: 6) {
                        row(note.item, detail: [subtitle(note.item), note.at.formatted(date: .abbreviated, time: .omitted)]
                            .filter { !$0.isEmpty }.joined(separator: " · ")) { EmptyView() }
                        Text(note.text)
                            .font(.callout)
                            .textSelection(.enabled)
                        let edits = opinions.said(.note, about: note.item.subject).count
                        if edits > 1 {
                            Text("Changed \(edits - 1) \(edits == 2 ? "time" : "times"); every version is kept.")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }

    // MARK: - Rows

    private func row(_ item: Opinions.Item, detail: String, @ViewBuilder trailing: () -> some View) -> some View {
        let content = HStack(spacing: Metrics.itemSpacing) {
            ArtworkImage(id: item.coverArt, size: .thumb, cornerRadius: item.about == .artist ? 22 : 4, fallbackText: item.title)
                .frame(width: 44, height: 44)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title).lineLimit(1)
                Text(detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
            trailing()
        }
        return Group {
            if let destination = destination(of: item) {
                NavigationLink(value: destination) { content }
            } else {
                content
            }
        }
    }

    /// The album a song is on, the album, the artist.
    private func destination(of item: Opinions.Item) -> Destination? {
        switch item.about {
        case .song:
            guard let albumID = item.albumID else { return nil }
            return .album(AlbumRef(id: albumID, name: item.album ?? item.title, artist: item.artist, coverArt: item.coverArt))
        case .album:
            return .album(AlbumRef(id: item.id, name: item.title, artist: item.artist, coverArt: item.coverArt))
        case .artist:
            return .artist(ArtistRef(id: item.id, name: item.title, coverArt: item.coverArt))
        }
    }

    private func subtitle(_ item: Opinions.Item) -> String {
        switch item.about {
        case .song: return [item.artist, item.album].compactMap { $0 }.joined(separator: " — ")
        case .album: return item.artist ?? "Album"
        case .artist: return "Artist"
        }
    }

    private func matches(_ item: Opinions.Item) -> Bool {
        if let about, item.about != about { return false }
        guard !query.isEmpty else { return true }
        return item.title.localizedCaseInsensitiveContains(query)
            || (item.artist ?? "").localizedCaseInsensitiveContains(query)
            || (item.album ?? "").localizedCaseInsensitiveContains(query)
    }
}

/// The export, as a CSV file the share sheet can save or send.
struct ExportedRatings: Transferable {
    let text: String

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(exportedContentType: .commaSeparatedText) { export in
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("Ratings and Notes.csv")
            try Data(export.text.utf8).write(to: url, options: .atomic)
            return SentTransferredFile(url)
        }
    }
}
