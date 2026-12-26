import SwiftUI

@MainActor
@Observable
final class PlaylistSuggester {
    private(set) var suggestions = PlaylistSuggestions()
    @ObservationIgnored private var isAsking = false

    func playlistLoaded(_ songs: [Song], takesSongs: Bool, appState: AppState) async {
        suggestions.leaveOut(songs)
        guard takesSongs, suggestions.hasRunShort, !isAsking else { return }
        isAsking = true
        defer { isAsking = false }
        let near = await appState.sonic.similarInTurn(
            to: PlaylistSuggestions.addedLast(in: songs), ofEach: PlaylistSuggestions.askedOfEach
        )
        let inScope = await appState.radio.keeping(near ?? [], in: appState.scope.scope)
        suggestions = PlaylistSuggestions(near: inScope, playlist: songs)
    }

    func add(_ song: Song, to playlist: Playlist, store: PlaylistStore) {
        withAnimation { suggestions.leaveOut([song]) }
        Task { await store.add([song], to: playlist) }
    }
}

struct PlaylistSuggestionsSection: View {
    @Environment(PlaylistStore.self) private var store

    let suggester: PlaylistSuggester
    let playlist: Playlist

    var body: some View {
        let songs = suggester.suggestions.shown
        if !songs.isEmpty {
            Section {
                ForEach(Array(songs.enumerated()), id: \.element.id) { index, song in
                    PlayableSongRow(
                        songs: songs, index: index, source: "Suggestions",
                        onAdd: { suggester.add(song, to: playlist, store: store) }
                    )
                }
            } header: {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Suggestions")
                        .font(.headline)
                    Text("From your library, like the songs added last")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .textCase(nil)
            }
        }
    }
}
