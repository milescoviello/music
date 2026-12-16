import SwiftUI
import UIKit
import WidgetKit

/// Keeps the widgets' snapshot (`WidgetSnapshot`) up to date: the song, whether it plays,
/// its cover, and today's Made for You. Written only when something shown changes, and each
/// write asks the widgets that show it to reload -- they have a daily budget of reloads.
@MainActor
final class WidgetPublisher {
    static let shared = WidgetPublisher()

    private var snapshot = WidgetSnapshot.load() ?? WidgetSnapshot()
    private var coverSongID: String?

    /// From the lock screen's own updates (`NowPlayingCenter`): the same moments -- a new
    /// song, play, pause, a seek. The position goes with them, so the widget's progress
    /// bar runs by itself between.
    func nowPlaying(_ song: Song?, isPlaying: Bool, elapsed: Double = 0, duration: Double = 0, speed: Float = 1) {
        guard AppGroup.container != nil else { return }
        var next = snapshot
        next.title = song?.title
        next.artist = song?.artist
        next.album = song?.album
        next.isPlaying = song != nil && isPlaying
        next.elapsed = song == nil ? nil : elapsed
        next.duration = song == nil ? nil : duration
        next.rate = next.isPlaying ? Double(speed) : 0
        next.anchor = .now
        if song == nil {
            next.quality = nil
            next.score = nil
            next.scoreIsYours = nil
            next.isFavourite = nil
            next.details = nil
            next.upNext = nil
        } else if let song, song.title != snapshot.title || song.artist != snapshot.artist {
            next.quality = Self.quality(of: song)
        }
        // Where the bar already thinks the song is, to tell a seek from the clock running.
        let predicted = (snapshot.elapsed ?? 0) + Date.now.timeIntervalSince(snapshot.anchor ?? .now) * (snapshot.rate ?? 0)
        let moved = abs(predicted - elapsed) > 2 || next.duration != snapshot.duration
        guard next.title != snapshot.title || next.artist != snapshot.artist || next.album != snapshot.album
            || next.isPlaying != snapshot.isPlaying || moved
        else { return }
        if song?.id != coverSongID {
            // The last song's cover would show under this one's name until its own arrives.
            WidgetSnapshot.setImage(nil, WidgetSnapshot.coverName)
            coverSongID = nil
        }
        store(next, reloading: "NowPlaying")
    }

    func artwork(_ image: UIImage, songID: String?) {
        guard AppGroup.container != nil, let songID, songID != coverSongID else { return }
        coverSongID = songID
        WidgetSnapshot.setImage(Self.jpeg(image, side: 300), WidgetSnapshot.coverName)
        reload("NowPlaying")
    }

    func mixes(_ mixes: [DailyMixes.Mix], artwork: ArtworkStore) async {
        guard AppGroup.container != nil else { return }
        let shown = Array(mixes.prefix(6))
        let listed = shown.enumerated().map {
            WidgetSnapshot.Mix(number: $0.offset + 1, title: $0.element.title, subtitle: $0.element.subtitle)
        }
        guard listed != snapshot.mixes else { return }
        for (index, mix) in shown.enumerated() {
            let image = await artwork.image(for: mix.covers.first, size: .thumb)
            WidgetSnapshot.setImage(image.flatMap { Self.jpeg($0, side: 200) }, WidgetSnapshot.mixCoverName(index + 1))
        }
        var next = snapshot
        next.mixes = listed
        store(next, reloading: "MadeForYou")
    }

    /// The rest of the player's lines for the song playing (`WidgetDetails`).
    struct Details: Equatable {
        var score: Opinions.Score?
        var isFavourite: Bool
        var details: String
        var upNext: [WidgetSnapshot.Line]
    }

    /// Written only when one of the details changes.
    func details(_ details: Details) {
        guard AppGroup.container != nil, snapshot.title != nil else { return }
        var next = snapshot
        next.score = details.score?.text
        next.scoreIsYours = details.score.map { $0.basis == .yours }
        next.isFavourite = details.isFavourite
        next.details = details.details
        next.upNext = details.upNext
        guard next.score != snapshot.score || next.scoreIsYours != snapshot.scoreIsYours
            || next.isFavourite != snapshot.isFavourite || next.details != snapshot.details
            || next.upNext != snapshot.upNext
        else { return }
        store(next, reloading: "NowPlaying")
    }

    /// The playing song's cover colours and accent (`CoverTint`), so the widgets have the
    /// app's backdrop behind them.
    func colours(pools: [VisualizerPalette.RGB], accent: (r: Double, g: Double, b: Double)?) {
        guard AppGroup.container != nil else { return }
        var next = snapshot
        next.pools = pools.map { [$0.r, $0.g, $0.b] }
        next.accent = accent.map { [$0.r, $0.g, $0.b] }
        let drawn = WidgetSnapshot.image(WidgetSnapshot.groundSquareName) != nil
        guard next.pools != snapshot.pools || next.accent != snapshot.accent || !drawn else { return }
        WidgetSnapshot.setImage(Self.ground(pools, width: 96, height: 96), WidgetSnapshot.groundSquareName)
        WidgetSnapshot.setImage(Self.ground(pools, width: 192, height: 90), WidgetSnapshot.groundWideName)
        store(next, reloading: "NowPlaying")
        reload("MadeForYou")
    }

    /// The backdrop drawn small, as the Linux app draws its window's: the widget only
    /// stretches it, which costs it nothing. Drawn by the widget as three gradients the
    /// size of the large widget, it took more memory than a widget may use, and the large
    /// one stopped updating.
    static func ground(_ pools: [VisualizerPalette.RGB], width: Int, height: Int) -> Data? {
        let size = CGSize(width: width, height: height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        return UIGraphicsImageRenderer(size: size, format: format).pngData { context in
            let cg = context.cgContext
            let ground = CoverColours.ground
            UIColor(red: ground.r / 255, green: ground.g / 255, blue: ground.b / 255, alpha: 1).setFill()
            cg.fill(CGRect(origin: .zero, size: size))
            let radius = CoverColours.radius(width: Double(width), height: Double(height))
            // The app's falloff: strongest at the centre, smoothly to nothing at the edge.
            let stops: [(location: CGFloat, strength: CGFloat)] = [(0, 1), (0.25, 0.844), (0.5, 0.5), (0.75, 0.156), (1, 0)]
            var locations = stops.map(\.location)
            for (index, rgb) in pools.prefix(3).enumerated() {
                let colours = stops.map {
                    UIColor(red: rgb.r / 255, green: rgb.g / 255, blue: rgb.b / 255,
                            alpha: CoverColours.poolStrength * $0.strength).cgColor
                } as CFArray
                guard let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colours, locations: &locations)
                else { continue }
                let centre = CoverColours.centre(index, time: 0)
                let point = CGPoint(x: centre.x * Double(width), y: centre.y * Double(height))
                cg.drawRadialGradient(gradient, startCenter: point, startRadius: 0, endCenter: point,
                                      endRadius: radius, options: [])
            }
        }
    }

    /// "FLAC · 24/96", "MP3 · 320 kbps": the file's own format, as the player's codec line
    /// starts.
    static func quality(of song: Song) -> String? {
        var parts: [String] = []
        if let suffix = song.suffix { parts.append(suffix.uppercased()) }
        let lossless = ["flac", "wav", "aiff", "aif", "alac"].contains(song.suffix?.lowercased() ?? "")
        if lossless, let depth = song.bitDepth, let rate = song.samplingRate, rate > 0 {
            let khz = Double(rate) / 1000
            parts.append("\(depth)/\(khz == khz.rounded() ? String(Int(khz)) : String(format: "%.1f", khz))")
        } else if !lossless, let rate = song.bitRate, rate > 0 {
            parts.append("\(rate) kbps")
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// The pinned playlists, which Now Playing shows when nothing is playing: up to four,
    /// in the listener's order, each with its cover -- their own chosen image where there is one.
    func pinned(_ playlists: [Playlist], artwork: ArtworkStore, custom: PlaylistArtwork) async {
        guard AppGroup.container != nil else { return }
        let shown = Array(playlists.prefix(4))
        let listed = shown.map { WidgetSnapshot.Pinned(id: $0.id, name: $0.name) }
        guard listed != snapshot.pinned else { return }
        for (index, playlist) in shown.enumerated() {
            var image = custom.image(for: playlist.id)
            if image == nil { image = await artwork.image(for: playlist.coverArt, size: .thumb) }
            WidgetSnapshot.setImage(image.flatMap { Self.jpeg($0, side: 200) }, WidgetSnapshot.pinnedCoverName(index + 1))
        }
        var next = snapshot
        next.pinned = listed
        store(next, reloading: "NowPlaying")
    }

    private func store(_ next: WidgetSnapshot, reloading kind: String) {
        snapshot = next
        snapshot.updated = .now
        snapshot.save()
        reload(kind)
    }

    private var reloading: Set<String> = []

    /// Asks the widgets of a kind to draw again, at most once in 0.4 s, from the snapshot as it
    /// is then: a play, a cover and a seek together drew them a dozen times in two seconds,
    /// while a press on them was waiting.
    private func reload(_ kind: String) {
        guard reloading.insert(kind).inserted else { return }
        Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(400))
            reloading.remove(kind)
            WidgetCenter.shared.reloadTimelines(ofKind: kind)
        }
    }

    /// A square, filled: what a widget's cover slot is.
    static func jpeg(_ image: UIImage, side: CGFloat) -> Data? {
        let size = CGSize(width: side, height: side)
        let scale = max(side / max(image.size.width, 1), side / max(image.size.height, 1))
        let drawn = CGSize(width: image.size.width * scale, height: image.size.height * scale)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        return UIGraphicsImageRenderer(size: size, format: format).jpegData(withCompressionQuality: 0.8) { _ in
            image.draw(in: CGRect(x: (side - drawn.width) / 2, y: (side - drawn.height) / 2,
                                  width: drawn.width, height: drawn.height))
        }
    }
}

/// Hands the widget the playing song's score, its heart, the rest of the player's codec
/// line and what comes next, whenever one of them changes. A view of its own so that what
/// it reads -- the scores, the downloads, the play counts -- re-runs only it, not the tabs.
struct WidgetDetails: View {
    @Environment(AppState.self) private var appState
    @Environment(DownloadCenter.self) private var downloads

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .task(id: current) {
                guard let current else { return }
                WidgetPublisher.shared.details(current)
            }
    }

    private var current: WidgetPublisher.Details? {
        guard let song = appState.player.currentSong else { return nil }
        let queue = appState.player.queue
        let rest = PlayerDetails.line(
            downloaded: downloads.isDownloaded(song.id),
            plays: appState.history.count(of: song),
            position: queue.position,
            queued: queue.order.count
        )
        return WidgetPublisher.Details(
            score: appState.opinions.score(of: song),
            isFavourite: appState.userState.isStarred(id: song.id, serverValue: song.isFavorite),
            details: rest.joined(separator: " · "),
            upNext: queue.upcoming(4).map { WidgetSnapshot.Line(title: $0.title, artist: $0.artist) }
        )
    }
}
