import SwiftUI

struct ShareTransitionView: View {
    @Environment(ArtworkStore.self) private var artwork
    @Environment(\.dismiss) private var dismiss

    private struct Choice: Identifiable {
        let id: String
        let pair: TransitionPair
        let from: ClipSong
        let into: ClipSong

        init?(_ when: String, _ pair: TransitionPair?) {
            guard let pair else { return nil }
            id = when
            self.pair = pair
            from = pair.outgoing()
            into = pair.incoming()
        }

        var title: String { "\(from.title) into \(into.title)" }
    }

    private struct Made {
        let file: URL
        let title: String
        let picture: Image
    }

    @State private var choices: [Choice]?
    @State private var making: Choice?
    @State private var progress = 0.0
    @State private var made: Made?
    @State private var failure: String?

    var body: some View {
        NavigationStack {
            Group {
                if let made {
                    finished(made)
                } else if let making {
                    waiting(making)
                } else if let choices, choices.isEmpty {
                    ContentUnavailableView(
                        "Nothing to Share Yet",
                        systemImage: "square.and.arrow.up",
                        description: Text("A transition needs two songs: one playing and one after it.")
                    )
                } else {
                    list(choices ?? [])
                }
            }
            .navigationTitle("Share a Transition")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Done") { dismiss() }
                }
            }
        }
        .task { await load() }
        .task(id: making?.id) {
            if let making { await make(making) }
        }
        .onDisappear {
            if let made { try? FileManager.default.removeItem(at: made.file) }
        }
    }

    private func list(_ choices: [Choice]) -> some View {
        List {
            ForEach(choices) { choice in
                Section(choice.id) {
                    Button { making = choice } label: { row(choice) }
                        .buttonStyle(.plain)
                }
            }
            if let failure {
                Section { Text(failure).foregroundStyle(.secondary) }
            }
        }
    }

    private func row(_ choice: Choice) -> some View {
        HStack(spacing: 12) {
            cover(choice.from)
            cover(choice.into)
            VStack(alignment: .leading, spacing: 2) {
                Text(choice.from.title).lineLimit(1)
                Text("into \(choice.into.title)").lineLimit(1).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
    }

    private func cover(_ song: ClipSong) -> some View {
        ArtworkImage(id: song.coverArt, size: .thumb, cornerRadius: 6, fallbackText: song.title)
            .frame(width: 48, height: 48)
    }

    private func waiting(_ choice: Choice) -> some View {
        VStack(spacing: 16) {
            Text(choice.title).font(.headline).multilineTextAlignment(.center)
            ProgressView(value: progress)
            Text("Making the video\u{2026}").foregroundStyle(.secondary)
        }
        .padding(32)
    }

    private func finished(_ made: Made) -> some View {
        VStack(spacing: 24) {
            made.picture
                .resizable()
                .scaledToFit()
                .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusCard))
            ShareLink(item: made.file, preview: SharePreview(made.title, image: made.picture)) {
                Label("Share", systemImage: "square.and.arrow.up")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
        }
        .padding(24)
    }

    private func load() async {
        let pairs = await Task.detached { shareableTransitions() }.value
        choices = [Choice("Just Heard", pairs.last), Choice("Coming Up", pairs.coming)].compactMap(\.self)
    }

    private func make(_ choice: Choice) async {
        progress = 0
        failure = nil
        let covers = [
            ClipCover(await artwork.image(for: choice.from.coverArt, size: .full)),
            ClipCover(await artwork.image(for: choice.into.coverArt, size: .full)),
        ]
        let name = choice.title.replacingOccurrences(of: "/", with: "-")
        let file = FileManager.default.temporaryDirectory.appending(path: "\(name).mp4")
        let pair = choice.pair
        let (told, tell) = AsyncStream.makeStream(of: Double.self, bufferingPolicy: .bufferingNewest(1))
        let work = Task.detached(priority: .userInitiated) {
            defer { tell.finish() }
            let clip = try pair.record(
                outgoingCover: covers[0],
                incomingCover: covers[1],
                letters: SystemLettering()
            )
            try await TransitionMovie.write(clip, to: file) { tell.yield($0) }
            return TransitionMovie.picture(clip, at: clip.frames() / 2)
        }
        await withTaskCancellationHandler {
            for await part in told { progress = part }
            do {
                guard let picture = try await work.value else { throw TransitionMovie.Failure.picture }
                made = Made(file: file, title: choice.title, picture: Image(decorative: picture, scale: 1))
            } catch {
                failure = (error as? ClipError)?.why ?? error.localizedDescription
                making = nil
            }
        } onCancel: {
            work.cancel()
        }
    }
}

private extension ClipError {
    var why: String {
        switch self {
        case .Failed(let why): why
        }
    }
}
