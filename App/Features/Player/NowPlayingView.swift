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
    /// Called instead of `dismiss()`: this is no longer a modal, it is a layer drawn
    /// above the library, so closing it is the presenter's business.
    var onDismiss: () -> Void = {}

    @State private var mode: PlayerMode = .artwork
    /// Written by a sideways swipe over the visualiser; `VisualizerView` reads the same key.
    @AppStorage(VisualizerProgram.storageKey) private var visualizerName = VisualizerProgram.defaultName
    /// The visualiser was turned over in place of the artwork, kept across launches: only the
    /// program was remembered, so every launch came back to the artwork.
    @AppStorage("visualizer.shown") private var visualizerShown = false
    @State private var drag = DismissDrag()
    @State private var similarTo: Song?
    @State private var aboutSong: Song?
    @State private var showsVisualizerPicker = false
    @State private var timingWords: Song?
    /// Change Video, for this song.
    @State private var changingVideo: Song?
    @State private var showsFullScreenVideo = false
    @Namespace private var modeNamespace
    /// The player's own size, for `shape`, and the bars around it, for `hinge`.
    @State private var layoutSize = CGSize.zero
    @State private var layoutInsets = EdgeInsets()

    private var player: RustPlaybackController { appState.player }

    /// The unfolded iPhone Duo's shapes, measured on its simulator (11-29): 669 x 951 points
    /// upright, 951 x 669 wide; half folded, wide is a book (left and right pages) and upright
    /// a little laptop (a standing half and a flat one). Folded, the Duo's outer screen is a
    /// short phone, some 466 x 575 inside its bars, where the art is short of height rather
    /// than width; any other iPhone is a phone.
    private enum Shape {
        case phone, shortPhone, upright, wide, book, tabletop
    }

    private var shape: Shape {
        let halfFolded = HingeState.shared.isHalfFolded
        if FoldShape.isWide(layoutSize) { return halfFolded ? .book : .wide }
        if FoldShape.isUpright(layoutSize) { return halfFolded ? .tabletop : .upright }
        // The tallest iPhone inside its bars is about twice as tall as it is wide, the
        // shortest 1.7 times; the folded Duo 1.25.
        if layoutSize.width > 0, layoutSize.height < layoutSize.width * 1.5 { return .shortPhone }
        return .phone
    }

    /// One column on a phone, which shrinks the art a little while paused.
    private var isPhone: Bool {
        shape == .phone || shape == .shortPhone
    }

    /// The art's largest side opened out flat; nil folded, where the screen limits it.
    private var largestArt: CGFloat? {
        switch shape {
        case .wide: 470
        case .upright: 500
        default: nil
        }
    }

    /// Where the fold is, in the player's own space: the middle of the screen, which is not
    /// the middle of the player when the status bar and the home bar differ.
    private var hinge: CGPoint {
        CGPoint(
            x: (layoutInsets.leading + layoutSize.width + layoutInsets.trailing) / 2 - layoutInsets.leading,
            y: (layoutInsets.top + layoutSize.height + layoutInsets.bottom) / 2 - layoutInsets.top
        )
    }

    /// Upright and unfolded, the volume goes beside the mode buttons: the row it had to itself
    /// was what kept the art from the screen's width. A computer's volume, while one is played
    /// to, says where the music is and keeps its own row.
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
        // Its own stack: without one, the artist name and the menu's "Go to Album" are
        // links with nowhere to push, which is to say dead. Browsing from inside the
        // player is also what Plexamp does.
        // The offset belongs out here, on the outermost layer.
        //
        // Applied inside the stack it moved only the *content*: the navigation stack's
        // own surface stayed exactly where it was and went on painting an opaque
        // background, so pulling the player down revealed a black wall rather than the
        // library. Whatever layer is opaque has to be the layer that moves.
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
            // Choosing one from the artwork shows it, as in Plexamp.
            VisualizerPicker(onSelect: { show(visualizer: true) })
        }
        .sheet(item: $changingVideo) { song in
            ChangeVideoSheet(song: song)
        }
        .fullScreenCover(isPresented: $showsFullScreenVideo) {
            VideoFullScreenView(watching: nil)
        }
        // The song's video looked up while the player is open, so the switch is quick.
        .task(id: player.currentSong?.id) {
            if let song = player.currentSong { await videos.prepare(song) }
        }
        // A video starting is shown, rather than left behind the visualiser; one chosen
        // while it plays stays.
        .onChange(of: videos.isStandingIn) { _, standing in
            if standing, mode == .visualizer { mode = .artwork }
        }
        .onAppear {
            if mode == .artwork, visualizerShown, !videos.wantsVideo { mode = .visualizer }
            #if targetEnvironment(simulator)
            // The Duo look's pictures of each mode (duo-look.yml).
            if let wanted = ProcessInfo.processInfo.environment["MUSIC_PLAYER_MODE"].flatMap(PlayerMode.init(rawValue:)) {
                mode = wanted
            }
            #endif
        }
    }

    /// The artwork turned over to the visualiser or back, by them: remembered.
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
                    onePlayerColumn
                }
            } else {
                onePlayerColumn
            }
        }
        // Folding or unfolding: the art glides to its new place (`matchedGeometryEffect`)
        // and the rest fades across, quickly (decided 11-30).
        .animation(.smooth(duration: 0.3), value: shape)
        // What the player is offered, whatever is inside it: `shape` and the art's size are
        // worked out from this, so measured from the content -- the art included -- a few
        // points too many made the next measure bigger, the art bigger again, and so on
        // until it ran off the screen (11-30). Zero minimums make the frame take the space
        // offered and nothing else.
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        // `contentShape` is the fix for "it only works on the album art": empty layout
        // space in a stack is not hit-testable, so a drag starting to the right of the
        // title was landing on nothing at all. The artwork worked only because an image
        // is opaque. This makes the whole screen a drag surface.
        //
        // Up through the status bar too: the shape decides what in the player can be
        // touched at all, and the Duo's top row is drawn up there, beside the clock, where
        // a plain rectangle left its buttons dead (reported 12-01).
        .contentShape(ReachingUp(by: layoutInsets.top))
        // Masked off in the scrolling modes, where the queue and lyrics own the vertical
        // pan; the top bar and the title block carry the gesture there instead.
        .gesture(dismissDrag, including: isScrollingMode ? .subviews : .all)
        .background(alignment: .top) { backdrop }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            // The first measure, as the player opens, is not a fold: no gliding in from the
            // phone's layout.
            var transaction = Transaction()
            transaction.disablesAnimations = layoutSize == .zero
            withTransaction(transaction) { layoutSize = size }
        }
        .onGeometryChange(for: EdgeInsets.self) { $0.safeAreaInsets } action: { layoutInsets = $0 }
    }

    /// The player as one column: the phone's, and the unfolded Duo's upright, where the art
    /// grows to the width.
    @ViewBuilder
    private var onePlayerColumn: some View {
        // Folded and upright unfolded, the top bar up beside the clock (decided 11-30).
        if shape == .shortPhone || shape == .upright {
            statusBarRow
            VideoNote(bottomPadding: 4)
        } else {
            topBar
        }

        if isScrollingMode, let song = player.currentSong {
            // Lyrics, the analysis and Up Next take the screen: the song shrinks to a row over them,
            // and the whole player comes back with a tap on it. With all of it in
            // place they had a third of the screen -- four lines, or three songs.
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

    /// Unfolded and wide, or half folded into a book: two columns, nothing across the top.
    /// What to look at is on the left -- the art, the lyrics, Up Next, the visualiser or the
    /// video, as the mode buttons choose -- and the rest of the player stays on the right
    /// whichever it is: the controls moving across for the lyrics was a jolt (decided,
    /// 11-30). Wide, the left runs from the very top, the clock and the rest of the status
    /// bar being over on the right, and is as wide as the controls leave; as a book, the
    /// columns are the two pages and the fold runs between them.
    private func sideBySide(_ song: Song) -> some View {
        let isBook = shape == .book
        // As wide as the art at its largest (`largestArt`), and never so wide the controls
        // lose what the transport and the mode buttons need in a row: the controls have the
        // rest, as room rather than as bigger controls (decided 11-30).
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
                        // The same margin as the controls keep from the right edge: at 12
                        // the art sat lopsided against the left (decided 11-30).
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
            // Never wider than what is left: a row a few points too wide would push the
            // whole player sideways.
            .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// Half folded upright, standing like a little laptop: what to look at on the standing
    /// half -- the art, the lyrics, the visualiser, Up Next or the video, as the mode buttons
    /// choose -- and everything to touch on the flat half (decided 11-30).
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

    /// Everything under the picture, in the Linux player's order: the seekbar under the
    /// cover, then the three centred lines and the codec line with the stars and the heart
    /// in it, the transport and the volume.
    @ViewBuilder
    private func controls(_ song: Song) -> some View {
        PlayerStrips()
        PlayerSeekBar(showsSections: mode == .analysis)

        // The title block is its own drag surface. It is the natural place to
        // grab from and it never scrolls, so nothing competes for the gesture.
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

    /// The side of the picture that was up before the lyrics or the queue.
    private var pictureMode: PlayerMode {
        visualizerShown && !videos.wantsVideo ? .visualizer : .artwork
    }

    // MARK: - Dismissal

    /// The dismiss gesture, entirely hand-rolled.
    ///
    /// `fullScreenCover` had no interactive dismiss, and a `sheet` cannot go edge to edge
    /// on a screen that is mostly artwork. It is now neither: the player is a layer above
    /// the library, which is what lets the library show through as it is pulled down --
    /// a modal removes the presenting view from the hierarchy entirely, so there was
    /// literally nothing behind it to see.
    private var dismissDrag: some Gesture {
        // `.global` is the whole fix, and the reason this kept feeling broken no matter
        // what else was tuned: the gesture is attached to the same view that
        // `DismissOffset` moves, and a `DragGesture` measures translation in its
        // own **local** space. So the finger moved the view, the view moved the space the
        // finger was being measured in, and the next reading was taken against a moved
        // ruler -- a feedback loop that reads as jitter. A global space does not move with
        // the thing being dragged.
        DragGesture(minimumDistance: 18, coordinateSpace: .global)
            .onChanged { value in
                // Vertical drags only. A sideways swipe is not a dismissal, and tracking
                // it made the screen twitch whenever a horizontal gesture began.
                guard abs(value.translation.height) > abs(value.translation.width) else {
                    return
                }
                // Downward only: allowing up would let the screen be pulled off the top.
                drag.offset = max(0, value.translation.height)
            }
            .onEnded { value in
                // Over the visualiser, a mostly sideways swipe is Plexamp's next or
                // previous visualiser. Read here rather than by a drag of the visualiser's
                // own, which would take the downward pull from this one.
                let dx = value.translation.width
                if mode == .visualizer, abs(dx) > abs(value.translation.height), abs(dx) >= 50 {
                    let program = VisualizerProgram.named(visualizerName)
                    visualizerName = (dx < 0 ? program.next : program.previous).name
                    // A swipe can start downward enough to have moved the player.
                    withAnimation(.spring(response: 0.32, dampingFraction: 0.86)) {
                        drag.offset = 0
                    }
                    return
                }

                // Distance *or* speed, so a quick flick works without travelling far.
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

    /// A visible close button as well as the gesture: the previous version had only a
    /// 5pt capsule that happened to be tappable, which is not an affordance.
    /// Queue, lyrics and the analysis own the vertical scroll, so a full-screen drag would
    /// fight them. The visualiser and artwork do not scroll, so there it can cover everything.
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

    /// The top bar up in the status bar, left of the clock, which is the only thing in it on
    /// the Duo: the close button, Song | Video and the menu, and the art has the rows they
    /// were in. Folded, upright unfolded, and on the standing half of a tabletop. "Playing
    /// From" has no room, and the queue says it (decided 11-30).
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
        // Centred on the clock: 48 pt down a status bar 82 tall on the folded Duo, and
        // as far down the bar as that, wherever it is taller or shorter.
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
                // No Rate and Note here: the score is already on screen a few points
                // below, and a heart is what marks a favourite now — one meaning per glyph.
                // `showsNavigation: false` because the menu's own Go to Album/Artist
                // are `NavigationLink`s, which push *inside* the player — the dead end
                // this screen's own jumps avoid. Replaced below with jumps.
                // No queue items either: this song is already playing, so Play Next and
                // Add to Queue would only queue a second copy of it.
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
                // This song against the rest of the queue, two at a time (`CompareView`).
                Button("Rank Against the Queue", systemImage: "rectangle.on.rectangle") {
                    appState.navigator.open(.rank(.queue))
                }
                if videos.isAvailable {
                    Button("Change Video…", systemImage: "play.rectangle.on.rectangle") {
                        changingVideo = song
                    }
                }
                Divider()

                GuestDJMenu()
                PlaybackSpeedMenu()
                // Next to the sleep timer deliberately: one puts the music to sleep,
                // the other stops the screen doing it, and they get reached for in the
                // same moments — lyrics propped up on a desk, or a long mix.
                Toggle(isOn: keepAwake) {
                    Label("Keep Screen On", systemImage: "sun.max")
                }

                SleepTimerMenu()

                Button("Select Visualizer…", systemImage: "waveform") {
                    showsVisualizerPicker = true
                }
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

    /// Blurred artwork behind everything: the only place colour comes from content.
    ///
    /// `drawingGroup()` is not decoration. A 60pt blur over a full-screen image was
    /// being recomputed on every frame of the dismiss drag, which is what made the
    /// gesture stutter. Flattened into one texture, moving it is nearly free.
    @ViewBuilder
    private var backdrop: some View {
        switch playerSettings.background {
        case .ultrablur where player.currentSong?.coverArt == nil:
            // Nothing to blur: the placeholder, blurred, drew as a dark square in the middle
            // of the screen rather than filling it (seen on the Duo look, 11-30).
            Color(white: 0.14)
                .ignoresSafeArea()
        case .ultrablur:
            ArtworkImage(id: player.currentSong?.coverArt, size: .full, cornerRadius: 0)
                // Fills whatever it is given and crops the rest, which is all a backdrop has
                // to do. No `aspectRatio`: that asks the art how big it wants to be, and the
                // answer for a non-square cover is "bigger than this".
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .blur(radius: 60, opaque: true)
                .overlay(.black.opacity(0.45))
                .drawingGroup()
                .ignoresSafeArea()
        case .smooth, .flat:
            // Plexamp's other two: the artwork's own colour, as a gradient or flat.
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

            case .artwork:
                ArtworkImage(
                    id: player.currentSong?.coverArt,
                    size: .full,
                    cornerRadius: Metrics.radiusPlayer
                )
                .aspectRatio(1, contentMode: .fit)
                // Unfolded, no bigger than 500 upright and a little smaller wide: as large as it
                // would go was too big, either way up (decided 11-30).
                .frame(maxWidth: largestArt, maxHeight: largestArt)
                // Wide, the column it is in has the margin.
                .padding(.horizontal, shape == .wide ? 0 : 24)
                .shadow(radius: 24, y: 12)
                // One small motion cue that makes the screen feel alive. On the phone only:
                // unfolded, the art stays its size paused, as they want it (11-29).
                .scaleEffect(player.isPlaying || !isPhone ? 1 : 0.86)
                .animation(.spring(duration: 0.35), value: player.isPlaying)
                .matchedGeometryEffect(id: "artwork", in: modeNamespace)
                // Plexamp's artwork is the visualiser's other side: a tap turns it over,
                // a long press picks which one.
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

    // MARK: - Video

    /// The song's video is on screen instead of its artwork.
    private var showsVideo: Bool {
        videos.wantsVideo && videos.isStandingIn
    }

    /// YouTube Music's Song | Video switch. A long press is Change Video.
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
            // Chosen from the lyrics or the visualiser: it is asking to see it.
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
            // Fixed, not a minimum: this is a fixed-size glyph rather than text, and a
            // minimum let it grow to fill the row. Centred in a touch-target-sized box.
            AudioRoutePicker()
                .frame(width: 22, height: 22)
                .frame(width: Metrics.minimumTouchTarget, height: Metrics.minimumTouchTarget)
        }
        // Wide, in a column only just wide enough for it.
        .padding(.horizontal, shape == .wide ? 4 : 20)
        .padding(.top, 4)
        .padding(.bottom, 4)
    }

    /// Selection is shown by tint and weight, not by swapping in a `.fill` variant.
    /// Appending ".fill" was a guess that does not hold: `waveform.fill` and
    /// `list.bullet.fill` are not real symbols, and an unknown name renders as blank.
    private func modeButton(_ target: PlayerMode, _ symbol: String) -> some View {
        let isSelected = mode == target

        return Button {
            // Leaving the lyrics or the queue goes back to whichever side was up.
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
    /// Queue and lyrics stop at the seekbar, and a row used to end there dead, cut
    /// through the middle -- a wrapped lyric lost its second line. They fade out over the
    /// last stretch instead, and their scrolling ends that far up, so the last row can
    /// still be brought clear of the fade.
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

/// A view's rectangle and `by` points above it.
private struct ReachingUp: Shape {
    var by: CGFloat

    func path(in rect: CGRect) -> Path {
        Path(CGRect(x: rect.minX, y: rect.minY - by, width: rect.width, height: rect.height + by))
    }
}
