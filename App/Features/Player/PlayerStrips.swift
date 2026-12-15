import SwiftUI

/// What changed or went wrong with the song playing, as strips over the player: where it
/// resumed, that the server is not answering, or that a song would not play.
struct PlayerStrips: View {
    var body: some View {
        ResumeStrip()
        UnreachableStrip()
        TroubleStrip()
    }
}

/// Shown for a few seconds when playback started part-way through a long track.
///
/// A silent auto-seek with no way back is the failure mode this exists to avoid: the
/// strip says where it resumed from and offers the undo, then gets out of the way.
private struct ResumeStrip: View {
    @Environment(AppState.self) private var appState

    var body: some View {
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
}

/// Shown while the track playing could not be fetched because the server did not
/// answer: why it stopped, and the way to try again.
private struct UnreachableStrip: View {
    @Environment(AppState.self) private var appState

    var body: some View {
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
}

/// A song that would not play though the server answered (`RustPlaybackController.playTrouble`):
/// being asked for again, gone past, or -- too many in a row -- stopped at.
private struct TroubleStrip: View {
    @Environment(AppState.self) private var appState

    private var player: RustPlaybackController { appState.player }

    var body: some View {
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
}
