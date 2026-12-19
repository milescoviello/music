import SwiftUI

// The three things the player shows that are about the queue rather than the track:
// views of their own, so that reading `queue` for them makes a queue edit redraw them and
// not the whole player.

/// How far through the song is, as a hairline under the compact header: a view of its own,
/// so the 4 Hz time redraws the line and not the player.
struct CompactProgress: View {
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
struct QueueSourceText: View {
    @Environment(AppState.self) private var appState

    var body: some View {
        let described = appState.player.queue.sourceDescription
        Text(described.isEmpty ? "Queue" : described)
    }
}

struct ShuffleButton: View {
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

struct RepeatButton: View {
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

/// The quiet line under the title: what you are actually hearing, the signal path's light
/// first, and where you are in the queue. Every part is omitted when unknown rather than
/// shown as a placeholder.
///
/// Its own view because of everything it reads: the downloads catalog, the stream cache,
/// the network, the sleep timer, the Guest DJ. Inside the player's body, a download
/// finishing anywhere in the library, or a file landing in the cache, re-ran the whole
/// player; here it re-runs one line.
struct PlayerDetailLine: View {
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
            SignalPathLight()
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
        var rest = quality + PlayerDetails.line(
            downloaded: downloads.isDownloaded(song.id),
            plays: appState.history.count(of: song),
            position: player.queue.position,
            queued: player.queue.order.count
        )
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
final class DismissDrag {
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
struct DismissOffset<Content: View>: View {
    let drag: DismissDrag
    @ViewBuilder let content: Content

    var body: some View {
        content.offset(y: drag.offset)
    }
}
