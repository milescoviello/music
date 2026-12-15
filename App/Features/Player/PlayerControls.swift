import SwiftUI

/// The song as a row over the lyrics or the queue: the cover, the title and artist, play
/// and next, and how far through it is. The cover and the words bring the player back.
struct CompactHeader: View {
    @Environment(AppState.self) private var appState
    let song: Song
    /// Brings the whole player back.
    let onExpand: () -> Void

    private var player: RustPlaybackController { appState.player }

    var body: some View {
        HStack(spacing: Metrics.itemSpacing) {
            Button {
                onExpand()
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
}

/// The Linux player's three lines, centred: the artist, the title in bold, the album
/// and its year dimmer. The artist and album lead to their pages, the title to what
/// the song is about.
struct PlayerMetadata: View {
    @Environment(AppState.self) private var appState
    let song: Song
    /// Shows what the song is about.
    let onAbout: () -> Void

    var body: some View {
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
                onAbout()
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
}

/// Shuffle, the skips when they are on, previous, play, next and repeat.
struct PlayerTransport: View {
    @Environment(AppState.self) private var appState
    @Environment(PlayerSettings.self) private var playerSettings

    private var player: RustPlaybackController { appState.player }

    var body: some View {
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
}

/// The system slider, flanked by the usual two icons so it reads as volume rather
/// than a second progress bar. While a computer is being played to, that computer's
/// volume instead, and where the music is.
struct PlayerVolumeRow: View {
    @Environment(RemotePlayers.self) private var remotes

    var body: some View {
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
}

/// The volume as part of the bottom row: see `NowPlayingView.inlinesVolume`.
struct InlineVolume: View {
    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "speaker.fill")
            SystemVolumeSlider()
        }
        .font(.caption2)
        .foregroundStyle(.white.opacity(0.5))
        .frame(width: 170)
    }
}
