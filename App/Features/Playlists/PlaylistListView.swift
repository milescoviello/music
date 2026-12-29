import PhotosUI
import SwiftUI

struct PlaylistListView: View {
    @Environment(AppState.self) private var appState
    @Environment(PlaylistStore.self) private var store
    @Environment(DownloadCenter.self) private var downloads

    @State private var isCreating = false
    @State private var editing: Playlist?
    @State private var deleting: Playlist?

    private var playlists: [Playlist] { store.shown }
    private var isLoading: Bool { store.isLoading || store.isCutting }

    private var arrangement: PlaylistArrangement { appState.playlistArrangement }

    @State private var isArranging = false

    var body: some View {
        let split = arrangement.arranged(playlists)
        List {
            Group {
                if !split.pinned.isEmpty {
                    Section("Pinned") {
                        ForEach(split.pinned) { playlist in
                            row(playlist)
                        }
                        .onMove { arrangement.movePinned(from: $0, to: $1, shown: split.pinned) }
                    }
                }

                Section {
                    ForEach(split.rest) { playlist in
                        row(playlist)
                    }
                    .onMove { arrangement.moveRest(from: $0, to: $1, shown: split.rest) }
                } header: {
                    if !split.pinned.isEmpty { Text("Playlists") }
                } footer: {
                    if !playlists.isEmpty, store.held != nil {
                        Text("Playlists with a song from this library, and empty ones.")
                    }
                }
            }
            .clearRow()
        }
        .listStyle(.plain)
        .playerClearance()
        .navigationTitle("Playlists")
        .environment(\.editMode, .constant(isArranging ? .active : .inactive))
        .toolbar {
            ToolbarItem(placement: .topBarLeading) {
                Button(isArranging ? "Done" : "Edit") {
                    withAnimation { isArranging.toggle() }
                }
                .disabled(playlists.count < 2)
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Picker("Sort", selection: Binding(
                        get: { arrangement.sort },
                        set: { arrangement.sort = $0 }
                    )) {
                        ForEach(PlaylistArrangement.Sort.allCases) { sort in
                            Text(sort.title).tag(sort)
                        }
                    }
                } label: {
                    Label(arrangement.sort.title, systemImage: "arrow.up.arrow.down")
                }
                .accessibilityLabel("Sort playlists")
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button("New Playlist", systemImage: "plus") { isCreating = true }
                } label: {
                    Image(systemName: "plus")
                }
                .accessibilityLabel("New playlist")
            }
        }
        .sheet(isPresented: $isCreating) {
            NewPlaylistSheet(songs: [])
        }
        .sheet(item: $editing) { playlist in
            EditPlaylistSheet(playlist: playlist)
        }
        .confirmationDialog(
            deleting.map { "Delete “\($0.name)”?" } ?? "",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
            titleVisibility: .visible
        ) {
            Button("Delete Playlist", role: .destructive) {
                if let playlist = deleting {
                    Task { await store.delete(playlist) }
                }
                deleting = nil
            }
        } message: {
            Text("The songs stay in your library.")
        }
        .overlay {
            if isLoading, playlists.isEmpty { ProgressView() }
        }
        .overlay {
            if !isLoading, playlists.isEmpty {
                ContentUnavailableView(
                    "No Playlists",
                    systemImage: "music.note.list",
                    description: Text("Tap + to make one, or add songs from any list.")
                )
            }
        }
        .refreshable { await store.load() }
        .task { await store.refreshIfStale() }
        .onChange(of: appState.serverReturns) { Task { await store.load() } }
    }

    @ViewBuilder
    private func downloadItems(for playlist: Playlist) -> some View {
        if !downloads.hasDownload(group: playlist.id) {
            Button("Download", systemImage: "arrow.down.circle") {
                withSongs(playlist) { songs in
                    downloads.download(songs, groupID: playlist.id, groupName: playlist.name)
                }
            }
        } else {
            Button("Remove Download", systemImage: "trash", role: .destructive) {
                appState.playlistSync.stopSyncing(groupID: playlist.id)
                downloads.removeGroup(playlist.id)
            }
        }
    }

    private func withSongs(_ playlist: Playlist, _ action: @escaping @MainActor ([Song]) -> Void) {
        Task {
            let songs = await appState.playlistSongsToPlay(playlist.id)
            guard !songs.isEmpty else { return }
            action(songs)
        }
    }

    private func play(_ playlist: Playlist, shuffled: Bool = false) {
        Task {
            let songs = await appState.playlistSongsToPlay(playlist.id)
            guard !songs.isEmpty else { return }
            appState.player.play(
                songs: songs, startingAt: 0, source: playlist.name, shuffled: shuffled
            )
        }
    }

    private func row(_ playlist: Playlist) -> some View {
        NavigationLink(value: Destination.playlist(PlaylistRef(playlist))) {
            HStack(spacing: Metrics.itemSpacing) {
                ArtworkImage(
                    id: playlist.coverArt,
                    size: .thumb,
                    cornerRadius: Metrics.radiusThumb,
                    playlistID: playlist.id
                )
                .frame(width: Metrics.thumbPlaylist, height: Metrics.thumbPlaylist)

                VStack(alignment: .leading, spacing: 2) {
                    Text(playlist.name)
                        .lineLimit(1)
                    Text(subtitle(for: playlist))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .frame(minHeight: 64)
        }
        .swipeActions(edge: .leading, allowsFullSwipe: true) {
            Button {
                withAnimation { arrangement.togglePin(playlist) }
            } label: {
                if arrangement.isPinned(playlist) {
                    Label("Unpin", systemImage: "pin.slash")
                } else {
                    Label("Pin", systemImage: "pin")
                }
            }
            .tint(.orange)
        }
        .contextMenu {
            Button(
                arrangement.isPinned(playlist) ? "Unpin" : "Pin to Top",
                systemImage: arrangement.isPinned(playlist) ? "pin.slash" : "pin"
            ) {
                withAnimation { arrangement.togglePin(playlist) }
            }
            Divider()
            Button("Play", systemImage: "play.fill") { play(playlist) }
            Button("Shuffle", systemImage: "shuffle") {
                play(playlist, shuffled: true)
            }
            Divider()
            Button("Play Next", systemImage: "text.insert") {
                withSongs(playlist) { appState.player.playNext($0) }
            }
            if appState.player.canAddToUpNext {
                Button("Add to Up Next", systemImage: "list.bullet.indent") {
                    withSongs(playlist) { appState.player.addToUpNext($0) }
                }
            }
            Button("Add to Queue", systemImage: "text.append") {
                withSongs(playlist) { appState.player.append($0) }
            }
            Divider()
            downloadItems(for: playlist)
            Divider()
            Button("Rename…", systemImage: "pencil") { editing = playlist }
            Button("Delete", systemImage: "trash", role: .destructive) {
                deleting = playlist
            }
        }
    }

    private func subtitle(for playlist: Playlist) -> String {
        var parts: [String] = []
        if let count = playlist.songCount { parts.append("\(count) songs") }
        if let duration = playlist.duration { parts.append(duration.asLongDuration) }
        return parts.joined(separator: " · ")
    }

}

struct PlaylistDetailView: View {
    @Environment(AppState.self) private var appState
    @Environment(PlaylistStore.self) private var store
    @Environment(LibraryScopeStore.self) private var scope
    @Environment(PlaylistArtwork.self) private var artwork

    let playlist: PlaylistRef

    @State private var detail: PlaylistDetail?
    @State private var songs: [Song] = []
    @State private var places: [Int] = []

    private var arrangement: PlaylistArrangement { appState.playlistArrangement }
    private var order: SongOrder { arrangement.songOrder(of: playlist.id) }

    private var name: String {
        store.playlists.first(where: { $0.id == playlist.id })?.name ?? detail?.name ?? playlist.name
    }

    /// By song and repeat, not position: with positions, removing row 3 slides the last row away.
    private var keyedRows: [(key: String, index: Int)] {
        var seen: [String: Int] = [:]
        return songs.indices.map { index in
            let id = songs[index].id
            seen[id, default: 0] += 1
            return ("\(id)#\(seen[id]!)", index)
        }
    }
    @State private var selection = SongSelection()
    @State private var suggester = PlaylistSuggester()
    @State private var isPickingPhoto = false
    @State private var pickedItem: PhotosPickerItem?
    @State private var isReordering = false
    @State private var isWide = false

    /// Subsonic has no move, only append and remove by index.
    private func move(from offsets: IndexSet, to destination: Int) {
        guard let source = offsets.first, var detail else { return }
        // `destination` counts the list before the row was lifted out, as `insert_before` does.
        let shown = songs
        guard shown.indices.contains(source) else { return }
        let song = shown[source]
        let anchor = shown.indices.contains(destination) ? shown[destination] : nil

        detail.entry?.move(fromOffsets: offsets, toOffset: destination)
        self.detail = detail
        songs = detail.songs

        Task {
            await store.move(song, shownAt: source, before: anchor, shownAt: destination, in: playlist.id)
            await load()
        }
    }

    private func remove(at index: Int) {
        let song = songs.remove(at: index)
        let place = places.remove(at: index)
        places = places.map { $0 > place ? $0 - 1 : $0 }
        detail?.entry?.remove(at: place)
        Task {
            _ = await store.remove(song, shownAt: place, from: playlist.id)
            await load()
        }
    }

    /// Off the main thread: a smart playlist can be the whole library.
    private func show(_ fresh: PlaylistDetail) async {
        let order = order
        let shown = await Task.detached(priority: .userInitiated) { () -> (places: [Int], songs: [Song]) in
            let places = order.places(in: fresh)
            let songs = fresh.songs
            return (places, places.map { songs[$0] })
        }.value
        guard order == self.order else { return await show(fresh) }
        detail = fresh
        places = shown.places
        songs = shown.songs
    }

    var body: some View {
        HStack(spacing: 0) {
            if isWide {
                // Not a scroll view: its buttons would end up under the player bar.
                WideHeader {
                    cover
                        .shadow(radius: 12, y: 6)
                } below: {
                    headerWords
                }
                // No `playerClearance`: the system keeps the player bar's room here already.
                .frame(width: 360)
            }
            songList
        }
        .tracksFoldWidth($isWide)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                if isReordering {
                    Button("Done") { isReordering = false }
                } else {
                    CollectionDownloadButton(
                        songs: songs, groupID: playlist.id, groupName: name
                    )
                }
            }
            if !isReordering {
                ToolbarItem(placement: .topBarTrailing) {
                    SongOrderMenu(
                        order: Binding(get: { order }, set: { arrangement.setSongOrder($0, of: playlist.id) }),
                        hasDates: detail?.addedOrder != nil
                    )
                    .disabled(songs.count < 2)
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    QueueInsertItems(songs: songs)
                    Divider()
                    Button("Start Radio", systemImage: "dot.radiowaves.left.and.right") {
                        startRadio()
                    }
                    Button("Select Tracks", systemImage: "checkmark.circle") {
                        selection.begin()
                    }
                    Button("Reorder", systemImage: "line.3.horizontal") {
                        arrangement.setSongOrder(.own, of: playlist.id)
                        isReordering = true
                    }
                    Divider()
                    Button("Choose Photo…", systemImage: "photo") {
                        isPickingPhoto = true
                    }
                    if artwork.hasCustomImage(for: playlist.id) {
                        Button(
                            "Remove Photo",
                            systemImage: "photo.badge.exclamationmark",
                            role: .destructive
                        ) {
                            artwork.removeImage(for: playlist.id)
                        }
                    }
                    if let match = store.playlists.first(where: { $0.id == playlist.id }) {
                        Divider()
                        Button("Rename…", systemImage: "pencil") { editing = match }
                    }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
            }
        }
        .sheet(item: $editing, onDismiss: { Task { await load() } }) { EditPlaylistSheet(playlist: $0) }
        // A song added from the player, which is laid over this screen: it never comes back into view.
        .onChange(of: store.playlists.first(where: { $0.id == playlist.id }).map { "\($0.songCount ?? 0)\($0.changed ?? "")" }) {
            Task { await load() }
        }
        .safeAreaInset(edge: .bottom) {
            if selection.isActive {
                SelectionToolbar(selection: selection, all: songs, source: name)
            }
        }
        .toolbar {
            if selection.isActive {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Done") { selection.end() }
                }
            }
        }
        .photosPicker(
            isPresented: $isPickingPhoto,
            selection: $pickedItem,
            matching: .images,
            photoLibrary: .shared()
        )
        .task(id: pickedItem) {
            guard let pickedItem,
                  let data = try? await pickedItem.loadTransferable(type: Data.self)
            else { return }
            artwork.setImage(data: data, for: playlist.id)
            self.pickedItem = nil
        }
        .task { await load() }
        .onChange(of: appState.serverReturns) { Task { await load() } }
        .onChange(of: order) {
            guard let detail else { return }
            Task { await show(detail) }
        }
    }

    private var songList: some View {
        List {
            Group {
                if !isWide {
                    Section {
                        header
                            .listRowInsets(EdgeInsets())
                            .listRowBackground(Color.clear)
                            .listRowSeparator(.hidden)
                    }
                }

                // Indices, not `Array(songs.enumerated())`, which copies every song on each redraw.
                ForEach(keyedRows, id: \.key) { row in
                    let index = row.index
                    PlayableSongRow(
                        songs: songs, index: index, source: name, selection: selection,
                        onRemove: { remove(at: index) }
                    )
                }
                .onMove { offsets, destination in
                    move(from: offsets, to: destination)
                }

                if let writable, !isReordering, !selection.isActive {
                    PlaylistSuggestionsSection(suggester: suggester, playlist: writable)
                }
            }
            .clearRow()
        }
        .listStyle(.plain)
        .playerClearance()
        .environment(\.editMode, .constant(isReordering ? .active : .inactive))
        .collapsingTitle(name)
    }

    private var header: some View {
        VStack(spacing: Metrics.headerToContent) {
            cover
                .frame(maxWidth: Metrics.detailArtwork)
                .shadow(radius: 12, y: 6)
            headerWords
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, Metrics.gutter)
    }

    private var cover: some View {
        ArtworkImage(
            id: detail?.coverArt ?? playlist.coverArt,
            size: .full,
            cornerRadius: Metrics.radiusHeader,
            playlistID: playlist.id,
            fallbackText: name
        )
        .aspectRatio(1, contentMode: .fit)
    }

    private var headerWords: some View {
        VStack(spacing: Metrics.headerToContent) {
            VStack(spacing: 4) {
                Text(name)
                    .font(.title2.weight(.bold))
                    .multilineTextAlignment(.center)

                if let comment = detail?.comment, !comment.isEmpty {
                    Text(comment)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }

                if !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
            }

            PlayShuffleButtons(
                onPlay: {
                    appState.player.play(songs: playable, startingAt: 0, source: name)
                },
                onShuffle: {
                    appState.player.play(
                        songs: playable, startingAt: 0, source: name, shuffled: true
                    )
                }
            )
            .padding(.horizontal, Metrics.gutter)
        }
    }

    @State private var editing: Playlist?

    private var writable: Playlist? { store.writable.first { $0.id == playlist.id } }
    @State private var isSaved = false
    private var playable: [Song] { isSaved ? appState.playableHere(songs) : songs }

    private func startRadio() {
        guard let seed = songs.randomElement() else { return }
        Task {
            let mix = await appState.radio.mix(seed: seed, scope: scope.scope)
            appState.startRadio(
                named: "\(name) Radio", songs: mix,
                station: .radio(seedIDs: songs.map(\.id), title: "\(name) Radio")
            )
        }
    }

    private var subtitle: String {
        var parts: [String] = []
        if let count = detail?.songCount { parts.append("\(count) songs") }
        if let duration = detail?.duration { parts.append(duration.asLongDuration) }
        return parts.joined(separator: " · ")
    }

    private func load() async {
        let id = playlist.id
        if detail == nil, let saved = await appState.savedPlaylist(id) {
            await show(saved)
            isSaved = true
        }
        let (fresh, saved) = await appState.playlist(id)
        if let fresh {
            await show(fresh)
            isSaved = saved
            await suggester.playlistLoaded(fresh.songs, takesSongs: writable != nil && !saved, appState: appState)
        }
    }
}
