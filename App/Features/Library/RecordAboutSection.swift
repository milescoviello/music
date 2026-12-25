import SwiftUI

struct RecordAboutSection: View {
    let about: SongAbout
    let kind: RecordKind
    let title: String
    var byline: String?

    @State private var isExpanded = false
    @State private var showsSources = false

    var body: some View {
        if let preview = about.preview(of: kind) {
            VStack(alignment: .leading, spacing: 6) {
                Text(preview.text)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(isExpanded ? nil : 5)
                HStack(spacing: 16) {
                    Button(isExpanded ? "Less" : "More") {
                        withAnimation { isExpanded.toggle() }
                    }
                    if about.hasSources {
                        Button("Sources") { showsSources = true }
                    }
                    AboutFlagButton(about: about, kind: kind.aboutKind, title: title, artist: byline, compact: true)
                }
                .font(.subheadline.weight(.medium))
                .buttonStyle(.borderless)
                Text(preview.credit)
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }
            .sheet(isPresented: $showsSources) {
                RecordAboutSheet(about: about, kind: kind, title: title, byline: byline)
            }
        }
    }
}

struct RecordAboutSheet: View {
    @Environment(\.dismiss) private var dismiss

    let about: SongAbout
    let kind: RecordKind
    let title: String
    var byline: String?

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(title)
                            .font(.title2.weight(.bold))
                        if let byline, !byline.isEmpty {
                            Text(byline)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                        if kind == .album, let released = about.releasedLine {
                            Text(released)
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                        }
                    }
                    if let summary = about.summary, let preview = about.preview(of: kind) {
                        AboutSummaryCard(heading: kind == .album ? "What it's about" : "Who they are",
                                         text: summary.text, credit: preview.credit)
                    }
                    AboutBackground(sections: about.sections)
                    AboutLinks(links: about.links)
                    AboutFlagButton(about: about, kind: kind.aboutKind, title: title, artist: byline)
                }
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
            }
            .navigationTitle(kind == .album ? "About This Album" : "About This Artist")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }
}

struct AboutSummaryCard: View {
    let heading: String
    let text: String
    let credit: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            AboutHeading(title: heading)
            Text(text)
                .font(.body)
            Text(credit)
                .font(.caption)
                .foregroundStyle(.tertiary)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }
}

struct AboutBackground: View {
    let sections: [SongAbout.Section]

    var body: some View {
        if !sections.isEmpty {
            VStack(alignment: .leading, spacing: 18) {
                AboutHeading(title: "Background")
                ForEach(sections) { section in
                    VStack(alignment: .leading, spacing: 4) {
                        Text("\(section.source) · \(section.heading)")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Text(section.text)
                            .font(.callout)
                    }
                }
            }
        }
    }
}

struct AboutLinks: View {
    let links: [SongAbout.Link]

    var body: some View {
        if !links.isEmpty {
            // In a row while they fit; a summary's own sources can make five, which go one under another.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 18) { buttons }
                VStack(alignment: .leading, spacing: 10) { buttons }
            }
        }
    }

    private var buttons: some View {
        ForEach(links) { link in
            if let address = link.url, let url = URL(string: address) {
                Link(destination: url) {
                    Label(link.name, systemImage: "arrow.up.right.square")
                }
                .font(.subheadline)
            }
        }
    }
}

struct AboutFlagButton: View {
    @Environment(AppState.self) private var appState

    let about: SongAbout
    let kind: AboutKind
    let title: String
    var artist: String?
    var compact = false

    @State private var asksNote = false
    @State private var asksUnflag = false
    @State private var note = ""
    @State private var sending = false
    @State private var failed = false

    private var flag: SongAbout.Flag? { appState.sonic.flag(on: about, kind: kind) }

    var body: some View {
        Group {
            if compact {
                Button {
                    if flag == nil { asksNote = true } else { asksUnflag = true }
                } label: {
                    Label(flag == nil ? "Flag" : "Flagged", systemImage: flag == nil ? "flag" : "flag.fill")
                }
                .tint(flag == nil ? nil : .orange)
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    if let flag {
                        HStack(spacing: 14) {
                            Label("Flagged for a fix", systemImage: "flag.fill")
                                .foregroundStyle(.orange)
                            Button("Unflag") { asksUnflag = true }
                        }
                        if !flag.note.isEmpty {
                            Text("\u{201C}\(flag.note)\u{201D}")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        Button { asksNote = true } label: {
                            Label("Flag for a fix", systemImage: "flag")
                        }
                        Text("Wrong, thin or off? Flag it and Claude rewrites it from its sources.")
                            .font(.caption)
                            .foregroundStyle(.tertiary)
                    }
                    if failed {
                        Text("Couldn't reach the music server. Try again.")
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }
                .font(.subheadline)
            }
        }
        .disabled(sending)
        .alert("Flag for a fix", isPresented: $asksNote) {
            TextField("What's wrong? (optional)", text: $note)
            Button("Flag") { send(clear: false) }
            Button("Cancel", role: .cancel) { note = "" }
        } message: {
            Text("Claude rewrites flagged summaries from their sources.")
        }
        .alert("Take the flag back?", isPresented: $asksUnflag) {
            Button("Unflag") { send(clear: true) }
            Button("Keep", role: .cancel) {}
        }
    }

    private func send(clear: Bool) {
        sending = true
        failed = false
        let note = clear ? "" : note
        Task {
            let sent = await appState.sonic.flagAbout(about, kind: kind, title: title, artist: artist, note: note,
                                                      clear: clear)
            sending = false
            failed = !sent
            if sent { self.note = "" }
        }
    }
}

struct AboutHeading: View {
    let title: String

    var body: some View {
        Text(title.uppercased())
            .font(.caption.weight(.bold))
            .foregroundStyle(.secondary)
    }
}
