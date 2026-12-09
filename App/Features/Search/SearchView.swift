import SwiftUI

struct SearchView: View {
    @Environment(AppState.self) private var appState
    @Environment(LibraryScopeStore.self) private var scope

    @State private var query = ""
    @State private var outcome: SearchService.Outcome?
    @State private var isSearching = false
    /// The last search reached neither the query nor its correction: offline, or the
    /// server is down. Said so, rather than shown as an empty list.
    @State private var failed = false
    @State private var genres: [Genre] = []
    /// Unfolded and wide (`FoldShape`): the results in two columns.
    @State private var isWide = false
    /// Unfolded and wide, each list's own top inset, without the margin added to line them
    /// up (`resultColumn`): the left one, under the search field, started 22 pt lower.
    @State private var columnInsets: [Side: CGFloat] = [:]

    private enum Side { case left, right, only }
    /// Bound so that opening a result can be noticed: that is when a search is worth
    /// keeping in Recent.
    @State private var path = NavigationPath()
    /// The library; YouTube, for music videos; or Soulseek, for songs and albums the
    /// library does not have, to get.
    @State private var source = Source.library

    enum Source: Hashable { case library, youtube, soulseek }

    private var results: SearchResult3? { outcome?.results }

    private let genreColumns = [
        GridItem(.flexible(), spacing: Metrics.itemSpacing),
        GridItem(.flexible(), spacing: Metrics.itemSpacing),
    ]

    var body: some View {
        NavigationStack(path: $path) {
            Group {
                if source == .youtube {
                    YouTubeResultsView(query: query, onUse: recordQuery)
                } else if source == .soulseek {
                    CatalogResultsView(query: query, onUse: recordQuery)
                } else if query.isEmpty {
                    idleState
                } else if failed, !isSearching {
                    ContentUnavailableView {
                        Label("Can’t Reach the Server", systemImage: "wifi.exclamationmark")
                    } description: {
                        Text("Search needs the server. Downloads are in Library.")
                    }
                } else if let outcome, outcome.isOffline, outcome.isEmpty, !isSearching {
                    ContentUnavailableView {
                        Label("Can’t Reach the Server", systemImage: "wifi.exclamationmark")
                    } description: {
                        Text("Nothing downloaded matches “\(query)”.")
                    }
                } else if let outcome, outcome.isEmpty, !isSearching {
                    // The one moment a request button is genuinely useful: you have just
                    // established that the library does not have this.
                    ContentUnavailableView {
                        Label("No Results", systemImage: "magnifyingglass")
                    } description: {
                        Text("Nothing in your library matches “\(query)”.")
                    } actions: {
                        if appState.grab.isAvailable {
                            Button("Find It on Soulseek", systemImage: "arrow.down.circle") {
                                source = .soulseek
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
                } else {
                    resultsList
                }
            }
            .navigationTitle("Search")
            .topBar { sourcePicker }
            .musicDestinations()
            .pageBackdrop()
            .offlineBanner()
            .searchable(
                text: $query,
                placement: .navigationBarDrawer(displayMode: .always),
                prompt: "Artists, Albums, Songs"
            )
            .searchInputAsTyped()
            .onSubmit(of: .search) {
                appState.recentSearches.record(query)
            }
            .scrollDismissesKeyboard(.immediately)
            .task(id: SearchKey(query: query, scope: scope.generation, source: source)) {
                // YouTube's side searches for itself; the library is left alone meanwhile.
                guard source == .library else { return }
                await search()
            }
            // Asked while the server answered nothing: asked again once it answers, at whichever
            // of its addresses, rather than left saying it can't be reached.
            .onChange(of: appState.serverReturns) {
                guard source == .library, !query.isEmpty, failed || outcome?.isOffline == true else { return }
                Task { await search() }
            }
            // Fetches the words that put a misspelled search right, if this phone does not
            // have them yet or they are a day old.
            .task { appState.search.prepare() }
            #if targetEnvironment(simulator)
            // The Duo look's pictures of the results (duo-look.yml).
            .task {
                if query.isEmpty, let typed = ProcessInfo.processInfo.environment["MUSIC_SEARCH"] { query = typed }
            }
            #endif
            .onChange(of: path.count) { old, new in
                if old == 0, new > 0 { appState.recentSearches.record(query) }
            }
            .task(id: scope.generation) {
                genres = ((try? await appState.client.genres(scope: scope.scope)) ?? [])
                    .sorted { ($0.albumCount ?? 0) > ($1.albumCount ?? 0) }
            }
        }
    }

    /// Genres belong here rather than on Home: a genre is a lookup facet, not a
    /// recommendation.
    private var idleState: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Metrics.headerToContent) {
                if !appState.recentSearches.terms.isEmpty {
                    HStack {
                        Text("Recent")
                            .font(.title3.weight(.semibold))
                        Spacer()
                        Button("Clear") { appState.recentSearches.clear() }
                            .font(.footnote)
                    }
                    .padding(.horizontal, Metrics.gutter)

                    VStack(spacing: 0) {
                        ForEach(appState.recentSearches.terms, id: \.self) { term in
                            Button {
                                query = term
                            } label: {
                                HStack(spacing: Metrics.itemSpacing) {
                                    Image(systemName: "clock.arrow.circlepath")
                                        .foregroundStyle(.tertiary)
                                    Text(term)
                                        .lineLimit(1)
                                    Spacer()
                                }
                                .contentShape(Rectangle())
                                .padding(.vertical, 10)
                                .padding(.horizontal, Metrics.gutter)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }

                Text("Browse Genres")
                    .font(.title3.weight(.semibold))
                    .padding(.horizontal, Metrics.gutter)

                LazyVGrid(columns: genreColumns, spacing: Metrics.itemSpacing) {
                    ForEach(genres.prefix(30)) { genre in
                        NavigationLink(value: Destination.genre(genre.value)) {
                            Text(genre.value)
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(.white)
                                .lineLimit(2)
                                .frame(maxWidth: .infinity, minHeight: 72)
                                .padding(.horizontal, 8)
                                .background(GenreTint.fill(for: genre.value), in: RoundedRectangle(
                                    cornerRadius: Metrics.radiusCard, style: .continuous
                                ))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, Metrics.gutter)

                Text("Browse by Decade")
                    .font(.title3.weight(.semibold))
                    .padding(.horizontal, Metrics.gutter)
                    .padding(.top, Metrics.itemSpacing)

                // Fixed rather than derived: the library runs 1963 to 2025, so every one
                // of these has records behind it, and asking the server which decades
                // exist would be seven requests to render a row of chips.
                ScrollView(.horizontal) {
                    HStack(spacing: Metrics.itemSpacing) {
                        ForEach(Array(stride(from: 1960, through: 2020, by: 10)), id: \.self) { start in
                            NavigationLink(value: Destination.decade(start)) {
                                Text("\(String(start))s")
                                    .font(.subheadline.weight(.medium))
                                    .padding(.horizontal, 18)
                                    .frame(minHeight: 44)
                                    .background(.quaternary, in: Capsule())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.horizontal, Metrics.gutter)
                }
                .scrollIndicators(.hidden)
            }
            .padding(.vertical, Metrics.itemSpacing)
        }
    }

    private var resultsList: some View {
        let top = outcome.flatMap { $0.top ?? SearchRanking.topResult(for: $0.rankedFor, in: $0.results) }
        // The sections below without it, so it is not listed twice.
        let rest = results.map { SearchRanking.rest($0, after: top) }

        // The Linux search's order (chosen 11-12; the phone matches since 11-29): the top
        // result and the songs, then artists, albums, playlists and lyrics. Unfolded and
        // wide, the first two are one column and the rest the other (decided 11-30).
        return Group {
            if isWide {
                HStack(spacing: 0) {
                    resultColumn(.left) {
                        if hasNotices {
                            notices
                        }
                        leadingSections(top: top, rest: rest)
                    }
                    resultColumn(.right) {
                        trailingSections(rest: rest)
                    }
                }
            } else {
                resultColumn(.only) {
                    if hasNotices {
                        notices
                    }
                    leadingSections(top: top, rest: rest)
                    trailingSections(rest: rest)
                }
            }
        }
        .tracksFoldWidth($isWide)
        // Opening or playing a result is what records the search, in `onChange(of:
        // path.count)` and the song rows' `onPlay`. A tap gesture over the whole list did
        // it before, and it stopped album and artist rows opening at all: in a List those
        // open by row selection, which a tap gesture laid over the list takes first.
        .overlay {
            if isSearching, results == nil { ProgressView() }
        }
    }

    private func resultColumn<Content: View>(_ side: Side, @ViewBuilder _ content: () -> Content) -> some View {
        // Side by side, the two lists start level: the search field gives the list it takes
        // as its own more room above than the other, so the other is given the difference.
        // A list is measured only while it has no margin, so the margin cannot feed itself.
        let other: Side = side == .left ? .right : .left
        let margin = side == .only ? 0 : min(40, max(0, (columnInsets[other] ?? 0) - (columnInsets[side] ?? 0)))
        return List {
            Group {
                content()
            }
            .clearRow()
        }
        .listStyle(.plain)
        .contentMargins(.top, margin, for: .scrollContent)
        .onScrollGeometryChange(for: CGFloat.self) { $0.contentInsets.top } action: { _, inset in
            guard side != .only, margin == 0 else { return }
            if abs((columnInsets[side] ?? -1) - inset) > 0.5 { columnInsets[side] = inset }
        }
    }

    /// Any of `notices` to show: with none, the empty group is left out of the list rather
    /// than standing in front of the first section (the wide left column sat 22 pt low).
    private var hasNotices: Bool {
        guard let outcome else { return false }
        return outcome.isOffline || outcome.correction != nil || (outcome.isCorrectionOnly && appState.grab.isAvailable)
    }

    /// Offline, a corrected spelling, and the way to Soulseek when only the correction
    /// matched.
    @ViewBuilder
    private var notices: some View {
        if let outcome, outcome.isOffline {
            Label("Offline · showing what is downloaded", systemImage: "wifi.slash")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .listRowSeparator(.hidden)
        }

        if let outcome, let correction = outcome.correction {
            // Said, so a result that is not what was typed is not a mystery.
            Text(outcome.isCorrectionOnly
                ? "Showing results for “\(correction)”"
                : "Including results for “\(correction)”")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .listRowSeparator(.hidden)
        }

        if let outcome, outcome.isCorrectionOnly, appState.grab.isAvailable {
            // Nothing matched what was typed, so these are the library's nearest words
            // -- which for an artist not in the library ("nerio") is something else
            // entirely. Finding it has to stay a tap away, as it is under No Results.
            Button("Find “\(outcome.query)” on Soulseek", systemImage: "arrow.down.circle") {
                source = .soulseek
            }
        }
    }

    @ViewBuilder
    private func leadingSections(top: SearchRanking.TopResult?, rest: SearchResult3?) -> some View {
        if let top {
            Section("Top Result") {
                topResultRow(top)
            }
        }

        if let songs = rest?.songs, !songs.isEmpty {
            // Capped at 20, then played as that list: results past the cap are
            // not on screen, so queueing them would be a surprise.
            let visible = Array(songs.prefix(20))
            Section("Songs") {
                ForEach(Array(visible.enumerated()), id: \.element.id) { index, _ in
                    PlayableSongRow(songs: visible, index: index, source: "Search", onPlay: recordQuery)
                }
            }
        }
    }

    @ViewBuilder
    private func trailingSections(rest: SearchResult3?) -> some View {
        if let artists = rest?.artists, !artists.isEmpty {
            Section("Artists") {
                ForEach(artists.prefix(4)) { artist in
                    NavigationLink(value: Destination.artist(ArtistRef(artist))) {
                        HStack(spacing: Metrics.itemSpacing) {
                            ArtistArtwork(
                                id: artist.coverArt,
                                diameter: Metrics.thumbSmall,
                                initials: artist.name.monogram
                            )
                            Text(artist.name).lineLimit(1)
                        }
                    }
                }
            }
        }

        if let albums = rest?.albums, !albums.isEmpty {
            Section("Albums") {
                ForEach(albums.prefix(6)) { album in
                    NavigationLink(value: Destination.album(AlbumRef(album))) {
                        HStack(spacing: Metrics.itemSpacing) {
                            ArtworkImage(
                                id: album.coverArt,
                                size: .thumb,
                                cornerRadius: Metrics.radiusThumb
                            )
                            .frame(width: Metrics.thumbSmall, height: Metrics.thumbSmall)

                            VStack(alignment: .leading, spacing: 2) {
                                Text(album.name).lineLimit(1)
                                if let artist = album.artist {
                                    Text(artist)
                                        .font(.footnote)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                }
                            }
                        }
                    }
                    .albumFavorite(album)
                }
            }
        }

        let playlists = matchingPlaylists
        if !playlists.isEmpty {
            Section("Playlists") {
                ForEach(playlists.prefix(4)) { playlist in
                    NavigationLink(value: Destination.playlist(PlaylistRef(playlist))) {
                        HStack(spacing: Metrics.itemSpacing) {
                            ArtworkImage(id: playlist.coverArt, size: .thumb, cornerRadius: Metrics.radiusThumb)
                                .frame(width: Metrics.thumbSmall, height: Metrics.thumbSmall)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(playlist.name).lineLimit(1)
                                if let count = playlist.songCount {
                                    Text("\(count) songs").font(.footnote).foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                }
            }
        }

        if let lyrics = outcome?.lyrics, !lyrics.isEmpty {
            Section("Lyrics") {
                ForEach(lyrics) { match in
                    lyricRow(match)
                }
            }
        }
    }

    /// Playlists are not part of `search3`, so they are matched here, from the list the
    /// app already has.
    private var matchingPlaylists: [Playlist] {
        let wanted = query.trimmingCharacters(in: .whitespaces)
        guard wanted.count >= 2 else { return [] }
        return appState.playlistStore.playlists.filter { $0.name.localizedCaseInsensitiveContains(wanted) }
    }

    /// Plexamp's Top Result: bigger than the rows below, and a tap away from playing.
    @ViewBuilder
    private func topResultRow(_ top: SearchRanking.TopResult) -> some View {
        switch top {
        case let .artist(artist):
            NavigationLink(value: Destination.artist(ArtistRef(artist))) {
                HStack(spacing: Metrics.itemSpacing) {
                    ArtistArtwork(id: artist.coverArt, diameter: 72, initials: artist.name.monogram)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(artist.name).font(.title3.weight(.semibold)).lineLimit(1)
                        Text("Artist").font(.footnote).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button {
                        appState.stations.play(.artistMix(ids: [artist.id], names: [artist.name]))
                    } label: {
                        Image(systemName: "dot.radiowaves.left.and.right")
                            .font(.title3)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Play \(artist.name) Radio")
                }
            }
        case let .album(album):
            NavigationLink(value: Destination.album(AlbumRef(album))) {
                HStack(spacing: Metrics.itemSpacing) {
                    ArtworkImage(id: album.coverArt, size: .thumb, cornerRadius: Metrics.radiusThumb)
                        .frame(width: 72, height: 72)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(album.name).font(.title3.weight(.semibold)).lineLimit(1)
                        Text(["Album", album.artist, album.year.map(String.init)].compactMap { $0 }.joined(separator: " · "))
                            .font(.footnote).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
            }
            .albumFavorite(album)
        case let .song(song):
            PlayableSongRow(songs: [song], index: 0, source: "Search", onPlay: recordQuery)
        }
    }

    private func recordQuery() {
        appState.recentSearches.record(query)
    }

    /// The song, and under it the line that matched, so it is plain why it is here.
    private func lyricRow(_ match: SonicService.LyricMatch) -> some View {
        Button {
            appState.player.play(songs: [match.song], startingAt: 0, source: "Search")
            recordQuery()
        } label: {
            VStack(alignment: .leading, spacing: 4) {
                SongRow(
                    song: match.song,
                    style: .withArtwork,
                    isCurrent: match.song.isSameRecording(as: appState.player.currentSong),
                    trailing: nil
                )
                Text("“\(match.line)”")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
        }
        .buttonStyle(.plain)
        .contextMenu {
            SongMenu(song: match.song)
        }
    }

    /// A colour of its own for each genre, the same every time: a page of identical grey
    /// tiles read as empty.
    private enum GenreTint {
        static func fill(for name: String) -> LinearGradient {
            // FNV-1a over the name, not `hashValue`, which changes from launch to launch.
            var hash: UInt32 = 2_166_136_261
            for byte in name.lowercased().utf8 { hash = (hash ^ UInt32(byte)) &* 16_777_619 }
            let hue = Double(hash % 360) / 360
            return LinearGradient(
                colors: [
                    Color(hue: hue, saturation: 0.55, brightness: 0.55),
                    Color(hue: hue, saturation: 0.6, brightness: 0.38),
                ],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        }
    }

    private struct SearchKey: Equatable {
        let query: String
        let scope: Int
        let source: Source
    }

    /// Where a search looks: one of the libraries, YouTube, or Soulseek.
    private enum Place: Hashable {
        case library(LibraryScope)
        case youtube
        case soulseek
    }

    private var place: Binding<Place> {
        Binding(
            get: {
                switch source {
                case .youtube: .youtube
                case .soulseek: .soulseek
                case .library: .library(scope.scope)
                }
            },
            set: { chosen in
                switch chosen {
                case .youtube:
                    source = .youtube
                case .soulseek:
                    source = .soulseek
                case .library(let library):
                    source = .library
                    scope.scope = library
                }
            }
        )
    }

    /// All | each library | YouTube | Soulseek, in one row under the search field. Two rows
    /// did it before, the libraries over Library | YouTube, and "Library" beside a library's
    /// own name read as one more of them. YouTube only while the sonic service answers, and
    /// Soulseek only while its request service does, since both come through it -- or while
    /// one is chosen, so it can be left. The libraries are the
    /// same choice as the menu elsewhere (`LibraryScopeStore`).
    @ViewBuilder
    private var sourcePicker: some View {
        let showsYouTube = appState.video.isAvailable || source == .youtube
        let showsSoulseek = appState.grab.isAvailable || source == .soulseek
        if scope.isSwitchable || showsYouTube || showsSoulseek {
            Picker("Search", selection: place) {
                if scope.isSwitchable {
                    ForEach(scope.options, id: \.self) { library in
                        Text(library.shortName).tag(Place.library(library))
                    }
                } else {
                    Text("Library").tag(Place.library(scope.scope))
                }
                if showsYouTube {
                    Text("YouTube").tag(Place.youtube)
                }
                if showsSoulseek {
                    Text("Soulseek").tag(Place.soulseek)
                }
            }
            .pickerStyle(.segmented)
            .topBarGlass()
            .padding(.horizontal, Metrics.gutter)
            .padding(.vertical, 6)
        }
    }

    /// The debounce is the `.task(id:)` itself: a keystroke cancels the previous
    /// task, so sleeping at the top is all that is needed. No Combine, no timers.
    ///
    /// One letter is searched too: a single letter can be a whole song title ("Q."),
    /// and the two-letter minimum this had meant it could never be found.
    private func search() async {
        let trimmed = query.trimmingCharacters(in: .whitespaces)

        guard !trimmed.isEmpty else {
            outcome = nil
            failed = false
            isSearching = false
            return
        }

        try? await Task.sleep(for: .milliseconds(300))
        guard !Task.isCancelled else { return }

        isSearching = true
        let found = await appState.search.search(trimmed, scope: scope.scope) { first in
            // Shown while the rest comes: still searching, so not yet "No Results".
            guard !Task.isCancelled else { return }
            outcome = first
        }
        // A newer keystroke has started its own search; this one's answer is stale.
        guard !Task.isCancelled else { return }
        outcome = found
        failed = found == nil
        isSearching = false
    }
}
