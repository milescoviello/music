import SwiftUI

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
