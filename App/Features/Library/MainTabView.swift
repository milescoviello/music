import SwiftUI

/// Home, Library, Downloads and Search. Downloads has its own tab — what is on this
/// phone is the one view that matters most when the server is out of reach, and it
/// should be a tap away rather than inside Library.
struct MainTabView: View {
    @Environment(AppState.self) private var appState
    @Environment(PlaylistStore.self) private var playlistStore

    private var navigator: Navigator { appState.navigator }

    /// Everything the widget's details show, as one value that changes when any of them does.
    private var widgetDetailsKey: String {
        guard let song = appState.player.currentSong else { return "" }
        let queue = appState.player.queue
        let rating = appState.userState.rating(id: song.id, serverValue: song.userRating)
        let starred = appState.userState.isStarred(id: song.id, serverValue: song.isFavorite)
        let next = queue.upcoming(4).map(\.id).joined(separator: ",")
        return "\(song.id)|\(rating)|\(starred)|\(next)"
    }

    private var pinnedPlaylists: [Playlist] {
        appState.playlistArrangement.arranged(playlistStore.playlists).pinned
    }

    /// A YouTube result from search, full screen until it is closed or shrunk into the mini
    /// player, where it plays on.
    private var watching: Binding<VideoClient.Video?> {
        Binding(
            get: { appState.video.isWatchingMinimized ? nil : appState.video.watching },
            set: { if $0 == nil, !appState.video.isWatchingMinimized { appState.video.stopWatching() } }
        )
    }

    private var showsPlayer: Binding<Bool> {
        Binding(
            get: { appState.navigator.showsPlayer },
            set: { appState.navigator.showsPlayer = $0 }
        )
    }

    /// Which tab is showing. Needed so a jump out of the player can select Library.
    @State private var selection = Tabs.home

    private enum Tabs: Hashable { case home, library, downloads, search }

    var body: some View {
        Group {
            if #available(iOS 26.0, *) {
                tabs
                    // The system's own slot for exactly this. It reserves the space
                    // itself, which a hand-rolled `safeAreaInset` did not do reliably
                    // -- the bar was covering the bottom of some screens.
                    .tabViewBottomAccessory {
                        MiniPlayerBar(showsPlayer: showsPlayer, isSystemAccessory: true)
                            .accessibilityHidden(navigator.showsPlayer)
                    }
            } else {
                tabs
            }
        }
        // Layered over the library rather than presented as a modal. A
        // `fullScreenCover` removes the presenting view from the hierarchy, so while the
        // player was being dragged down there was nothing behind it -- it slid away over
        // an empty screen. As a sibling in a `ZStack` the library is genuinely there,
        // and drops back slightly as the player comes up, which is what gives the
        // gesture somewhere to go.
        .overlay {
            if navigator.showsPlayer {
                NowPlayingView(onDismiss: { navigator.showsPlayer = false })
                    .accessibilityAddTraits(.isModal)
                    .transition(.move(edge: .bottom))
                    .zIndex(2)
            }
        }
        .overlay(alignment: .bottom) { toast }
        // Half folded or not, for the player's and the pages' layouts on a folding phone.
        .background { HingeWatcher() }
        // The accent follows the playing song's cover, as on Linux; read here so the
        // whole app redraws in it when the song changes.
        .tint(Color.appTint)
        #if targetEnvironment(simulator)
        .task { await openFromLaunchEnvironment() }
        #endif
        .task(id: appState.player.currentSong?.coverArt) {
            await CoverTint.shared.follow(appState.player.currentSong?.coverArt, artwork: appState.artwork)
        }
        // The widget's stars, heart and Up Next, whenever one of them changes.
        .task(id: widgetDetailsKey) {
            guard let song = appState.player.currentSong else { return }
            WidgetPublisher.shared.details(
                rating: appState.userState.rating(id: song.id, serverValue: song.userRating),
                isFavourite: appState.userState.isStarred(id: song.id, serverValue: song.isFavorite),
                upNext: appState.player.queue.upcoming(4)
            )
        }
        // What the Now Playing widget offers when nothing is playing.
        .task(id: pinnedPlaylists.map { $0.id + $0.name }) {
            await WidgetPublisher.shared.pinned(pinnedPlaylists, artwork: appState.artwork, custom: appState.playlistArtwork)
        }
        // Full screen over everything, the player included: watching it is the point.
        .fullScreenCover(item: watching) { video in
            VideoFullScreenView(watching: video)
        }
        // Over the player too, which is an overlay here rather than a modal.
        .playlistPicker(host: "root")
        .animation(.snappy(duration: 0.25), value: playlistStore.lastMessage)
        .animation(.snappy(duration: 0.25), value: appState.grab.landed?.id)
        // Matched to the drag's own spring so opening and closing feel like the same
        // movement whether it was a tap or a swipe.
        .animation(.spring(response: 0.38, dampingFraction: 0.86), value: navigator.showsPlayer)
        // A jump out of the player asks for Library; the switch happens here because the
        // selection lives with the tabs.
        .onChange(of: navigator.wantsLibraryTab) { _, wants in
            guard wants else { return }
            selection = .library
            navigator.didSelectLibraryTab()
        }
        // For Send Logs' counts (`Usage`): which tabs, and how often the player is opened.
        .onChange(of: selection) { _, tab in appState.usage.note("tab: \(Usage.name(of: tab))") }
        .onChange(of: navigator.showsPlayer) { _, shows in
            if shows { appState.usage.note("now playing") }
        }
    }

    /// Added a song to a playlist? Say so. Menus give no feedback of their own, so
    /// without this the action is indistinguishable from nothing happening.
    @ViewBuilder
    private var toast: some View {
        if let message = playlistStore.lastMessage {
            Text(message)
                .font(.footnote.weight(.medium))
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(.regularMaterial, in: Capsule())
                .shadow(radius: 8, y: 2)
                .padding(.bottom, 120)
                .transition(.move(edge: .bottom).combined(with: .opacity))
                .task(id: message) {
                    try? await Task.sleep(for: .seconds(2.2))
                    playlistStore.lastMessage = nil
                }
        } else if let landed = appState.grab.landed {
            // Music asked for from Soulseek is in the library: said once, wherever they are.
            Text("“\(landed.title ?? "")” is in your library")
                .font(.footnote.weight(.medium))
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background(.regularMaterial, in: Capsule())
                .shadow(radius: 8, y: 2)
                .padding(.bottom, 120)
                .transition(.move(edge: .bottom).combined(with: .opacity))
                .task(id: landed.id) {
                    try? await Task.sleep(for: .seconds(4))
                    appState.grab.dismissLanded()
                }
        }
    }

    #if targetEnvironment(simulator)
    /// Simulator only: `MUSIC_SHOW=tour` opens one screen after another over the real
    /// library, `MUSIC_TOUR_STEP` seconds each (6 by default), so screenshots can check every
    /// page with nothing tapping. Each step's name is written to `tour-step.txt` in the app's
    /// temporary folder as it opens.
    private func tour() async {
        let step = Double(ProcessInfo.processInfo.environment["MUSIC_TOUR_STEP"] ?? "") ?? 6
        let mark = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("tour-step.txt")
        var number = 0
        func shown(_ name: String) async {
            number += 1
            try? "\(number) \(name)".write(to: mark, atomically: true, encoding: .utf8)
            await Diagnostics.shared.record("tour", name)
            try? await Task.sleep(for: .seconds(step))
        }
        func open(_ destination: Destination, _ name: String) async {
            navigator.libraryPath = NavigationPath()
            selection = .library
            try? await Task.sleep(for: .milliseconds(500))
            navigator.open(destination)
            await shown(name)
        }
        let client = appState.client
        let albums = (try? await client.albums(type: .frequent, size: 5)) ?? []
        let album = albums.first
        let playlist = appState.playlistStore.playlists.first

        selection = .home
        await shown("home")
        navigator.libraryPath = NavigationPath()
        selection = .library
        await shown("library")
        await open(.albums(.frequent), "albums")
        await open(.artists, "artists")
        await open(.playlists, "playlists")
        await open(.genres, "genres")
        await open(.favorites, "favorites")
        await open(.tracks, "tracks")
        await open(.charts, "charts")
        await open(.dailyMixes, "daily-mixes")
        await open(.stations, "stations")
        if let album {
            await open(.album(AlbumRef(id: album.id, name: album.name, artist: album.artist, coverArt: album.coverArt)), "album")
            if let artistID = album.artistId, let name = album.artist {
                await open(.artist(ArtistRef(id: artistID, name: name, coverArt: nil)), "artist")
            }
        }
        if let playlist {
            await open(.playlist(PlaylistRef(id: playlist.id, name: playlist.name, coverArt: playlist.coverArt)), "playlist")
        }
        await open(.stats, "stats")
        await open(.rank(.all), "rank")
        await open(.yourRatings, "ratings")
        await open(.requests, "requests")
        await open(.soulseek, "soulseek")
        await open(.settings, "settings")
        await open(.audioSettings, "settings-audio")
        await open(.equalizer, "settings-equalizer")
        await open(.streamingSettings, "settings-streaming")
        await open(.experienceSettings, "settings-experience")
        await open(.sonicSettings, "settings-sonic")
        await open(.offlineSettings, "settings-offline")
        await open(.remoteControl, "settings-remote")
        await open(.diagnostics, "settings-diagnostics")
        navigator.libraryPath = NavigationPath()
        selection = .downloads
        await shown("downloads")
        selection = .search
        await shown("search")
        selection = .home
        navigator.showsPlayer = true
        await shown("now-playing")
        navigator.showsPlayer = false
        await shown("done")
    }

    /// Simulator only (the Duo look check on GitHub): `SIMCTL_CHILD_MUSIC_SHOW=stats` or `=wrapped`
    /// (also `player`, `album`, `search`, `rank`, `rate`, `scores` for Stats' Your Scores, and
    /// `nowplaying` for the player over the real queue)
    /// opens Stats once the tabs are up, and Stats then opens its Wrapped story, so a screenshot
    /// can show them with nothing tapping. None of this exists in a device build.
    private func openFromLaunchEnvironment() async {
        guard let show = ProcessInfo.processInfo.environment["MUSIC_SHOW"],
              ["stats", "wrapped", "player", "album", "search", "rank", "rate", "scores", "nowplaying", "tour"].contains(show) else { return }
        try? await Task.sleep(for: .seconds(3))
        if show == "tour" {
            await tour()
            return
        }
        if show == "nowplaying" {
            // Now Playing over whatever the queue holds, for checking real playback.
            navigator.showsPlayer = true
            return
        }
        // A song playing, so the player bar is there as it is in use. Not for Stats, whose
        // pictures are of the stand-in's plays alone.
        if ["player", "album", "search", "rate"].contains(show) {
            var song = Song(id: "look-1", title: "Glass Harbor")
            song.artist = "The Lanterns"
            song.album = "Low Tide"
            song.duration = 214
            appState.player.play(songs: [song], startingAt: 0, source: "Duo look")
            if show == "rate" {
                // The score and note sheet for it (`OpinionSheet`).
                appState.opinions.edit(Opinions.Item(song: song), host: "root")
                return
            }
        }
        if show == "rank" {
            // Two songs side by side (`CompareView`): the stand-in's made-up picks, read first.
            await appState.opinions.sync(readRated: true)
            selection = .library
            navigator.open(.rank(.all))
            return
        }
        if show == "album" {
            // The stand-in's one album with tracks, for the wide album page.
            selection = .library
            navigator.open(.album(AlbumRef(id: "al-fake-0", name: "Lanterns Under Glass Sessions",
                                           artist: "Lanterns Under Glass", coverArt: nil)))
            return
        }
        if show == "search" {
            // Search fills in MUSIC_SEARCH itself (SearchView).
            selection = .search
            return
        }
        if show == "player" {
            // Now Playing on its own, for the pictures of how it fills the Duo: the made-up song,
            // which the stand-in server cannot stream, so the cover is the placeholder.
            navigator.showsPlayer = true
            return
        }
        // The stand-in server answers every request with an empty success, which the launch's own
        // catch-up does not get past; the plays come in through the taste log, so ask for it here.
        await appState.taste.sync()
        await appState.opinions.sync(readRated: true)
        selection = .library
        navigator.open(.stats)
    }
    #endif

    private var tabs: some View {
        TabView(selection: $selection) {
            Tab("Home", systemImage: "house", value: Tabs.home) {
                hosted { HomeView() }
            }

            Tab("Library", systemImage: "square.stack", value: Tabs.library) {
                hosted { LibraryHubView() }
            }

            Tab("Downloads", systemImage: "arrow.down.circle", value: Tabs.downloads) {
                hosted {
                    NavigationStack {
                        DownloadsView()
                            .musicDestinations()
                            .pageBackdrop()
                    }
                }
            }
            .badge(appState.downloads.activeCount)

            Tab(value: Tabs.search, role: .search) {
                hosted { SearchView() }
            }
        }
    }

    /// Before iOS 26 there is no accessory slot, so the bar is inset into each tab.
    /// It has to be *inside* the tab rather than on the `TabView`: inside a tab the tab
    /// bar is already part of the safe area, so the bar lands directly above it and
    /// every scroll view in that tab gets the extra bottom inset. Applied to the
    /// `TabView` it renders underneath the tab bar instead.
    ///
    /// Also where the tab is hidden from VoiceOver while the player is up. The player is
    /// an overlay, so the screen under it stays in the accessibility tree, and VoiceOver
    /// walked straight off the player into a page that could not be seen. It has to be
    /// here, in each tab: each one is hosted by its own controller, and the same modifier
    /// on the `TabView` never reached inside them.
    @ViewBuilder
    private func hosted<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        if #available(iOS 26.0, *) {
            content()
                .accessibilityHidden(navigator.showsPlayer)
        } else {
            content()
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    MiniPlayerBar(showsPlayer: showsPlayer)
                }
                .accessibilityHidden(navigator.showsPlayer)
        }
    }
}
