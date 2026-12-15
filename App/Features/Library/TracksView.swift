import SwiftUI

/// Plexamp's Tracks: every song in the library, a page at a time.
///
/// Subsonic has no "list all songs" call; Navidrome answers `search3` with an empty query
/// with everything, paged, which is what clients that sync a whole library use. Tapping a
/// track plays the loaded list from there; the shuffle button is Library Radio, which
/// reaches the whole library rather than the pages loaded so far.
struct TracksView: View {
    @Environment(AppState.self) private var appState
    @Environment(LibraryScopeStore.self) private var scope

    @State private var loadedGeneration: Int?
    @State private var songs: [Song] = []
    /// The songs the instrumental filter keeps, of those loaded: what the list shows.
    @State private var kept: [Song] = []
    @State private var canLoadMore = true
    @State private var isLoading = false
    /// Bumped by a reload, so a page still coming for the old folder is dropped. See
    /// `AlbumListView.reload`.
    @State private var generation = 0
    /// Rows the server has sent, for the next page's offset: `songs` holds one of each
    /// recording, the two library folders having most songs twice.
    @State private var fetched = 0

    private let pageSize = 200

    var body: some View {
        List {
            Group {
                ForEach(kept.indices, id: \.self) { index in
                    PlayableSongRow(songs: kept, index: index, source: "Tracks")
                }

                if canLoadMore, !songs.isEmpty {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .task { await loadMore() }
                }
            }
            .clearRow()
        }
        .listStyle(.plain)
        .navigationTitle("Tracks")
        .playerClearance()
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    appState.stations.play(.library)
                } label: {
                    Image(systemName: "shuffle")
                }
                .accessibilityLabel("Shuffle all tracks")
            }
        }
        .overlay {
            if songs.isEmpty {
                if isLoading {
                    ProgressView()
                } else {
                    ContentUnavailableView(
                        "No tracks listed",
                        systemImage: "music.note.list",
                        description: Text("This server does not list every track at once. Albums and Artists still have them all.")
                    )
                }
            }
        }
        .task(id: scope.generation) {
            // Only for a new library, not each time the screen comes back into view: that
            // emptied the list and lost how far it had been scrolled.
            guard loadedGeneration != scope.generation else { return }
            generation += 1
            songs = []
            kept = []
            fetched = 0
            canLoadMore = true
            isLoading = false
            await loadMore()
            if !Task.isCancelled { loadedGeneration = scope.generation }
        }
    }

    private func loadMore() async {
        guard !isLoading, canLoadMore else { return }
        isLoading = true
        let started = generation
        defer { if started == generation { isLoading = false } }

        let fetchedPage = (try? await appState.client.search(
            query: "",
            artistCount: 0,
            albumCount: 0,
            songCount: pageSize,
            songOffset: fetched,
            scope: scope.scope
        ))?.songs

        // Cancelled by a newer load, or failed: neither is the end of the list, which
        // the next appearance of the sentinel asks for again.
        guard started == generation, !Task.isCancelled, let page = fetchedPage else { return }
        fetched += page.count
        songs = SearchRanking.oneOfEach(songs + page)
        let keeps = Set(keptSongIds(songIds: songs.map(\.id)))
        kept = songs.filter { keeps.contains($0.id) }
        canLoadMore = page.count == pageSize
    }
}
