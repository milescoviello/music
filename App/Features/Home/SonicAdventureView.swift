import SwiftUI

/// Plexamp's Sonic Adventure: pick where to end up, and the queue finds a way there from
/// the track you started on.
struct SonicAdventureView: View {
    @Environment(AppState.self) private var appState
    @Environment(LibraryScopeStore.self) private var scope
    @Environment(StationService.self) private var stations
    @Environment(\.dismiss) private var dismiss

    let start: Song

    @State private var query = ""
    @State private var results: [Song] = []
    @State private var building: Song?

    var body: some View {
        List {
            Group {
                Section {
                    SongRow(song: start, style: .withArtwork)
                } header: {
                    Text("From")
                } footer: {
                    Text("""
                    Plexamp walks a map of how tracks sound. Navidrome has no such map, so the \
                    way is found through what your server considers related to each end: \
                    tracks near the start, then near both, then near the destination.
                    """)
                }

                Section("To") {
                    ForEach(results) { song in
                        Button {
                            go(to: song)
                        } label: {
                            HStack {
                                SongRow(song: song, style: .withArtwork)
                                if building?.id == song.id { ProgressView() }
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(building != nil)
                    }
                }
            }
            .glassRow()
        }
        .navigationTitle("Sonic Adventure")
        .searchable(text: $query, prompt: "Where to?")
        .searchInputAsTyped()
        .task(id: query) { await search() }
        .playerClearance()
    }

    private func search() async {
        let text = query.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else {
            results = []
            return
        }
        try? await Task.sleep(for: .milliseconds(250))
        guard !Task.isCancelled else { return }
        let found = try? await appState.client.search(
            query: text, artistCount: 0, albumCount: 0, songCount: 30, scope: scope.scope
        )
        results = (found?.songs ?? []).filter { $0.id != start.id }
    }

    private func go(to end: Song) {
        building = end
        Task {
            await stations.playAdventure(from: start, to: end)
            building = nil
            dismiss()
        }
    }
}
