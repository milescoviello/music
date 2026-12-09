import CoreImage
import SwiftUI

enum PlayerMode: String, CaseIterable {
    case artwork, queue, lyrics, visualizer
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

    /// The artwork turned over to the visualiser or back, by him: remembered.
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
        // and the rest fades across, quickly (his call, 11-30).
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
        // a plain rectangle left its buttons dead (his report, 12-01).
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
        // Folded and upright unfolded, the top bar up beside the clock (his calls, 11-30).
        if shape == .shortPhone || shape == .upright {
            statusBarRow
            if let note = videoNote {
                videoNoteText(note)
                    .padding(.bottom, 4)
            }
        } else {
            topBar
        }

        if isScrollingMode, let song = player.currentSong {
            // Lyrics and Up Next take the screen: the song shrinks to a row over them,
            // and the whole player comes back with a tap on it. With all of it in
            // place they had a third of the screen -- four lines, or three songs.
            compactHeader(song)
                .contentShape(Rectangle())
                .gesture(dismissDrag)
            resumeStrip
            unreachableStrip
            troubleStrip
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
    /// whichever it is: the controls moving across for the lyrics was a jolt (his call,
    /// 11-30). Wide, the left runs from the very top, the clock and the rest of the status
    /// bar being over on the right, and is as wide as the controls leave; as a book, the
    /// columns are the two pages and the fold runs between them.
    private func sideBySide(_ song: Song) -> some View {
        let isBook = shape == .book
        // As wide as the art at its largest (`largestArt`), and never so wide the controls
        // lose what the transport and the mode buttons need in a row: the controls have the
        // rest, as room rather than as bigger controls (his call, 11-30).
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
                        // the art sat lopsided against the left (his call, 11-30).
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
    /// choose -- and everything to touch on the flat half (his call, 11-30).
    private func tabletop(_ song: Song) -> some View {
        VStack(spacing: 0) {
            VStack(spacing: 0) {
                statusBarRow
                if let note = videoNote {
                    videoNoteText(note)
                        .padding(.bottom, 4)
                }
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
        resumeStrip
        unreachableStrip
        troubleStrip
        PlayerSeekBar()

        // The title block is its own drag surface. It is the natural place to
        // grab from and it never scrolls, so nothing competes for the gesture.
        VStack(spacing: 0) {
            metadata(song)
            PlayerDetailLine(song: song)
        }
        .contentShape(Rectangle())
        .gesture(dismissDrag)

        transport
        if !inlinesVolume {
            volumeRow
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
    /// Queue and lyrics own the vertical scroll, so a full-screen drag would fight
    /// them. The visualiser and artwork do not scroll, so there it can cover everything.
    private var isScrollingMode: Bool {
        mode == .queue || mode == .lyrics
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
    /// From" has no room, and the queue says it (his calls, 11-30).
    private var statusBarRow: some View {
        HStack(spacing: 4) {
            closeButton
            if showsVideoSwitch {
                videoSwitchCapsule(segmentWidth: 70)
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
                videoPane

            case .artwork:
                ArtworkImage(
                    id: player.currentSong?.coverArt,
                    size: .full,
                    cornerRadius: Metrics.radiusPlayer
                )
                .aspectRatio(1, contentMode: .fit)
                // Unfolded, no bigger than 500 upright and a little smaller wide: as large as it
                // would go was too big, either way up (his calls, 11-30).
                .frame(maxWidth: largestArt, maxHeight: largestArt)
                // Wide, the column it is in has the margin.
                .padding(.horizontal, shape == .wide ? 0 : 24)
                .shadow(radius: 24, y: 12)
                // One small motion cue that makes the screen feel alive. On the phone only:
                // unfolded, the art stays its size paused, as he wants it (11-29).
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
            videoSwitchCapsule(segmentWidth: 84)

            if let note = videoNote {
                videoNoteText(note)
            }
        }
        .padding(.bottom, 6)
        .animation(.easeInOut(duration: 0.2), value: videos.showing)
    }

    private func videoSwitchCapsule(segmentWidth: CGFloat) -> some View {
        HStack(spacing: 0) {
            switchSegment("Song", isOn: !videos.wantsVideo, width: segmentWidth) { videos.setWantsVideo(false) }
            switchSegment("Video", isOn: videos.wantsVideo, width: segmentWidth) {
                videos.setWantsVideo(true)
                // Chosen from the lyrics or the visualiser: it is asking to see it.
                if videos.wantsVideo { mode = .artwork }
            }
        }
        .padding(3)
        .background(.white.opacity(0.12), in: Capsule())
        .contextMenu {
            if let song = player.currentSong, videos.isAvailable {
                Button("Change Video…", systemImage: "play.rectangle.on.rectangle") {
                    changingVideo = song
                }
            }
        }
    }

    private func videoNoteText(_ note: String) -> some View {
        Text(note)
            .font(.caption)
            .foregroundStyle(.white.opacity(0.6))
            .transition(.opacity)
    }

    private func switchSegment(_ title: String, isOn: Bool, width: CGFloat, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(isOn ? .black : .white.opacity(0.8))
                .frame(width: width, height: 30)
                .background { if isOn { Capsule().fill(.white) } }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? [.isSelected] : [])
    }

    /// Why Video is chosen but the artwork shows.
    private var videoNote: String? {
        guard videos.wantsVideo else { return nil }
        if !videos.isAvailable { return "Videos aren't reachable right now" }
        switch videos.showing {
        case .noVideo: return "No video for this song"
        case .failed: return "The video wouldn't play · playing the song"
        default: return nil
        }
    }

    private var videoPane: some View {
        VideoSurface(engine: videos.engine)
            .aspectRatio(16 / 9, contentMode: .fit)
            .clipShape(RoundedRectangle(cornerRadius: Metrics.radiusPlayer, style: .continuous))
            .overlay {
                if videos.showing == .loading || videos.progress.isWaiting {
                    ProgressView().tint(.white)
                }
            }
            .overlay {
                // Taps here rather than on the picture, which takes none: the player's
                // pull-down has to work over the video as it does over the artwork.
                Color.clear
                    .contentShape(Rectangle())
                    .onTapGesture(count: 2) { showsFullScreenVideo = true }
            }
            .overlay(alignment: .bottomTrailing) {
                Button {
                    showsFullScreenVideo = true
                } label: {
                    Image(systemName: "arrow.up.left.and.arrow.down.right")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.white)
                        .padding(8)
                        .background(.black.opacity(0.45), in: Circle())
                        .frame(width: Metrics.minimumTouchTarget, height: Metrics.minimumTouchTarget)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("Full screen")
                .padding(4)
            }
            .padding(.horizontal, 12)
            .shadow(radius: 24, y: 12)
            .matchedGeometryEffect(id: "artwork", in: modeNamespace)
    }

    /// The song as a row over the lyrics or the queue: the cover, the title and artist, play
    /// and next, and how far through it is. The cover and the words bring the player back.
    private func compactHeader(_ song: Song) -> some View {
        HStack(spacing: Metrics.itemSpacing) {
            Button {
                mode = pictureMode
            } label: {
                HStack(spacing: Metrics.itemSpacing) {
                    ArtworkImage(id: song.coverArt, size: .thumb, cornerRadius: Metrics.radiusThumb)
                        .frame(width: Metrics.thumbPlaylist, height: Metrics.thumbPlaylist)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(song.title)
                            .font(.headline)
                            .lineLimit(1)
                        if let artist = song.artist {
                            Text(artist)
                                .font(.subheadline)
                                .foregroundStyle(.white.opacity(0.6))
                                .lineLimit(1)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint("Shows the whole player")

            Button { player.togglePlayPause() } label: {
                Image(systemName: player.isPlaying ? "pause.fill" : "play.fill")
                    .font(.title2)
                    .frame(width: Metrics.minimumTouchTarget, height: Metrics.minimumTouchTarget)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel(player.isPlaying ? "Pause" : "Play")

            Button { player.next() } label: {
                Image(systemName: "forward.fill")
                    .font(.title3)
                    .frame(width: Metrics.minimumTouchTarget, height: Metrics.minimumTouchTarget)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Next track")
            .disabled(!player.canGoNext)
        }
        .foregroundStyle(.white)
        .padding(.horizontal, Metrics.gutter)
        .padding(.vertical, 8)
        .overlay(alignment: .bottom) {
            CompactProgress()
                .padding(.horizontal, Metrics.gutter)
        }
        .transition(.opacity)
    }

    /// The Linux player's three lines, centred: the artist, the title in bold, the album
    /// and its year dimmer. The artist and album lead to their pages, the title to what
    /// the song is about.
    private func metadata(_ song: Song) -> some View {
        VStack(spacing: 1) {
            // Tappable, because "who is this" is the most common next question and
            // the menu is two taps away.
            //
            // A **jump**, not a push: pushing inside the player leaves you on an
            // artist page with no tab bar and no player bar, because the player is a
            // layer above both. `Navigator` closes the player and opens it in Library
            // instead, where the chrome is.
            if let artist = song.artist {
                Button {
                    guard let artistId = song.artistId else { return }
                    appState.navigator.open(.artist(ArtistRef(id: artistId, name: artist)))
                } label: {
                    Text(artist)
                        .font(.headline)
                        .lineLimit(1)
                }
                .buttonStyle(.plain)
            }

            // The title opens what the song is about: "what is this one about" is the
            // question a song playing raises.
            Button {
                aboutSong = song
            } label: {
                Text(song.title)
                    .font(.headline.weight(.heavy))
                    .lineLimit(1)
            }
            .buttonStyle(.plain)
            .accessibilityHint("Shows what the song is about")

            // The album, on screen rather than two taps into a menu, with its year.
            if let album = song.album {
                Button {
                    guard let albumId = song.albumId else { return }
                    appState.navigator.open(.album(AlbumRef(
                        id: albumId,
                        name: album,
                        artist: song.artist,
                        coverArt: song.coverArt
                    )))
                } label: {
                    Text(album + (song.year.map { " (\($0))" } ?? ""))
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.white.opacity(0.6))
                        .lineLimit(1)
                }
                .buttonStyle(.plain)
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 24)
        .padding(.top, 6)
        .contentShape(Rectangle())
    }

    /// Shown for a few seconds when playback started part-way through a long track.
    ///
    /// A silent auto-seek with no way back is the failure mode this exists to avoid: the
    /// strip says where it resumed from and offers the undo, then gets out of the way.
    @ViewBuilder
    private var resumeStrip: some View {
        if let notice = appState.player.resumeNotice,
           notice.songID == appState.player.currentSong?.id {
            HStack(spacing: 10) {
                Image(systemName: "clock.arrow.circlepath")
                    .font(.caption)
                Text("Resumed from \(Int(notice.seconds).asDuration)")
                    .font(.caption)
                Button("Start over") {
                    appState.player.startOver()
                }
                .font(.caption.weight(.semibold))
            }
            .foregroundStyle(.white.opacity(0.85))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(.ultraThinMaterial, in: Capsule())
            .padding(.top, 8)
            .transition(.opacity)
            .task(id: notice) {
                try? await Task.sleep(for: .seconds(8))
                guard !Task.isCancelled else { return }
                withAnimation(.easeOut(duration: 0.3)) {
                    appState.player.resumeNotice = nil
                }
            }
        }
    }

    /// Shown while the track playing could not be fetched because the server did not
    /// answer: why it stopped, and the way to try again.
    @ViewBuilder
    private var unreachableStrip: some View {
        let player = appState.player
        if let songID = player.unreachableSongID, songID == player.currentSong?.id {
            HStack(spacing: 10) {
                Image(systemName: "wifi.exclamationmark")
                    .font(.caption)
                // Playing here means a try is under way.
                Text(player.isPlaying ? "Trying the server again…" : "Can't reach the server")
                    .font(.caption)
                if !player.isPlaying {
                    Button("Try Again") {
                        player.play()
                    }
                    .font(.caption.weight(.semibold))
                }
            }
            .foregroundStyle(.white.opacity(0.85))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(.ultraThinMaterial, in: Capsule())
            .padding(.top, 8)
            .transition(.opacity)
        }
    }

    /// A song that would not play though the server answered (`RustPlaybackController.playTrouble`):
    /// being asked for again, gone past, or -- too many in a row -- stopped at.
    @ViewBuilder
    private var troubleStrip: some View {
        if let trouble = player.playTrouble, let text = trouble.line(current: player.currentSong?.id) {
            HStack(spacing: 10) {
                Image(systemName: "exclamationmark.triangle")
                    .font(.caption)
                Text(text)
                    .font(.caption)
                    .lineLimit(1)
                switch trouble.step {
                case .retrying:
                    Button("Skip") { player.next() }
                        .font(.caption.weight(.semibold))
                case .stopped:
                    Button("Try Again") { player.play() }
                        .font(.caption.weight(.semibold))
                case .skipped:
                    EmptyView()
                }
            }
            .foregroundStyle(.white.opacity(0.85))
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(.ultraThinMaterial, in: Capsule())
            .padding(.top, 8)
            .padding(.horizontal, Metrics.gutter)
            .transition(.opacity)
            .task(id: trouble) {
                guard trouble.step == .skipped else { return }
                try? await Task.sleep(for: .seconds(8))
                guard !Task.isCancelled else { return }
                withAnimation(.easeOut(duration: 0.3)) { player.dismissTrouble(trouble) }
            }
        }
    }

    private var transport: some View {
        let showsSkip = playerSettings.showsSkipButtons

        return HStack(spacing: showsSkip ? 16 : 28) {
            ShuffleButton()

            if showsSkip {
                Button { player.skip(by: -Double(playerSettings.skipBackSeconds)) } label: {
                    Image(systemName: "gobackward.\(playerSettings.skipBackSeconds)").font(.title3)
                }
                .accessibilityLabel("Back \(playerSettings.skipBackSeconds) seconds")
            }

            Button { player.previous() } label: {
                Image(systemName: "backward.fill").font(.title2)
            }
            .accessibilityLabel("Previous track")

            Button { player.togglePlayPause() } label: {
                Image(systemName: player.isPlaying ? "pause.circle.fill" : "play.circle.fill")
                    .font(.system(size: 56))
            }
            .accessibilityLabel(player.isPlaying ? "Pause" : "Play")

            Button { player.next() } label: {
                Image(systemName: "forward.fill").font(.title2)
            }
            .accessibilityLabel("Next track")

            if showsSkip {
                Button { player.skip(by: Double(playerSettings.skipForwardSeconds)) } label: {
                    Image(systemName: "goforward.\(playerSettings.skipForwardSeconds)").font(.title3)
                }
                .accessibilityLabel("Forward \(playerSettings.skipForwardSeconds) seconds")
            }

            RepeatButton()
        }
        .foregroundStyle(.white)
        .padding(.top, Metrics.itemSpacing)
    }

    /// The system slider, flanked by the usual two icons so it reads as volume rather
    /// than a second progress bar. While a computer is being played to, that computer's
    /// volume instead, and where the music is.
    private var volumeRow: some View {
        Group {
            if let session = remotes.session {
                RemoteVolumeRow(session: session)
            } else {
                HStack(spacing: 10) {
                    Image(systemName: "speaker.fill")
                    SystemVolumeSlider()
                    Image(systemName: "speaker.wave.3.fill")
                }
            }
        }
        .font(.caption2)
        .foregroundStyle(.white.opacity(0.5))
        .padding(.horizontal, 24)
        .padding(.top, Metrics.itemSpacing)
    }

    /// The volume as part of the bottom row: see `inlinesVolume`.
    private var inlineVolume: some View {
        HStack(spacing: 6) {
            Image(systemName: "speaker.fill")
            SystemVolumeSlider()
        }
        .font(.caption2)
        .foregroundStyle(.white.opacity(0.5))
        .frame(width: 170)
    }

    private var bottomRow: some View {
        HStack {
            if inlinesVolume {
                inlineVolume
                Spacer()
            }
            modeButton(.lyrics, "quote.bubble")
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

// The three things the player shows that are about the queue rather than the track:
// views of their own, so that reading `queue` for them makes a queue edit redraw them and
// not the whole player.

/// How far through the song is, as a hairline under the compact header: a view of its own,
/// so the 4 Hz time redraws the line and not the player.
private struct CompactProgress: View {
    @Environment(AppState.self) private var appState

    var body: some View {
        let player = appState.player
        let fraction = player.duration > 0 ? min(max(player.elapsed / player.duration, 0), 1) : 0
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(.white.opacity(0.15))
                Capsule().fill(.white.opacity(0.7))
                    .frame(width: proxy.size.width * fraction)
            }
        }
        .frame(height: 2)
        .accessibilityHidden(true)
    }
}

/// Where the queue came from: "Glass Harbor", or just "Queue".
private struct QueueSourceText: View {
    @Environment(AppState.self) private var appState

    var body: some View {
        let described = appState.player.queue.sourceDescription
        Text(described.isEmpty ? "Queue" : described)
    }
}

private struct ShuffleButton: View {
    @Environment(AppState.self) private var appState

    var body: some View {
        let player = appState.player
        Button { player.toggleShuffle() } label: {
            Image(systemName: "shuffle")
                .foregroundStyle(player.queue.isShuffled ? Color.appTint : .white.opacity(0.7))
        }
        .accessibilityLabel(player.queue.isShuffled ? "Shuffle on" : "Shuffle off")
    }
}

private struct RepeatButton: View {
    @Environment(AppState.self) private var appState

    var body: some View {
        let player = appState.player
        Button { player.cycleRepeat() } label: {
            Image(systemName: player.queue.repeatMode.symbol)
                .foregroundStyle(
                    player.queue.repeatMode == .off ? .white.opacity(0.7) : Color.appTint
                )
        }
        .accessibilityLabel("Repeat: \(player.queue.repeatMode.rawValue)")
    }
}

/// The quiet line Plexamp gets right: what you are actually hearing, and where you are
/// in the queue. Every part is omitted when unknown rather than shown as a placeholder.
///
/// Its own view because of everything it reads: the downloads catalog, the stream cache,
/// the network, the sleep timer, the Guest DJ. Inside the player's body, a download
/// finishing anywhere in the library, or a file landing in the cache, re-ran the whole
/// player; here it re-runs one line.
private struct PlayerDetailLine: View {
    @Environment(AppState.self) private var appState
    @Environment(SleepTimer.self) private var sleepTimer
    @Environment(DownloadCenter.self) private var downloads
    @Environment(GuestDJService.self) private var guestDJ

    let song: Song

    private var player: RustPlaybackController { appState.player }

    /// The Linux player's codec line: the format, the track's score and the heart, then
    /// the rest of what is worth knowing -- the rate, downloaded, plays, where in the
    /// queue, the Guest DJ, the speed, a sleep timer.
    var body: some View {
        let parts = qualityText(song).components(separatedBy: " · ")
        HStack(spacing: 6) {
            Spacer(minLength: 0)
            Text(parts.first ?? "")
            ScoreButton(song: song)
            FavoriteButton(id: song.id, kind: .song, serverValue: song.isFavorite)
                .font(.footnote)
                .frame(width: 24, height: 28)
            Text(details(Array(parts.dropFirst())))
                .lineLimit(1)
            Spacer(minLength: 0)
        }
        .font(.caption2)
        .foregroundStyle(.white.opacity(0.6))
        .padding(.horizontal, 16)
        .padding(.top, 2)
    }

    private func details(_ quality: [String]) -> String {
        var rest = quality
        if downloads.isDownloaded(song.id) { rest.append("Downloaded") }
        let count = appState.history.count(of: song)
        if count > 0 { rest.append("\(count) \(count == 1 ? "play" : "plays")") }
        if player.queue.order.count > 1 { rest.append("\(player.queue.position + 1) of \(player.queue.order.count)") }
        if let dj = guestDJ.dj { rest.append("✦ \(dj.name)") }
        if player.speed != 1 { rest.append(String(format: "%.1f×", player.speed)) }
        if let label = sleepTimer.label { rest.append("☾ \(label)") }
        if appState.screenAwake.isEnabled { rest.append("Screen on") }
        return rest.joined(separator: " · ")
    }

    /// "FLAC 24/96", "MP3 320 kbps". For lossless the depth and rate are the useful
    /// numbers; the bitrate is variable and the reported figure is only an average, so
    /// quoting it would look precise while meaning little.
    private func qualityText(_ song: Song) -> String {
        if let video = appState.video.soundDescription(for: song) { return video }
        // What is actually being heard: a stream converted to fit this network's quality
        // setting says so, rather than quoting the file on the server.
        if !downloads.isDownloaded(song.id) {
            let variant = appState.streaming.policy.variant(for: song, on: appState.reachability.network)
            if case let .mp3(kbps) = variant,
               // The index, not `file(for:)`: that one marks the entry used, and a view
               // body that writes what it reads redraws forever.
               appState.streamCache.index.entry(for: song.id, satisfying: .original) == nil {
                return "MP3 · \(kbps) kbps · converted"
            }
        }

        var parts: [String] = []
        if let suffix = song.suffix { parts.append(suffix.uppercased()) }

        let isLossless = ["flac", "wav", "aiff", "aif", "alac"]
            .contains(song.suffix?.lowercased() ?? "")

        if isLossless {
            if let depth = song.bitDepth, let rate = song.samplingRate, rate > 0 {
                parts.append("\(depth)/\(kilohertz(rate))")
            } else if let rate = song.samplingRate, rate > 0 {
                parts.append("\(kilohertz(rate)) kHz")
            }
        } else if let rate = song.bitRate, rate > 0 {
            parts.append("\(rate) kbps")
        }

        if song.channelCount == 1 { parts.append("mono") }

        return parts.isEmpty ? "Streaming" : parts.joined(separator: " · ")
    }

    /// 44100 reads as 44.1, 48000 as 48 -- no trailing ".0".
    private func kilohertz(_ hertz: Int) -> String {
        let value = Double(hertz) / 1000
        return value == value.rounded()
            ? String(Int(value))
            : String(format: "%.1f", value)
    }
}

/// How far the player has been pulled down. An object rather than `@State` on the player,
/// so that only `DismissOffset` reads `offset`: as state on the player it was read by the
/// player's body, which then ran on every frame of the drag — the whole screen rebuilt
/// sixty or a hundred and twenty times a second to move it.
@MainActor
@Observable
private final class DismissDrag {
    var offset: CGFloat = 0 {
        didSet {
            // Written only when it flips, so the player's body, which reads this, runs at
            // the start and end of a drag and not in between.
            if (offset != 0) != isMoved { isMoved = offset != 0 }
        }
    }

    /// Whether the player is off its resting place at all.
    private(set) var isMoved = false
}

/// Moves the player with the drag. The content is built by the player and only offset
/// here, so a change of offset re-runs this body and nothing inside it.
private struct DismissOffset<Content: View>: View {
    let drag: DismissDrag
    @ViewBuilder let content: Content

    var body: some View {
        content.offset(y: drag.offset)
    }
}

/// Its own view on purpose. It reads `elapsed`, which ticks four times a second, and
/// under `@Observable` that invalidates whatever view read it -- so inside the player's
/// body it was re-rendering the entire screen, blurred backdrop included, 4x/second.
/// Scoped here, the tick repaints a seekbar and two labels.
private struct PlayerSeekBar: View {
    @Environment(AppState.self) private var appState
    @Environment(PlayerSettings.self) private var playerSettings

    @State private var scrubValue: Double?

    private var player: RustPlaybackController { appState.player }

    /// A stream with no determinable length -- a server-side transcode is chunked, so
    /// there is no duration and no seeking either.
    private var hasKnownDuration: Bool { player.duration > 0 }

    private var position: Double { scrubValue ?? player.elapsed }

    /// The track's loudness as Plexamp's bar heights, in points: from the sonic service,
    /// or measured here when the service has not analysed it. Empty until one of them has
    /// it. Read without touching the disk or the network: the `.task` below loads it.
    private var heights: [Float] {
        guard let id = player.currentSong?.id, let levels = appState.seekbarLevels.levels(for: id) else { return [] }
        return SeekbarShape.interpolate(SeekbarShape.heights(fromLevels: levels), to: LoudnessSeekBar.points)
    }

    var body: some View {
        VStack(spacing: 2) {
            if playerSettings.seekbarStyle == .line {
                Slider(
                    value: Binding(
                        get: { position },
                        set: { scrubValue = $0 }
                    ),
                    in: 0...max(player.duration, 1),
                    onEditingChanged: { editing in
                        // Commit on release rather than seeking continuously.
                        guard !editing else { return }
                        if let value = scrubValue { player.seek(to: value) }
                        // Cleared unconditionally. While it was only cleared alongside a
                        // committed seek, a drag that ended without one left the slider
                        // showing a held value and it stopped following the music entirely
                        // until the next successful scrub.
                        scrubValue = nil
                    }
                )
                // Disabled rather than hidden: the row keeps its height, so the controls
                // below do not jump when a duration arrives a moment after playback starts.
                .disabled(!hasKnownDuration)
                .opacity(hasKnownDuration ? 1 : 0.35)
            } else {
                LoudnessSeekBar(
                    heights: heights,
                    trackID: player.currentSong?.id,
                    progress: hasKnownDuration ? min(1, max(0, position / player.duration)) : 0,
                    isBars: playerSettings.seekbarStyle == .bars,
                    onScrub: { scrubValue = $0 * player.duration },
                    onCommit: {
                        player.seek(to: $0 * player.duration)
                        scrubValue = nil
                    },
                    onCancel: { scrubValue = nil }
                )
                .allowsHitTesting(hasKnownDuration)
                .opacity(hasKnownDuration ? 1 : 0.35)
            }

            HStack {
                Text(Int(position).asDuration)
                Spacer()
                // Rather than "0:00", which reads as a bug -- and was one. The time left, signed
                // as the desktop's is: unsigned it read as the song's length, which a list
                // beside it gave differently.
                Text(hasKnownDuration ? "-" + Int(max(player.duration - position, 0)).asDuration : "--:--")
            }
            .font(.caption.monospacedDigit())
            .foregroundStyle(.white.opacity(0.6))
        }
        .padding(.horizontal, 24)
        .padding(.top, 6)
        // A track change during a scrub would otherwise leave the thumb pinned at a
        // position in the *previous* song.
        .onChange(of: player.currentSong?.id) { scrubValue = nil }
        // The style too, so switching from Line to a shape fetches the shape at once.
        .task(id: [player.currentSong?.id, playerSettings.seekbarStyle.rawValue]) {
            guard let id = player.currentSong?.id else { return }
            _ = appState.shapes.shape(for: id)
            if playerSettings.seekbarStyle != .line { appState.seekbarLevels.request([id]) }
        }
    }
}

/// Plexamp's Smooth and Bars seekbars: the track's loudness, start to end, so you can see
/// the part you are about to skip to. Tinted up to where it has played, with a thin
/// playhead there. Tap anywhere to go there, or drag to scrub; the seek happens on
/// release, as with the slider.
///
/// Until the track's shape is known it is a flat line that works the same, and when the
/// shape arrives, or the track changes, it grows up out of the line.
private struct LoudnessSeekBar: View {
    /// Plexamp's heights, in points, `SeekbarShape.maximumHeight` at the loudest. Empty
    /// while the shape is not known.
    let heights: [Float]
    let trackID: String?
    let progress: Double
    let isBars: Bool
    let onScrub: (Double) -> Void
    let onCommit: (Double) -> Void
    let onCancel: () -> Void

    @GestureState private var isDragging = false

    /// Plexamp draws its seekbar from 128 points, whatever the levels came as.
    static let points = 128
    private static let height = CGFloat(SeekbarShape.maximumHeight)
    /// So silence and a shape not known yet still show where the bar runs.
    private static let minimumHeight: CGFloat = 2
    /// The bar is shorter than a finger; this much above and below it still catches one.
    private static let touchSlop: CGFloat = 6

    /// Changes when there is a new shape to grow: another track, or the first for this one.
    private var revealKey: String? { heights.isEmpty ? nil : trackID }

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            outline
                .frame(height: Self.height)
                .overlay(alignment: .leading) { playhead(in: width) }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(Rectangle())
                .gesture(scrub(in: width))
        }
        .frame(height: Self.height + 2 * Self.touchSlop)
        // A drag the system cancels never reaches `onEnded`; without this the bar would
        // stay at the scrubbed position and stop following the music.
        .onChange(of: isDragging) { _, dragging in
            if !dragging { onCancel() }
        }
        .accessibilityElement()
        .accessibilityLabel("Position")
        .accessibilityValue("\(Int(progress * 100)) percent")
        .accessibilityAdjustableAction { direction in
            let step = direction == .increment ? 0.05 : -0.05
            onCommit(min(1, max(0, progress + step)))
        }
    }

    private var outline: some View {
        Canvas { context, size in
            let shape = isBars ? bars(in: size) : curve(in: size)
            context.fill(shape, with: .color(.white.opacity(0.25)))
            var played = context
            played.clip(to: Path(CGRect(x: 0, y: 0, width: size.width * progress, height: size.height)))
            played.fill(shape, with: .color(Color.appTint))
        }
        .keyframeAnimator(initialValue: CGFloat(1), trigger: revealKey) { content, scale in
            content.scaleEffect(x: 1, y: scale, anchor: .bottom)
        } keyframes: { _ in
            MoveKeyframe(0)
            SpringKeyframe(1, duration: 0.6, spring: .smooth)
        }
    }

    private func playhead(in width: CGFloat) -> some View {
        let thickness: CGFloat = isDragging ? 3 : 2
        return Capsule()
            .fill(.white)
            .frame(width: thickness, height: Self.height + 4)
            .offset(x: min(max(width * progress - thickness / 2, 0), max(width - thickness, 0)))
            .animation(.easeOut(duration: 0.15), value: isDragging)
    }

    private func scrub(in width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .updating($isDragging) { _, dragging, _ in dragging = true }
            .onChanged { onScrub(fraction($0.location.x, width)) }
            .onEnded { value in
                // A swipe down that happened to start on the bar was meant to close the
                // player, not to seek to wherever the finger left it.
                let down = value.translation.height
                if down > 60, down > 2 * abs(value.translation.width) {
                    onCancel()
                } else {
                    onCommit(fraction(value.location.x, width))
                }
            }
    }

    private func fraction(_ x: CGFloat, _ width: CGFloat) -> Double {
        guard width > 0 else { return 0 }
        return Double(min(max(x / width, 0), 1))
    }

    /// The heights to draw across `count` points; flat while the shape is not known.
    private func values(_ count: Int) -> [CGFloat] {
        let source = heights.isEmpty ? [0] : heights
        let resampled = source.count == count ? source : SeekbarShape.interpolate(source, to: count)
        return resampled.map { max(Self.minimumHeight, CGFloat($0)) }
    }

    /// A bar per point, standing on the bottom edge; fewer only if the bar is too narrow
    /// for a bar every two and a half points.
    private func bars(in size: CGSize) -> Path {
        let count = max(1, min(heights.isEmpty ? Self.points : heights.count, Int(size.width / 2.5)))
        let slot = size.width / CGFloat(count)
        let barWidth = max(1, slot * 0.65)
        var path = Path()
        for (index, value) in values(count).enumerated() {
            let barHeight = min(value, size.height)
            path.addRoundedRect(
                in: CGRect(x: CGFloat(index) * slot + (slot - barWidth) / 2, y: size.height - barHeight,
                           width: barWidth, height: barHeight),
                cornerSize: CGSize(width: barWidth / 2, height: barWidth / 2),
                style: .continuous
            )
        }
        return path
    }

    /// A filled curve rising from the bottom edge through every point, smoothed through
    /// the midpoints between them.
    private func curve(in size: CGSize) -> Path {
        let heights = values(max(2, self.heights.count))
        let step = size.width / CGFloat(heights.count - 1)
        let points = heights.enumerated().map { index, value in
            CGPoint(x: CGFloat(index) * step, y: size.height - min(value, size.height))
        }
        var path = Path()
        path.move(to: CGPoint(x: 0, y: size.height))
        path.addLine(to: points[0])
        for index in 1..<points.count {
            let previous = points[index - 1], current = points[index]
            let middle = CGPoint(x: (previous.x + current.x) / 2, y: (previous.y + current.y) / 2)
            path.addQuadCurve(to: middle, control: previous)
        }
        path.addLine(to: points[points.count - 1])
        path.addLine(to: CGPoint(x: size.width, y: size.height))
        path.closeSubpath()
        return path
    }
}

/// The Flat and Smooth player backgrounds: the artwork's average colour, darkened enough
/// for white text, either as it is or as a gradient into black.
private struct ArtworkColorBackdrop: View {
    @Environment(ArtworkStore.self) private var artwork

    let coverArt: String?
    let isGradient: Bool

    @State private var color: Color = Color(white: 0.12)

    var body: some View {
        Group {
            if isGradient {
                LinearGradient(colors: [color, color.opacity(0.55), .black], startPoint: .top, endPoint: .bottom)
            } else {
                color
            }
        }
        .animation(.easeInOut(duration: 0.6), value: color)
        .task(id: coverArt) {
            // A song with no cover, or none here offline, goes back to the plain dark: it
            // kept the colour of the cover before.
            guard let image = await artwork.image(for: coverArt, size: .thumb) else {
                if !Task.isCancelled { color = Color(white: 0.12) }
                return
            }
            // Off the main thread: it makes a Core Image context and renders with it, once
            // per track, and on the main thread that landed just as the new track's screen
            // was being drawn.
            let average = await Task.detached(priority: .userInitiated) { image.averageColor }.value
            guard !Task.isCancelled else { return }
            color = average ?? Color(white: 0.12)
        }
    }
}

private extension UIImage {
    /// The mean colour, darkened to at most 45 % brightness so white text always reads.
    var averageColor: Color? {
        guard let input = CIImage(image: self) else { return nil }
        let extent = CIVector(x: input.extent.origin.x, y: input.extent.origin.y,
                              z: input.extent.size.width, w: input.extent.size.height)
        guard let filter = CIFilter(name: "CIAreaAverage", parameters: [kCIInputImageKey: input, kCIInputExtentKey: extent]),
              let output = filter.outputImage
        else { return nil }

        var pixel = [UInt8](repeating: 0, count: 4)
        CIContext(options: [.workingColorSpace: NSNull()]).render(
            output, toBitmap: &pixel, rowBytes: 4,
            bounds: CGRect(x: 0, y: 0, width: 1, height: 1), format: .RGBA8, colorSpace: nil
        )
        var hue: CGFloat = 0, saturation: CGFloat = 0, brightness: CGFloat = 0, alpha: CGFloat = 0
        UIColor(red: CGFloat(pixel[0]) / 255, green: CGFloat(pixel[1]) / 255, blue: CGFloat(pixel[2]) / 255, alpha: 1)
            .getHue(&hue, saturation: &saturation, brightness: &brightness, alpha: &alpha)
        return Color(hue: Double(hue), saturation: Double(saturation), brightness: Double(min(brightness, 0.45)))
    }
}

/// Lives in the player's overflow menu rather than in Settings: it is a thing you
/// reach for while already listening in bed, not something you configure.
///
/// Plexamp's choices, including End of Album — offered, as Plexamp offers it, only when
/// everything up next is from one album, which is when "the end of the album" means
/// something.
struct SleepTimerMenu: View {
    @Environment(SleepTimer.self) private var timer
    @Environment(AppState.self) private var appState

    private var albumPlaying: String? {
        let queue = appState.player.queue
        guard let album = queue.current?.albumId,
              queue.hasUpNext,
              // Only checked for a queue short enough to be one album.
              queue.upNextCount < 200,
              queue.upNext.allSatisfy({ $0.albumId == album })
        else { return nil }
        return album
    }

    var body: some View {
        Menu {
            if timer.isArmed {
                Button("Turn Off", systemImage: "moon.slash") {
                    timer.cancel()
                }
                Divider()
            }

            ForEach(SleepTimer.minuteOptions, id: \.self) { minutes in
                Button(minutes == 60 ? "1 Hour" : "\(minutes) Minutes") {
                    timer.arm(minutes: minutes)
                }
            }

            Button("End of Track", systemImage: "music.note") {
                timer.armEndOfTrack()
            }

            if let album = albumPlaying {
                Button("End of Album", systemImage: "square.stack") {
                    timer.armEndOfAlbum(albumID: album)
                }
            }
        } label: {
            Label(
                timer.label.map { "Sleep Timer — \($0)" } ?? "Sleep Timer",
                systemImage: timer.isArmed ? "moon.fill" : "moon"
            )
        }
    }
}

/// Plexamp's speed control: half to double speed in tenths, pitch kept. A submenu rather
/// than Plexamp's slider, because a menu cannot hold one.
struct PlaybackSpeedMenu: View {
    @Environment(AppState.self) private var appState

    private static let options: [Float] = stride(from: 5, through: 20, by: 1).map { Float($0) / 10 }

    var body: some View {
        let player = appState.player

        Menu {
            Picker("Playback Speed", selection: Binding(
                get: { player.speed },
                set: { player.setSpeed($0) }
            )) {
                ForEach(Self.options, id: \.self) { value in
                    Text(String(format: "%.1f×", value)).tag(value)
                }
            }
        } label: {
            Label(
                player.speed == 1 ? "Playback Speed" : String(format: "Playback Speed — %.1f×", player.speed),
                systemImage: "gauge.with.dots.needle.67percent"
            )
        }
    }
}

/// Plexamp's Guest DJ picker. Choosing one starts it on the track playing; choosing Off
/// takes its upcoming picks out of the queue with it.
struct GuestDJMenu: View {
    @Environment(GuestDJService.self) private var guestDJ

    var body: some View {
        Menu {
            Button {
                guestDJ.setDJ(nil)
            } label: {
                if guestDJ.dj == nil {
                    Label("Off", systemImage: "checkmark")
                } else {
                    Text("Off")
                }
            }

            ForEach(GuestDJ.allCases) { dj in
                Button {
                    guestDJ.setDJ(dj)
                } label: {
                    if guestDJ.dj == dj {
                        Label(dj.name, systemImage: "checkmark")
                    } else {
                        Text(dj.name)
                    }
                    Text(dj.summary)
                }
            }
        } label: {
            Label(
                guestDJ.dj.map { "Guest DJ — \($0.name)" } ?? "Guest DJ",
                systemImage: "sparkles"
            )
        }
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
