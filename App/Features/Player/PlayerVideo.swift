import SwiftUI

/// YouTube Music's Song | Video switch, as a capsule. A long press is Change Video.
struct SongVideoSwitch: View {
    @Environment(AppState.self) private var appState
    @Environment(VideoService.self) private var videos

    let segmentWidth: CGFloat
    /// Video was chosen and is wanted.
    let onVideo: () -> Void
    let onChangeVideo: (Song) -> Void

    var body: some View {
        HStack(spacing: 0) {
            segment("Song", isOn: !videos.wantsVideo) { videos.setWantsVideo(false) }
            segment("Video", isOn: videos.wantsVideo) {
                videos.setWantsVideo(true)
                if videos.wantsVideo { onVideo() }
            }
        }
        .padding(3)
        .background(.white.opacity(0.12), in: Capsule())
        .contextMenu {
            if let song = appState.player.currentSong, videos.isAvailable {
                Button("Change Video…", systemImage: "play.rectangle.on.rectangle") {
                    onChangeVideo(song)
                }
            }
        }
    }

    private func segment(_ title: String, isOn: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(isOn ? .black : .white.opacity(0.8))
                .frame(width: segmentWidth, height: 30)
                .background { if isOn { Capsule().fill(.white) } }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? [.isSelected] : [])
    }
}

/// Why Video is chosen but the artwork shows; nothing when it is not.
struct VideoNote: View {
    @Environment(VideoService.self) private var videos
    var bottomPadding: CGFloat = 0

    var body: some View {
        if let note {
            Text(note)
                .font(.caption)
                .foregroundStyle(.white.opacity(0.6))
                .transition(.opacity)
                .padding(.bottom, bottomPadding)
        }
    }

    private var note: String? {
        guard videos.wantsVideo else { return nil }
        if !videos.isAvailable { return "Videos aren't reachable right now" }
        switch videos.showing {
        case .noVideo: return "No video for this song"
        case .failed: return "The video wouldn't play · playing the song"
        default: return nil
        }
    }
}

/// The song's video in place of its artwork, with the way to full screen.
struct PlayerVideoPane: View {
    @Environment(VideoService.self) private var videos
    let namespace: Namespace.ID
    let onFullScreen: () -> Void

    var body: some View {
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
                    .onTapGesture(count: 2) { onFullScreen() }
            }
            .overlay(alignment: .bottomTrailing) {
                Button {
                    onFullScreen()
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
            .matchedGeometryEffect(id: "artwork", in: namespace)
    }
}
