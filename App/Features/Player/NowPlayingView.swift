import CoreImage
import SwiftUI

enum PlayerMode: String, CaseIterable {
    case artwork, queue, lyrics, visualizer, analysis
}

struct NowPlayingView: View {
    @Environment(AppState.self) private var appState
    @Environment(PlayerSettings.self) private var playerSettings
    @Environment(RemotePlayers.self) private var remotes
    @Environment(VideoService.self) private var videos
    var onDismiss: () -> Void = {}

    @State private var mode: PlayerMode = .artwork
    @AppStorage(VisualizerProgram.storageKey) private var visualizerName = VisualizerProgram.defaultName
    @AppStorage("visualizer.shown") private var visualizerShown = false
    @State private var drag = DismissDrag()
    @State private var similarTo: Song?
    @State private var aboutSong: Song?
    @State private var showsVisualizerPicker = false
    @State private var timingWords: Song?
    @State private var changingVideo: Song?
    @State private var sharesTransition = false
    @AppStorage(PlayerSkin.storageKey) private var skin = ""
    @State private var showsSkins = false
    @State private var showsComputers = false
    @State private var showsFullScreenVideo = false
    @Namespace private var modeNamespace
    @State private var layoutSize = CGSize.zero
    @State private var layoutInsets = EdgeInsets()

    private var player: RustPlaybackController { appState.player }

    /// The unfolded iPhone Duo is 669 x 951 points upright and 951 x 669 wide; folded, its outer screen is some
    /// 466 x 575 inside its bars, where the art is short of height rather than width.
    private enum Shape {
        case phone, shortPhone, upright, wide, book, tabletop
    }

    private var shape: Shape {
        let halfFolded = HingeState.shared.isHalfFolded
        if FoldShape.isWide(layoutSize) { return halfFolded ? .book : .wide }
        if FoldShape.isUpright(layoutSize) { return halfFolded ? .tabletop : .upright }
        // The shortest iPhone is 1.7 times as tall as wide inside its bars, the folded Duo 1.25 times.
        if layoutSize.width > 0, layoutSize.height < layoutSize.width * 1.5 { return .shortPhone }
        return .phone
    }

    private var isPhone: Bool {
        shape == .phone || shape == .shortPhone
    }

    private var largestArt: CGFloat? {
        switch shape {
        case .wide: 470
        case .upright: 500
        default: nil
        }
    }

    /// The middle of the screen, which is not the player's own middle when the status bar and the home bar differ.
    private var hinge: CGPoint {
        CGPoint(
            x: (layoutInsets.leading + layoutSize.width + layoutInsets.trailing) / 2 - layoutInsets.leading,
            y: (layoutInsets.top + layoutSize.height + layoutInsets.bottom) / 2 - layoutInsets.top
        )
    }

    private var inlinesVolume: Bool {
        shape == .upright && remotes.session == nil
    }

    private var keepAwake: Binding<Bool> {
        Binding(
            get: { appState.screenAwake.isEnabled },
            set: { appState.screenAwake.isEnabled = $0 }
        )
    }

    var body: some View {
        // The offset goes outside the stack: moved inside it, the stack's own opaque background stays behind.
        DismissOffset(drag: drag) {
            NavigationStack {
                playerBody
                    .toolbar(.hidden, for: .navigationBar)
                    .musicDestinations()
            }
        }
        .onAppear { drag.offset = 0 }
        .sheet(item: $similarTo) { song in
            SimilarTracksView(song: song)
        }
        .sheet(item: $aboutSong) { song in
            SongAboutView(song: song)
        }
        .fullScreenCover(item: $timingWords) { song in
            WordTimingView(song: song)
        }
        .sheet(isPresented: $showsVisualizerPicker) {
            VisualizerPicker(onSelect: { show(visualizer: true) })
        }
        .sheet(item: $changingVideo) { song in
            ChangeVideoSheet(song: song)
        }
        .modifier(ClassicWhenSideways(isPlaying: player.currentSong != nil && !showsFullScreenVideo))
        .sheet(isPresented: $showsSkins) {
            SkinPicker(onSelect: { show(visualizer: false) })
        }
        .sheet(isPresented: $showsComputers) {
            RemotePlayerPicker()
        }
        .sheet(isPresented: $sharesTransition) {
            ShareTransitionView()
        }
        .fullScreenCover(isPresented: $showsFullScreenVideo) {
            VideoFullScreenView(watching: nil)
        }
        .task(id: player.currentSong?.id) {
            if let song = player.currentSong { await videos.prepare(song) }
        }
        .onChange(of: videos.isStandingIn) { _, standing in
            if standing, mode == .visualizer { mode = .artwork }
        }
        .onAppear {
            if mode == .artwork, visualizerShown, !videos.wantsVideo { mode = .visualizer }
            #if targetEnvironment(simulator)
            if let wanted = ProcessInfo.processInfo.environment["MUSIC_PLAYER_MODE"].flatMap(PlayerMode.init(rawValue:)) {
                mode = wanted
            }
            #endif
        }
    }

    private func show(visualizer: Bool) {
        visualizerShown = visualizer
        mode = visualizer ? .visualizer : .artwork
    }

    private var playerBody: some View {
        VStack(spacing: 0) {
            if let song = player.currentSong {
                switch shape {
                case .wide, .book:
                    sideBySide(song)
                case .tabletop:
                    tabletop(song)
                case .phone, .shortPhone, .upright:
                    ZStack {
                        if skinCovers {
                            skinScreen(insets: layoutInsets)
                                .ignoresSafeArea()
                                .transition(.opacity)
                        } else {
                            VStack(spacing: 0) { onePlayerColumn }
                                .transition(.opacity)
                        }
                    }
                    .animation(.easeInOut(duration: 0.25), value: skinCovers)
                }
            } else {
                onePlayerColumn
            }
        }
        .animation(.smooth(duration: 0.3), value: shape)
        // The frame takes what is offered and nothing else: `shape` and the art's size come from it, and measured
        // from the content they made each other larger until the art ran off the screen.
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        // Empty space in a stack takes no touches without it. It reaches up through the status bar, where the Duo's
        // top row is drawn.
        .contentShape(ReachingUp(by: layoutInsets.top))
        // In the scrolling modes the vertical pan belongs to the queue and the lyrics.
        .gesture(dismissDrag, including: isScrollingMode ? .subviews : .all)
        .background(alignment: .top) { backdrop }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            // The first measure is not a fold, so nothing glides in from the phone's layout.
            var transaction = Transaction()
            transaction.disablesAnimations = layoutSize == .zero
            withTransaction(transaction) { layoutSize = size }
        }
        .onGeometryChange(for: EdgeInsets.self) { $0.safeAreaInsets } action: { layoutInsets = $0 }
    }

    @ViewBuilder
    private var onePlayerColumn: some View {
        if shape == .shortPhone || shape == .upright {
            statusBarRow
            VideoNote(bottomPadding: 4)
        } else {
            topBar
        }

        if isScrollingMode, let song = player.currentSong {
            CompactHeader(song: song, onExpand: { mode = pictureMode })
                .contentShape(Rectangle())
                .gesture(dismissDrag)
            PlayerStrips()
        } else if showsVideoSwitch, shape == .phone {
            videoSwitch
        }

        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)

        if let song = player.currentSong {
            if !isScrollingMode {
                controls(song)
            }
            bottomRow
        }
    }

    private func sideBySide(_ song: Song) -> some View {
        let isBook = shape == .book
        let paneWidth = max(0, min(largestArt ?? .infinity, layoutSize.width - 24 - 16 - 310))

        return HStack(alignment: .top, spacing: 0) {
            Group {
                if isBook {
                    content
                        .padding(.trailing, 12)
                        .frame(width: max(0, hinge.x))
                        .frame(maxHeight: .infinity)
                } else {
                    content
                        .padding(.top, 12)
                        .padding(.bottom, 8)
                        .frame(width: paneWidth)
                        .frame(maxHeight: .infinity)
                        .padding(.leading, 24)
                        .padding(.trailing, 16)
                        .ignoresSafeArea(edges: .top)
                }
            }

            VStack(spacing: 0) {
                topBar
                if showsVideoSwitch {
                    videoSwitch
                }
                Spacer(minLength: 0)
                controls(song)
                Spacer(minLength: 0)
                bottomRow
            }
            .padding(.leading, isBook ? 12 : 0)
            // A row a few points too wide would push the whole player sideways.
            .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func tabletop(_ song: Song) -> some View {
        VStack(spacing: 0) {
            VStack(spacing: 0) {
                statusBarRow
                VideoNote(bottomPadding: 4)
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .padding(.bottom, 12)
            .frame(height: max(0, hinge.y))

            VStack(spacing: 0) {
                Spacer(minLength: 0)
                controls(song)
                Spacer(minLength: 0)
                bottomRow
            }
            .padding(.top, 12)
            .frame(maxHeight: .infinity)
        }
    }

    @ViewBuilder
    private func controls(_ song: Song) -> some View {
        PlayerStrips()
        PlayerSeekBar(showsSections: mode == .analysis)

        VStack(spacing: 0) {
            PlayerMetadata(song: song, onAbout: { aboutSong = song })
            PlayerDetailLine(song: song)
        }
        .contentShape(Rectangle())
        .gesture(dismissDrag)

        PlayerTransport()
        if !inlinesVolume {
            PlayerVolumeRow()
        }
    }

    private var showsVideoSwitch: Bool {
        videos.isAvailable || videos.wantsVideo
    }

    private var pictureMode: PlayerMode {
        visualizerShown && !videos.wantsVideo ? .visualizer : .artwork
    }

    /// A cover has no interactive dismiss, a sheet cannot go edge to edge, and either takes away the library that
    /// shows behind the player as it is pulled down.
    private var dismissDrag: some Gesture {
        // A drag measured in the view it moves is measured against a moving ruler, and jitters.
        DragGesture(minimumDistance: 18, coordinateSpace: .global)
            .onChanged { value in
                guard abs(value.translation.height) > abs(value.translation.width) else {
                    return
                }
                drag.offset = max(0, value.translation.height)
            }
            .onEnded { value in
                // A drag of the visualiser's own would take the downward pull from this one.
                let dx = value.translation.width
                if mode == .visualizer, abs(dx) > abs(value.translation.height), abs(dx) >= 50 {
                    let program = VisualizerProgram.named(visualizerName)
                    visualizerName = (dx < 0 ? program.next : program.previous).name
                    withAnimation(.spring(response: 0.32, dampingFraction: 0.86)) {
                        drag.offset = 0
                    }
                    return
                }

                let isFarEnough = value.translation.height > 130
                let isFastEnough = value.predictedEndTranslation.height > 320

                if isFarEnough || isFastEnough {
                    onDismiss()
                } else {
                    withAnimation(.spring(response: 0.32, dampingFraction: 0.86)) {
                        drag.offset = 0
                    }
                }
            }
    }

    private var isScrollingMode: Bool {
        mode == .queue || mode == .lyrics || mode == .analysis
    }

    private var topBar: some View {
        HStack(spacing: Metrics.itemSpacing) {
            closeButton

            VStack(spacing: 1) {
                Text("Playing From")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.white.opacity(0.5))
                QueueSourceText()
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.white.opacity(0.85))
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity)

            moreMenu
        }
        .padding(.horizontal, 8)
        .contentShape(Rectangle())
        .gesture(dismissDrag, including: isScrollingMode ? .all : .subviews)
    }

    private var statusBarRow: some View {
        HStack(spacing: 4) {
            closeButton
            if showsVideoSwitch {
                songVideoSwitch(segmentWidth: 70)
            }
            moreMenu
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .contentShape(Rectangle())
        .gesture(dismissDrag, including: isScrollingMode ? .all : .subviews)
        // Centred on the clock: 48 points down a status bar 82 tall on the folded Duo.
        .padding(.top, -min(layoutInsets.top, layoutInsets.top * 0.415 + 22))
    }

    private var closeButton: some View {
        Button {
            onDismiss()
        } label: {
            Image(systemName: "chevron.down")
                .font(.body.weight(.semibold))
                .foregroundStyle(.white.opacity(0.8))
                .frame(minWidth: Metrics.minimumTouchTarget, minHeight: Metrics.minimumTouchTarget)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Close player")
    }

    @ViewBuilder
    private var moreMenu: some View {
        if let song = player.currentSong {
            Menu {
                menuItems(song)
            } label: {
                Image(systemName: "ellipsis")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(.white.opacity(0.8))
                    .frame(
                        width: Metrics.minimumTouchTarget,
                        height: Metrics.minimumTouchTarget
                    )
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("More")
        } else {
            Spacer().frame(width: Metrics.minimumTouchTarget)
        }
    }

    @ViewBuilder
    private func menuItems(_ song: Song) -> some View {
        // No links: pushed inside the player they lead nowhere.
        SongMenu(song: song, showsNavigation: false, showsRating: false, showsQueueItems: false)

        if let albumId = song.albumId, let album = song.album {
            Button("Go to Album", systemImage: "square.stack") {
                appState.navigator.open(.album(AlbumRef(
                    id: albumId, name: album,
                    artist: song.artist, coverArt: song.coverArt
                )))
            }
        }

        if let artistId = song.artistId, let artist = song.artist {
            Button("Go to Artist", systemImage: "music.mic") {
                appState.navigator.open(
                    .artist(ArtistRef(id: artistId, name: artist))
                )
            }
        }

        Button("About This Song", systemImage: "info.circle") {
            aboutSong = song
        }
        Button("Show Similar Tracks", systemImage: "wand.and.stars") {
            similarTo = song
        }
        Button("Time Words…", systemImage: "text.word.spacing") {
            timingWords = song
        }
        Button("Sonic Adventure…", systemImage: Station.adventure(fromID: "", toID: "").symbol) {
            appState.navigator.open(.sonicAdventure(song))
        }
        Button("Rank Against the Queue", systemImage: "rectangle.on.rectangle") {
            appState.navigator.open(.rank(.queue))
        }
        if videos.isAvailable {
            Button("Change Video…", systemImage: "play.rectangle.on.rectangle") {
                changingVideo = song
            }
        }
        Button("Share a Transition…", systemImage: "square.and.arrow.up") {
            sharesTransition = true
        }
        Divider()

        GuestDJMenu()
        PlaybackSpeedMenu()
        Toggle(isOn: keepAwake) {
            Label("Keep Screen On", systemImage: "sun.max")
        }

        SleepTimerMenu()

        Button("Skins…", systemImage: "recordingtape") {
            showsSkins = true
        }
        Button("Select Visualizer…", systemImage: "waveform") {
            showsVisualizerPicker = true
        }
    }

    private func skinScreen(insets: EdgeInsets) -> some View {
        SkinScreen(
            skin: skin,
            insets: insets,
            onLeave: onDismiss,
            onShow: { mode = $0 },
            onHold: { showsSkins = true }
        ) {
            if let song = player.currentSong {
                menuItems(song)
                Divider()
                Button("Show Analysis", systemImage: "chart.bar.xaxis") { mode = .analysis }
                Button("Show Visualizer", systemImage: "waveform") { show(visualizer: true) }
                if videos.isAvailable {
                    Button("Show Video", systemImage: "play.rectangle") { videos.setWantsVideo(true) }
                }
                Button("Play On\u{2026}", systemImage: "desktopcomputer") { showsComputers = true }
            }
        }
    }

    /// Flattened into one texture by `drawingGroup`: the blur was made again at every frame of the dismiss drag.
    @ViewBuilder
    private var backdrop: some View {
        switch playerSettings.background {
        case .ultrablur where player.currentSong?.coverArt == nil:
            // The placeholder, blurred, is a dark square in the middle of the screen.
            Color(white: 0.14)
                .ignoresSafeArea()
        case .ultrablur:
            ArtworkImage(id: player.currentSong?.coverArt, size: .full, cornerRadius: 0)
                // No `aspectRatio`: a cover that is not square would ask for more than the screen.
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .blur(radius: 60, opaque: true)
                .overlay(.black.opacity(0.45))
                .drawingGroup()
                .ignoresSafeArea()
        case .smooth, .flat:
            ArtworkColorBackdrop(coverArt: player.currentSong?.coverArt, isGradient: playerSettings.background == .smooth)
                .ignoresSafeArea()
        }
    }

    @ViewBuilder
    private var content: some View {
        ZStack {
            switch mode {
            case .artwork where showsVideo:
                PlayerVideoPane(namespace: modeNamespace, onFullScreen: { showsFullScreenVideo = true })

            case .artwork where showsSkin:
                skinScreen(insets: EdgeInsets())
                    .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusPlayer))
                    .padding(.horizontal, shape == .wide ? 0 : 20)
                    .padding(.vertical, 8)

            case .artwork:
                ArtworkImage(
                    id: player.currentSong?.coverArt,
                    size: .full,
                    cornerRadius: Metrics.radiusPlayer
                )
                .aspectRatio(1, contentMode: .fit)
                .frame(maxWidth: largestArt, maxHeight: largestArt)
                .padding(.horizontal, shape == .wide ? 0 : 24)
                .shadow(radius: 24, y: 12)
                .scaleEffect(player.isPlaying || !isPhone ? 1 : 0.86)
                .animation(.spring(duration: 0.35), value: player.isPlaying)
                .matchedGeometryEffect(id: "artwork", in: modeNamespace)
                .onTapGesture { show(visualizer: true) }
                .onLongPressGesture { showsVisualizerPicker = true }

            case .queue:
                QueueView()
                    .fadesIntoSeekBar()

            case .lyrics:
                if let song = player.currentSong {
                    LyricsView(song: song)
                        .fadesIntoSeekBar()
                }

            case .analysis:
                if let song = player.currentSong {
                    AnalysisView(song: song)
                        .fadesIntoSeekBar()
                }

            case .visualizer:
                VisualizerView(
                    isPaused: drag.isMoved,
                    onTap: { show(visualizer: false) },
                    onLongPress: { showsVisualizerPicker = true }
                )
            }
        }
        .animation(.easeInOut(duration: 0.25), value: mode)
        .onChange(of: mode) { _, mode in appState.usage.note("now playing: \(mode.rawValue)") }
        .onChange(of: showsVideo) { _, shows in
            if shows { appState.usage.note("now playing: video") }
        }
    }

    private var showsSkin: Bool {
        mode == .artwork && !skin.isEmpty && !showsVideo && player.currentSong != nil
    }

    private var skinCovers: Bool {
        showsSkin && (shape == .phone || shape == .shortPhone || shape == .upright)
    }

    private var showsVideo: Bool {
        videos.wantsVideo && videos.isStandingIn
    }

    private var videoSwitch: some View {
        VStack(spacing: 4) {
            songVideoSwitch(segmentWidth: 84)
            VideoNote()
        }
        .padding(.bottom, 6)
        .animation(.easeInOut(duration: 0.2), value: videos.showing)
    }

    private func songVideoSwitch(segmentWidth: CGFloat) -> some View {
        SongVideoSwitch(
            segmentWidth: segmentWidth,
            onVideo: { mode = .artwork },
            onChangeVideo: { changingVideo = $0 }
        )
    }

    private var bottomRow: some View {
        HStack {
            if inlinesVolume {
                InlineVolume()
                Spacer()
            }
            modeButton(.lyrics, "quote.bubble")
            Spacer()
            modeButton(.analysis, "chart.bar.xaxis")
            Spacer()
            modeButton(.artwork, "photo")
            Spacer()
            modeButton(.visualizer, "waveform")
            Spacer()
            modeButton(.queue, "list.bullet")
            Spacer()
            RemotePlayerButton()
            Spacer()
            // Given a minimum instead, the glyph grows to fill the row.
            AudioRoutePicker()
                .frame(width: 22, height: 22)
                .frame(width: Metrics.minimumTouchTarget, height: Metrics.minimumTouchTarget)
        }
        .padding(.horizontal, shape == .wide ? 4 : 20)
        .padding(.top, 4)
        .padding(.bottom, 4)
    }

    /// Not every symbol has a `.fill` variant, and an unknown name draws nothing.
    private func modeButton(_ target: PlayerMode, _ symbol: String) -> some View {
        let isSelected = mode == target

        return Button {
            mode = isSelected ? pictureMode : target
        } label: {
            Image(systemName: symbol)
                .font(.title3.weight(isSelected ? .bold : .regular))
                .foregroundStyle(isSelected ? Color.appTint : .white.opacity(0.6))
                .frame(minWidth: Metrics.minimumTouchTarget, minHeight: Metrics.minimumTouchTarget)
        }
        .accessibilityLabel(String(describing: target).capitalized)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }
}

private extension View {
    func fadesIntoSeekBar(_ fade: CGFloat = 28) -> some View {
        contentMargins(.bottom, fade, for: .scrollContent)
            .mask {
                VStack(spacing: 0) {
                    Color.black
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom)
                        .frame(height: fade)
                }
            }
    }
}

private struct ReachingUp: Shape {
    var by: CGFloat

    func path(in rect: CGRect) -> Path {
        Path(CGRect(x: rect.minX, y: rect.minY - by, width: rect.width, height: rect.height + by))
    }
}
