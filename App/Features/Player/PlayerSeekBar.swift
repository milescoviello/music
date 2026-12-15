import SwiftUI

/// Its own view on purpose. It reads `elapsed`, which ticks four times a second, and
/// under `@Observable` that invalidates whatever view read it -- so inside the player's
/// body it was re-rendering the entire screen, blurred backdrop included, 4x/second.
/// Scoped here, the tick repaints a seekbar and two labels.
struct PlayerSeekBar: View {
    @Environment(AppState.self) private var appState
    @Environment(PlayerSettings.self) private var playerSettings

    /// The sections under the line: only while the player shows the Analysis page, as on
    /// the desktop.
    var showsSections = false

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

            SeekBarSections(
                songID: player.currentSong?.id,
                progress: hasKnownDuration ? min(1, max(0, position / player.duration)) : 0,
                isShown: showsSections
            )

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
            appState.trackAnalyses.request(id)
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
struct LoudnessSeekBar: View {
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

/// The song's sections under the seek bar as one thin rounded line, their colours blending
/// into each other at the joins: dim ahead of the playhead, full behind it. Its height is
/// kept while there are none or it is not shown, so nothing below moves when they arrive
/// or the page changes.
private struct SeekBarSections: View {
    @Environment(AppState.self) private var appState
    let songID: String?
    let progress: Double
    let isShown: Bool

    private var analysis: TrackAnalysis? {
        guard let songID, case .found(let found) = appState.trackAnalyses.state(for: songID) else { return nil }
        return found.analysis
    }

    var body: some View {
        let analysis = self.analysis
        Canvas { context, size in
            guard isShown, let analysis, analysis.duration > 0, !analysis.sections.isEmpty else { return }
            let gradient = Gradient(stops: Self.stops(analysis, width: size.width))
            let line = Path(roundedRect: CGRect(origin: .zero, size: size), cornerRadius: size.height / 2)
            let shading = GraphicsContext.Shading.linearGradient(
                gradient, startPoint: .zero, endPoint: CGPoint(x: size.width, y: 0)
            )
            var ahead = context
            ahead.opacity = 0.35
            ahead.fill(line, with: shading)
            var behind = context
            behind.opacity = 0.9
            behind.clip(to: Path(CGRect(x: 0, y: 0, width: size.width * progress, height: size.height)))
            behind.fill(line, with: shading)
        }
        .frame(height: 2)
        .padding(.vertical, 0.5)
        .accessibilityHidden(true)
    }

    /// Each section's colour across its span, blending over a few points at each join.
    private static func stops(_ analysis: TrackAnalysis, width: CGFloat) -> [Gradient.Stop] {
        let blend = width > 0 ? 6 / width : 0
        return analysis.sections.flatMap { section -> [Gradient.Stop] in
            let start = min(max(section.start / analysis.duration, 0), 1)
            let end = min(max(section.end / analysis.duration, 0), 1)
            let inset = min((end - start) / 4, blend)
            let colour = AnalysisColors.group(section.group)
            return [Gradient.Stop(color: colour, location: start + inset),
                    Gradient.Stop(color: colour, location: end - inset)]
        }
    }
}
