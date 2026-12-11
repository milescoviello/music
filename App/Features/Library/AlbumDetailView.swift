import SwiftUI

struct AlbumDetailView: View {
    @Environment(AppState.self) private var appState
    @Environment(LibraryScopeStore.self) private var scope
    @Environment(ListeningHistory.self) private var history

    let album: AlbumRef

    @State private var detail: AlbumDetail?
    @State private var selection = SongSelection()
    @State private var error: String?
    @State private var review: String?
    /// What the album is about, from the companion service: Claude's summary and the Genius and Wikipedia pages.
    @State private var about: SongAbout?
    @State private var moreByArtist: [Album] = []
    @State private var sonicallySimilar: [Album] = []
    /// The similar albums that are singles, by album id, with their one song.
    @State private var similarSingles: [String: Song] = [:]
    @State private var isReviewExpanded = false
    /// The album in the play log, for the Your Listening row.
    @State private var listening: ListeningInsights.Focus?
    /// Unfolded and wide (`FoldShape`): the header beside the tracks rather than over them.
    @State private var isWide = false

    private var listeningSubject: ListeningSubject {
        .album(album.name, artist: detail?.artist ?? album.artist, id: album.id, artistID: detail?.artistId, coverArt: album.coverArt)
    }

    var body: some View {
        // Unfolded and wide, the cover, what the album is and the buttons stay put on the left
        // and the tracks run down the right (decided 11-30).
        HStack(spacing: 0) {
            if isWide {
                // Not a scroll view: the cover gives way to what is under it, so the buttons
                // are never under the player bar (seen on the Duo look, 11-30).
                WideHeader {
                    cover
                        .shadow(radius: 12, y: 6)
                } below: {
                    headerWords
                }
                // No `playerClearance`: the system keeps the player bar's room here already,
                // and both took 72 pt from the cover (seen on the Duo look, 11-30).
                .frame(width: 360)
            }
            trackList
        }
        .tracksFoldWidth($isWide)
        // The album's own colours behind it, as on Linux, not the playing song's.
        .backdropCover(album.coverArt)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                CollectionDownloadButton(
                    songs: songs, groupID: album.id, groupName: album.name
                )
            }
            ToolbarItem(placement: .topBarTrailing) {
                FavoriteButton(
                    id: album.id,
                    kind: .album,
                    serverValue: detail?.starred != nil
                )
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    QueueInsertItems(songs: songs)
                    Divider()
                    Button("Start Radio", systemImage: "dot.radiowaves.left.and.right") {
                        startRadio()
                    }
                    AddToPlaylistButton(songs: songs, suggestedName: album.name)
                    Divider()
                    NavigationLink(value: Destination.rank(.album(album))) {
                        Label("Rank Its Songs", systemImage: "rectangle.on.rectangle")
                    }
                    Button("Select Tracks", systemImage: "checkmark.circle") {
                        selection.begin()
                    }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
                .disabled(songs.isEmpty)
            }

            if selection.isActive {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Done") { selection.end() }
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            if selection.isActive {
                SelectionToolbar(selection: selection, all: songs, source: album.name)
            }
        }
        .task { await load() }
        // Again once the album's artist id is known: it finds the copy in the other library folder.
        .task(id: "\(PlayLogKey(history).hashValue)-\(detail?.artistId ?? "")") {
            listening = await YourListeningRow.focus(of: listeningSubject, in: history)
        }
        // The server back after a silence: the saved copy shown meanwhile, fresh.
        .onChange(of: appState.serverReturns) { Task { await load() } }
    }

    private var trackList: some View {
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

                if let listening, listening.plays > 0 {
                    Section {
                        YourListeningRow(subject: listeningSubject, focus: listening)
                    }
                }

                // The listener's score out of ten and the listener's note (`OpinionSheet`), one quiet row.
                Section {
                    OpinionRow(item: Opinions.Item(album: album), serverStars: detail?.userRating ?? 0)
                }

                if let error {
                    Text(error)
                        .foregroundStyle(.red)
                }

                if detail?.hasMultipleDiscs == true {
                    ForEach(discs, id: \.number) { disc in
                        Section("Disc \(disc.number)") {
                            songRows(disc.songs)
                        }
                    }
                } else {
                    songRows(songs)
                }

                if !details.isEmpty {
                    Section {
                        Text(details)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .listRowSeparator(.hidden)
                    }
                }

                // What the album is about (`RecordAboutSection`); else Plexamp's album review, when the
                // server's agents have one.
                if let about, about.preview(of: .album) != nil {
                    Section("About This Album") {
                        RecordAboutSection(about: about, kind: .album, title: album.name,
                                           byline: album.artist ?? detail?.artist)
                            .listRowSeparator(.hidden)
                    }
                } else if let review {
                    Section("About This Album") {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(review)
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .lineLimit(isReviewExpanded ? nil : 5)
                            Button(isReviewExpanded ? "Less" : "More") {
                                withAnimation { isReviewExpanded.toggle() }
                            }
                            .font(.subheadline.weight(.medium))
                            .buttonStyle(.borderless)
                        }
                        .listRowSeparator(.hidden)
                    }
                }

                if !sonicallySimilar.isEmpty {
                    albumRow("Sonically Similar", sonicallySimilar)
                }

                if !moreByArtist.isEmpty, let artist = album.artist ?? detail?.artist {
                    Section("More by \(artist)") {
                        ScrollView(.horizontal) {
                            LazyHStack(alignment: .top, spacing: Metrics.itemSpacing) {
                                ForEach(moreByArtist) { other in
                                    NavigationLink(value: Destination.album(AlbumRef(other))) {
                                        AlbumCard(album: other)
                                            .frame(width: Metrics.cardWidth)
                                    }
                                    .buttonStyle(.plain)
                                    .albumMenu(other)
                                }
                            }
                        }
                        .contentMargins(.horizontal, Metrics.gutter, for: .scrollContent)
                        .scrollIndicators(.hidden)
                        .listRowInsets(EdgeInsets())
                        .listRowSeparator(.hidden)
                    }
                }
            }
            .clearRow()
        }
        .listStyle(.plain)
        .playerClearance()
        // On the list, the scroll it follows.
        .collapsingTitle(album.name)
    }

    private var songs: [Song] { detail?.songs ?? [] }

    private var discs: [(number: Int, songs: [Song])] {
        Dictionary(grouping: songs) { $0.discNumber ?? 1 }
            .map { (number: $0.key, songs: $0.value) }
            .sorted { $0.number < $1.number }
    }

    /// Tapping any track queues the whole album, in album order, even inside a
    /// per-disc section -- so track 1 of disc 2 continues into disc 2 track 2.
    @ViewBuilder
    private func songRows(_ list: [Song]) -> some View {
        ForEach(list) { song in
            PlayableSongRow(
                songs: songs,
                index: songs.firstIndex(of: song) ?? 0,
                source: album.name,
                style: .numbered(song.track ?? 1),
                showsNavigation: false,
                listArtist: album.artist ?? detail?.artist,
                selection: selection
            )
            // Separators start at the title, not under the number column.
            .alignmentGuide(.listRowSeparatorLeading) { _ in 36 }
        }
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
            id: album.coverArt, size: .full,
            cornerRadius: Metrics.radiusHeader, fallbackText: album.name
        )
        .aspectRatio(1, contentMode: .fit)
    }

    /// What the album is and the buttons, under the cover.
    private var headerWords: some View {
        VStack(spacing: Metrics.headerToContent) {
            VStack(spacing: 4) {
                Text(album.name)
                    .font(.title2.weight(.bold))
                    .multilineTextAlignment(.center)

                if let artist = album.artist ?? detail?.artist {
                    Text(artist)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }

                if !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
            }

            PlayShuffleButtons(
                onPlay: {
                    appState.player.play(songs: songs, startingAt: 0, source: album.name)
                },
                onShuffle: {
                    appState.player.play(
                        songs: songs, startingAt: 0, source: album.name, shuffled: true
                    )
                }
            )
            .padding(.horizontal, Metrics.gutter)
            // No Hermes note here since 11-29 (decided): About This Album has its story.
        }
    }

    private var subtitle: String {
        var parts: [String] = []
        if let year = detail?.year { parts.append(String(year)) }
        if let count = detail?.songCount { parts.append("\(count) tracks") }
        if let duration = detail?.duration { parts.append(duration.asLongDuration) }
        return parts.joined(separator: " · ")
    }

    private func startRadio() {
        guard let seed = songs.randomElement() else { return }
        Task {
            let mix = await appState.radio.mix(seed: seed, scope: scope.scope)
            appState.startRadio(
                named: "\(album.name) Radio", songs: mix,
                station: .radio(seedIDs: songs.map(\.id), title: "\(album.name) Radio")
            )
        }
    }

    private func load() async {
        let id = album.id
        // The copy saved last time at once, the server's in its place when it answers: it
        // is asked first, as stars and play counts change on the other devices, but the
        // screen waited on it, empty, for as long as the round trip took.
        if detail == nil {
            detail = await appState.cache.load(AlbumDetail.self, for: CacheKey.album(id))
        }
        if let cached: AlbumDetail = await appState.cached(CacheKey.album(id), {
            [client = appState.client] in try await client.albumDetail(id: id)
        }) {
            detail = cached
            error = nil
        } else {
            error = "Could not load this album, and there is no saved copy."
        }

        let client = appState.client
        async let info = try? client.albumInfo(id: id)
        let sonic = appState.sonic
        let name = detail?.name ?? album.name
        let artistName = album.artist ?? detail?.artist
        async let record = sonic.about(album: id, name: name, artist: artistName)
        // More by the artist, and albums like it, from the library chosen only.
        let scope = appState.scope.scope
        if let artistID = detail?.artistId,
           let found = try? await client.artistDetail(id: artistID) {
            let artist = await appState.radio.keeping(found, in: scope)
            moreByArtist = SearchRanking.moreBy(artist.albums, than: Album(id: id, name: detail?.name ?? "", artist: detail?.artist))
        }
        review = await info?.plainNotes
        if case .about(let found) = await record { about = found }
        let near = await appState.sonic.similarAlbumsWithSingles(to: id) ?? []
        let kept = Set(await appState.radio.keeping(near.map(\.album), in: scope).map(\.id))
        let similar = near.filter { kept.contains($0.album.id) }
        sonicallySimilar = similar.map(\.album)
        similarSingles = Dictionary(similar.compactMap { pair in pair.single.map { (pair.album.id, $0) } }) { first, _ in first }
    }

    /// Plexamp's Sonically Similar Albums, from our sonic analysis: other artists' albums
    /// that sound most like this one as a whole.
    private func albumRow(_ title: String, _ albums: [Album]) -> some View {
        Section(title) {
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: Metrics.itemSpacing) {
                    ForEach(albums) { other in
                        if let single = similarSingles[other.id] {
                            // A single plays, and its menu is the song's.
                            Button {
                                appState.player.play(songs: [single], startingAt: 0, source: "Sonically Similar")
                            } label: {
                                AlbumCard(album: other)
                                    .frame(width: Metrics.cardWidth)
                            }
                            .buttonStyle(.plain)
                            .contextMenu { SongMenu(song: single) }
                        } else {
                            NavigationLink(value: Destination.album(AlbumRef(other))) {
                                AlbumCard(album: other)
                                    .frame(width: Metrics.cardWidth)
                            }
                            .buttonStyle(.plain)
                            .albumMenu(other)
                        }
                    }
                }
            }
            .contentMargins(.horizontal, Metrics.gutter, for: .scrollContent)
            .scrollIndicators(.hidden)
            .listRowInsets(EdgeInsets())
            .listRowSeparator(.hidden)
        }
    }

    /// Plexamp's codec badge and the release facts the header has no room for:
    /// "FLAC 24/96 · Saltbox · Released 3 June 2004 · Electronic, Ambient".
    private var details: String {
        var parts: [String] = []
        if let format = format { parts.append(format) }
        if let labels = detail?.recordLabels?.map(\.name).filter({ !$0.isEmpty }), !labels.isEmpty {
            parts.append(labels.joined(separator: ", "))
        }
        if let released = detail?.originalReleaseDate ?? detail?.releaseDate, let text = released.spelledOut {
            parts.append("Released \(text)")
        }
        if let genres = detail?.genres?.map(\.name).filter({ !$0.isEmpty }), !genres.isEmpty {
            parts.append(genres.joined(separator: ", "))
        }
        return parts.joined(separator: " · ")
    }

    /// The album's format, when every track agrees on it.
    private var format: String? {
        guard let first = songs.first, let suffix = first.suffix?.uppercased(),
              songs.allSatisfy({ $0.suffix?.uppercased() == suffix })
        else { return nil }
        if let depth = first.bitDepth, let rate = first.samplingRate, rate > 0, depth > 0,
           songs.allSatisfy({ $0.bitDepth == depth && $0.samplingRate == rate }) {
            let khz = Double(rate) / 1_000
            let rateText = khz == khz.rounded() ? String(Int(khz)) : String(format: "%.1f", khz)
            return "\(suffix) \(depth)/\(rateText)"
        }
        return suffix
    }

}
