import SwiftUI

/// A `ScrollView` rather than a `List`, because the content is heterogeneous --
/// header, buttons, a top-songs block, then album rows -- and forcing that into a
/// List fights it.
struct ArtistDetailView: View {
    @Environment(AppState.self) private var appState
    @Environment(LibraryScopeStore.self) private var scope
    @Environment(ListeningHistory.self) private var history

    let artist: ArtistRef

    @State private var detail: ArtistDetail?
    /// World popularity first, then the rest of the catalogue.
    ///
    /// `getTopSongs` really is a global chart — Last.fm's, through Navidrome's agent — and
    /// asked for 50 it returns 50: an artist comes back led by its current singles, not by
    /// anything this library has played. What it is bad at is
    /// *matching* that chart to local files: an artist with 67 tracks here had one matched,
    /// another with 322 had three, because Last.fm's titles and the library's disagree about
    /// remaster suffixes and punctuation.
    ///
    /// So the chart supplies the head of the list and the catalogue supplies the tail,
    /// ordered by this library's own play counts. The top rows are the ones other players
    /// would show, and the list still goes all the way down.
    @State private var popular: [Song] = []
    @State private var isGatheringDiscography = false
    /// Grows five at a time. A 322-track wall would bury the Albums section under it, and
    /// "all of it or nothing" is a worse choice than "a bit more".
    @State private var visiblePopularCount = ArtistDetailView.popularStep
    @State private var info: ArtistInfo?
    @State private var sonicallySimilar: [Artist] = []
    @State private var appearsOn: [Album] = []
    /// The artist's records the library lacks, to get from Soulseek.
    @State private var missingAlbums: [SonicClient.CatalogRecord] = []
    @State private var isBiographyExpanded = false
    /// Who the artist is, from the companion service: Claude's summary and the Genius and Wikipedia pages.
    @State private var about: SongAbout?
    /// The artist in the play log, for the Your Listening row.
    @State private var listening: ListeningInsights.Focus?

    private var listeningSubject: ListeningSubject { .artist(artist.name, id: artist.id, coverArt: artist.coverArt) }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: Metrics.shelfSpacing) {
                header

                if let listening, listening.plays > 0 {
                    YourListeningRow(subject: listeningSubject, focus: listening, boxed: true)
                        .padding(.horizontal, Metrics.gutter)
                }

                // The listener's score out of ten and the listener's note (`OpinionSheet`), one quiet row.
                OpinionRow(item: Opinions.Item(artist: artist), boxed: true)
                    .padding(.horizontal, Metrics.gutter)

                if !popular.isEmpty {
                    VStack(alignment: .leading, spacing: Metrics.headerToContent) {
                        // The Linux artist page's name for it (chosen 11-12).
                        Text("Top Songs")
                            .font(.title3.weight(.semibold))
                            .padding(.horizontal, Metrics.gutter)

                        // `PlayableSongRow`, so a tap plays the list from that point and the
                        // menu, star, rating and download all come free — the hand-rolled
                        // Button/SongRow pair this replaces had only tap-to-play.
                        // The row's index is into the *whole* ordered list, so tapping the
                        // third one plays from there through everything below it in
                        // popularity order — collapsed or not.
                        ForEach(Array(visiblePopular.enumerated()), id: \.offset) { index, _ in
                            PlayableSongRow(
                                songs: popular,
                                index: index,
                                source: artist.name,
                                showsNavigation: false,
                                listArtist: artist.name,
                                swipesOutsideList: true
                            )
                            .padding(.horizontal, Metrics.gutter)
                            .padding(.vertical, 6)
                        }

                        if popular.count > Self.popularStep {
                            Button {
                                withAnimation(.easeInOut(duration: 0.2)) {
                                    if hiddenPopularCount == 0 {
                                        visiblePopularCount = Self.popularStep
                                    } else {
                                        visiblePopularCount += Self.popularStep
                                    }
                                }
                            } label: {
                                Label(
                                    hiddenPopularCount == 0
                                        ? "Show less"
                                        : "Show \(min(Self.popularStep, hiddenPopularCount)) more",
                                    systemImage: hiddenPopularCount == 0
                                        ? "chevron.up"
                                        : "chevron.down"
                                )
                                .font(.subheadline.weight(.medium))
                                .padding(.horizontal, Metrics.gutter)
                                .padding(.vertical, 8)
                            }
                        }
                    }
                }

                // Plexamp's split: Albums, Singles & EPs, Live, Compilations… each its
                // own row, newest first, read from the release types the server reports.
                ForEach(releaseGroups, id: \.kind) { group in
                    albumCarousel(group.kind.title, group.albums)
                }

                if !appearsOn.isEmpty {
                    albumCarousel("Appears On", appearsOn)
                }

                if !missingAlbums.isEmpty {
                    MissingAlbumsSection(artist: artist, missing: missingAlbums)
                }

                if !sonicallySimilar.isEmpty {
                    artistCarousel("Sonically Similar", sonicallySimilar)
                }

                if !similarArtists.isEmpty {
                    VStack(alignment: .leading, spacing: Metrics.headerToContent) {
                        Text("Similar Artists")
                            .font(.title3.weight(.semibold))
                            .padding(.horizontal, Metrics.gutter)

                        ScrollView(.horizontal) {
                            LazyHStack(alignment: .top, spacing: Metrics.itemSpacing) {
                                ForEach(similarArtists) { similar in
                                    NavigationLink(value: Destination.artist(ArtistRef(id: similar.id, name: similar.name, coverArt: similar.coverArt))) {
                                        VStack(spacing: 6) {
                                            ArtistArtwork(id: similar.coverArt, diameter: 96, initials: similar.name.monogram)
                                            Text(similar.name)
                                                .font(.caption)
                                                .lineLimit(2)
                                                .multilineTextAlignment(.center)
                                        }
                                        .frame(width: 100)
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }
                        .contentMargins(.horizontal, Metrics.gutter, for: .scrollContent)
                        .scrollIndicators(.hidden)
                    }
                }

                if let about, about.preview(of: .artist) != nil {
                    VStack(alignment: .leading, spacing: Metrics.headerToContent) {
                        Text("About")
                            .font(.title3.weight(.semibold))
                        RecordAboutSection(about: about, kind: .artist, title: artist.name)
                    }
                    .padding(.horizontal, Metrics.gutter)
                } else if let biography = info?.plainBiography {
                    VStack(alignment: .leading, spacing: Metrics.headerToContent) {
                        Text("About")
                            .font(.title3.weight(.semibold))
                        Text(biography)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .lineLimit(isBiographyExpanded ? nil : 5)
                        Button(isBiographyExpanded ? "Less" : "More") {
                            withAnimation { isBiographyExpanded.toggle() }
                        }
                        .font(.subheadline.weight(.medium))
                    }
                    .padding(.horizontal, Metrics.gutter)
                }
            }
            .padding(.bottom, 24)
        }
        .collapsingTitle(artist.name)
        .playerClearance()
        // The artist's own colours behind the page, as on Linux.
        .backdropCover(detail?.coverArt ?? artist.coverArt)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                FavoriteButton(
                    id: artist.id,
                    kind: .artist,
                    serverValue: detail?.starred != nil
                )
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    startArtistRadio()
                } label: {
                    Image(systemName: "dot.radiowaves.left.and.right")
                }
                .disabled(isGatheringDiscography)
                .accessibilityLabel("Start artist radio")
            }
            ToolbarItem(placement: .topBarTrailing) {
                NavigationLink(value: Destination.rank(.artist(artist))) {
                    Image(systemName: "rectangle.on.rectangle")
                }
                .accessibilityLabel("Rank their songs")
            }
        }
        .task { await load() }
        .task(id: PlayLogKey(history)) { listening = await YourListeningRow.focus(of: listeningSubject, in: history) }
        .task(id: artist.id) { missingAlbums = await MissingAlbumsSection.load(artist, appState: appState) }
        // The server back after a silence: the saved copy shown meanwhile, fresh.
        .onChange(of: appState.serverReturns) { Task { await load() } }
    }

    private var header: some View {
        VStack(spacing: Metrics.headerToContent) {
            ArtistArtwork(
                id: detail?.coverArt ?? artist.coverArt,
                diameter: 112,
                initials: artist.name.monogram
            )

            VStack(spacing: 4) {
                Text(artist.name)
                    .font(.title2.weight(.bold))
                    .multilineTextAlignment(.center)

                if let count = detail?.albumCount {
                    Text(count == 1 ? "1 album" : "\(count) albums")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }

            PlayShuffleButtons(
                onPlay: { playDiscography(shuffled: false) },
                onShuffle: { playDiscography(shuffled: true) },
                isBusy: isGatheringDiscography
            )
            .padding(.horizontal, Metrics.gutter)
            // No Hermes note here since 11-29 (decided): the About section has the artist's story.
        }
        .frame(maxWidth: .infinity)
        .padding(.top, Metrics.gutter)
    }

    static let popularStep = 5

    private var releaseGroups: [(kind: ReleaseKind, albums: [Album])] {
        LibraryFacets.byReleaseKind(detail?.album ?? [])
    }

    /// Only those in this library: Navidrome lists similar artists it has, with ids.
    private var similarArtists: [Artist] {
        (info?.similarArtists ?? []).filter { !$0.id.isEmpty }
    }

    /// Plexamp's Sonically Similar Artists: by the sound of their tracks, from our sonic
    /// analysis — beside Similar Artists, which is who listeners also play.
    private func artistCarousel(_ title: String, _ artists: [Artist]) -> some View {
        VStack(alignment: .leading, spacing: Metrics.headerToContent) {
            Text(title)
                .font(.title3.weight(.semibold))
                .padding(.horizontal, Metrics.gutter)

            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: Metrics.itemSpacing) {
                    ForEach(artists) { other in
                        NavigationLink(value: Destination.artist(ArtistRef(id: other.id, name: other.name, coverArt: other.coverArt))) {
                            VStack(spacing: 6) {
                                ArtistArtwork(id: other.coverArt, diameter: 96, initials: other.name.monogram)
                                Text(other.name)
                                    .font(.caption)
                                    .lineLimit(2)
                                    .multilineTextAlignment(.center)
                            }
                            .frame(width: 100)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
            .contentMargins(.horizontal, Metrics.gutter, for: .scrollContent)
            .scrollIndicators(.hidden)
        }
    }

    private func albumCarousel(_ title: String, _ albums: [Album]) -> some View {
        VStack(alignment: .leading, spacing: Metrics.headerToContent) {
            HStack(alignment: .firstTextBaseline) {
                Text(title)
                    .font(.title3.weight(.semibold))
                Spacer()
                if albums.count > 2 {
                    NavigationLink(value: Destination.albumCollection(title: "\(artist.name) · \(title)", albums: albums)) {
                        Text("See All").font(.subheadline)
                    }
                }
            }
            .padding(.horizontal, Metrics.gutter)

            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: Metrics.itemSpacing) {
                    ForEach(albums) { album in
                        NavigationLink(value: Destination.album(AlbumRef(album))) {
                            // "Appears On" is other artists' records, so says whose.
                            AlbumCard(album: album, detail: title == "Appears On" ? .artist : .year)
                                .frame(width: Metrics.cardWidth)
                        }
                        .buttonStyle(.plain)
                        .albumMenu(album)
                    }
                }
                .scrollTargetLayout()
            }
            .scrollTargetBehavior(.viewAligned)
            .contentMargins(.horizontal, Metrics.gutter, for: .scrollContent)
            .scrollIndicators(.hidden)
        }
    }

    private var visiblePopular: [Song] {
        Array(popular.prefix(visiblePopularCount))
    }

    private var hiddenPopularCount: Int {
        max(0, popular.count - visiblePopularCount)
    }

    /// Plays the catalogue already in hand. It used to gather every album on the spot —
    /// the same requests the Popular list now makes on load — so pressing Play meant
    /// waiting for a fetch that had already happened.
    private func playDiscography(shuffled: Bool) {
        guard !popular.isEmpty else { return }
        appState.player.play(
            songs: popular, startingAt: 0, source: artist.name, shuffled: shuffled
        )
    }

    private func startArtistRadio() {
        guard !isGatheringDiscography else { return }
        isGatheringDiscography = true
        Task {
            let mix = await appState.radio.artistMix(artist, scope: scope.scope)
            isGatheringDiscography = false
            appState.startRadio(
                named: "\(artist.name) Radio", songs: mix,
                station: .artistMix(ids: [artist.id], names: [artist.name])
            )
        }
    }

    private func load() async {
        // The copy saved last time at once, while the server is asked (first, for the
        // stars); it was never saved, so every artist opened waited on the round trip.
        let artistID = artist.id
        if detail == nil {
            detail = await appState.cache.load(ArtistDetail.self, for: CacheKey.artist(artistID))
        }
        detail = await appState.cached(CacheKey.artist(artistID)) { [client = appState.client] in
            try await client.artistDetail(id: artistID)
        } ?? detail
        // An artist in both libraries: the page as the library chosen holds it.
        let scope = appState.scope.scope
        if let shown = detail {
            detail = await appState.radio.keeping(shown, in: scope)
        }

        isGatheringDiscography = true
        defer { isGatheringDiscography = false }

        // The chart and the catalogue at once: the chart is one request, the catalogue is
        // one per album and cached, so a second visit is instant and the page still fills in
        // offline.
        let client = appState.client
        let id = artist.id
        let name = artist.name

        async let chart = try? client.topSongs(artist: name, count: 50)
        async let catalogue: [Song]? = appState.cached(CacheKey.artistSongs(id)) {
            try await client.artistSongs(id: id)
        }

        popular = LibraryFacets.popular(
            chart: await appState.radio.keeping(await chart ?? [], in: scope),
            catalogue: await appState.radio.keeping(await catalogue ?? [], in: scope)
        )

        // Biography, similar artists, and the albums this artist only guests on — the
        // last found by searching for the name and keeping the tracks that credit them on
        // someone else's album.
        async let artistInfo = try? client.artistInfo(id: id, similarCount: 15)
        async let found = try? client.search(query: name, artistCount: 0, albumCount: 0, songCount: 200)
        let sonic = appState.sonic
        async let record = sonic.about(artist: id, name: name)
        info = await artistInfo
        if case .about(let written) = await record { about = written }
        sonicallySimilar = await appState.sonic.similarArtists(to: id) ?? []
        let own = Set((detail?.album ?? []).map(\.id))
        let guesting = await appState.radio.keeping(await found?.songs ?? [], in: scope)
        appearsOn = LibraryFacets.appearsOn(guesting, artistID: id, excluding: own)
    }
}
