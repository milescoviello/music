import AVFoundation
import AVKit
import SwiftUI

// The pieces of Wrapped's 2026 pages (asked for 12-02): the album crate, the artist trading
// cards and their pack, the receipts, the book and the genre samples. The figures are all
// `Recap`'s; these only show them.

/// A few seconds of a genre's most played song, from the genre page: Spotify's Top 5 Genres,
/// where a tap on one plays its sound. Its own player, so the queue is left alone; what was
/// playing pauses for it and carries on after.
@MainActor
@Observable
final class RecapSample {
    private(set) var playingID: String?
    @ObservationIgnored private var player: AVPlayer?
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var resumes = false

    static let seconds = 15.0

    func toggle(_ songID: String, appState: AppState) {
        if playingID == songID {
            stop(appState)
            return
        }
        stopPlayer()
        guard let url = Self.url(for: songID, appState) else { return }
        if appState.player.isPlaying {
            appState.player.pause()
            resumes = true
        }
        let player = AVPlayer(url: url)
        self.player = player
        playingID = songID
        task = Task { [weak self] in
            // Ready first, for its length: then from a third of the way in, where a song is
            // usually under way.
            var waited = 0
            while player.currentItem?.status == .unknown, waited < 60 {
                try? await Task.sleep(for: .milliseconds(100))
                waited += 1
            }
            guard !Task.isCancelled else { return }
            if let item = player.currentItem, item.status == .readyToPlay, item.duration.isNumeric, item.duration.seconds > 45 {
                // The completion form: in a task, the plain call is the async one.
                player.seek(to: CMTime(seconds: item.duration.seconds * 0.35, preferredTimescale: 600), completionHandler: { _ in })
            }
            player.play()
            try? await Task.sleep(for: .seconds(Self.seconds - 1))
            for step in stride(from: 0.9, through: 0, by: -0.1) {
                guard !Task.isCancelled else { return }
                player.volume = Float(step)
                try? await Task.sleep(for: .milliseconds(100))
            }
            guard !Task.isCancelled else { return }
            self?.stop(appState)
        }
    }

    func stop(_ appState: AppState) {
        stopPlayer()
        if resumes {
            resumes = false
            appState.player.play()
        }
    }

    private func stopPlayer() {
        task?.cancel()
        task = nil
        player?.pause()
        player = nil
        playingID = nil
    }

    /// The copy on the phone if there is one, else the stored file from the server: the
    /// original, never a smaller stream.
    private static func url(for songID: String, _ appState: AppState) -> URL? {
        appState.downloads.localURL(for: songID) ?? appState.streamCache.anyFile(for: songID)
            ?? appState.signer?.url("download.view", ["id": songID])
    }
}

/// The top albums as records in a crate, flipped through from the fifth to the first:
/// Spotify's Top Album Crate.
struct RecapAlbumCrate: View {
    /// In rank order, the first first.
    let albums: [Recap.Entry]
    static let flipEvery = 1.4

    @State private var flipped = 0

    private var order: [Recap.Entry] { albums.reversed() }

    var body: some View {
        let crate = order
        VStack(spacing: 26) {
            ZStack {
                ForEach(Array(crate.enumerated()), id: \.element.id) { index, album in
                    let depth = index - flipped
                    ArtworkImage(id: album.coverArt, size: .full, cornerRadius: 8, fallbackText: album.name)
                        .frame(width: 230, height: 230)
                        .shadow(color: .black.opacity(0.45), radius: 12, y: 6)
                        .scaleEffect(depth < 0 ? 0.92 : 1 - CGFloat(depth) * 0.05)
                        .rotation3DEffect(.degrees(depth < 0 ? -82 : Double(depth) * -5), axis: (x: 1, y: 0, z: 0),
                                          anchor: .bottom, perspective: 0.5)
                        .offset(y: depth < 0 ? 70 : CGFloat(-depth) * 24)
                        .opacity(depth < 0 || depth > 3 ? 0 : 1)
                        .zIndex(Double(-depth))
                }
            }
            .frame(height: 330, alignment: .bottom)

            if crate.indices.contains(flipped) {
                let album = crate[flipped]
                let rank = (albums.firstIndex(of: album) ?? 0) + 1
                VStack(spacing: 6) {
                    Text("#\(rank)")
                        .font(.system(size: 30, weight: .black, design: .rounded))
                    Text(album.name)
                        .font(.title2.weight(.heavy))
                        .multilineTextAlignment(.center)
                        .lineLimit(2)
                    Text([album.detail, "\(album.plays.formatted()) plays"].compactMap { $0 }.joined(separator: " · "))
                        .font(.subheadline.weight(.semibold))
                        .opacity(0.85)
                }
                .id(album.id)
                .transition(.opacity)
            }
        }
        .task {
            for step in crate.indices.dropFirst() {
                try? await Task.sleep(for: .seconds(Self.flipEvery))
                guard !Task.isCancelled else { return }
                withAnimation(.spring(duration: 0.6)) { flipped = step }
            }
        }
    }
}

/// The pack the artist cards come in, torn open as it appears.
struct RecapCardPack: View {
    let year: Int
    let count: Int

    @State private var isOpen = false

    var body: some View {
        ZStack {
            ForEach(0..<min(count, 3), id: \.self) { index in
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .fill(.white.opacity(0.92))
                    .frame(width: 200, height: 280)
                    .rotationEffect(.degrees(Double(index - 1) * 6))
                    .offset(y: isOpen ? -90 - CGFloat(index) * 12 : 0)
            }
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .fill(RecapFoil.gradient)
                .frame(width: 240, height: 320)
                .overlay {
                    VStack(spacing: 8) {
                        Text("TOP \(count)")
                            .font(.system(size: 44, weight: .black, design: .rounded))
                        Text("ARTISTS")
                            .font(.system(size: 26, weight: .heavy, design: .rounded))
                        Text(String(year))
                            .font(.headline.weight(.bold))
                            .opacity(0.8)
                    }
                    .foregroundStyle(.white)
                    .shadow(radius: 6)
                }
                .offset(y: isOpen ? 40 : 0)
            // The strip torn off the top.
            RoundedRectangle(cornerRadius: 6)
                .fill(RecapFoil.gradient)
                .frame(width: 240, height: 34)
                .overlay(Text("PULL").font(.caption.weight(.black)).foregroundStyle(.white.opacity(0.85)))
                .rotationEffect(.degrees(isOpen ? 28 : 0), anchor: .leading)
                .offset(x: isOpen ? 260 : 0, y: isOpen ? -260 : -160)
                .opacity(isOpen ? 0 : 1)
        }
        .frame(height: 420)
        .task {
            try? await Task.sleep(for: .seconds(0.9))
            withAnimation(.spring(duration: 0.8, bounce: 0.3)) { isOpen = true }
        }
    }
}

enum RecapFoil {
    static let colours: [Color] = [
        Color(red: 0.98, green: 0.4, blue: 0.7), Color(red: 0.45, green: 0.6, blue: 1), Color(red: 0.4, green: 0.95, blue: 0.85),
        Color(red: 1, green: 0.9, blue: 0.4), Color(red: 0.98, green: 0.4, blue: 0.7),
    ]
    static var gradient: AngularGradient { AngularGradient(colors: colours, center: .center) }
}

/// One of the top five artists as a trading card: Spotify's Top Artist Trading Cards. With
/// `showsArt` off it is the card that is shared, because artwork loads after a picture of it
/// is taken; the artist's initials stand in.
struct RecapTradingCard: View {
    let card: Recap.ArtistCard
    let year: Int
    /// Where you stand among their listeners on ListenBrainz, when the service could say.
    var fan: Recap.FanStanding?
    var showsArt = true

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("#\(card.rank)")
                    .font(.system(size: 30, weight: .black, design: .rounded))
                Spacer()
                Text("TOP ARTIST · \(String(year))")
                    .font(.caption2.weight(.heavy))
                    .opacity(0.8)
            }
            Group {
                if showsArt {
                    ArtworkImage(id: card.coverArt, size: .full, cornerRadius: 12, fallbackText: card.name)
                } else {
                    RoundedRectangle(cornerRadius: 12)
                        .fill(.white.opacity(0.15))
                        .overlay(Text(initials).font(.system(size: 64, weight: .black, design: .rounded)))
                }
            }
            .frame(height: 180)
            .frame(maxWidth: .infinity)
            .clipped()
            Text(card.name)
                .font(.system(size: 28, weight: .black, design: .rounded))
                .lineLimit(2)
                .minimumScaleFactor(0.5)
            Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 8) {
                GridRow {
                    stat(card.minutes.formatted(), "minutes")
                    stat(card.plays.formatted(), "plays")
                }
                GridRow {
                    stat(card.songs.formatted(), "songs")
                    stat("\(Int((card.share * 100).rounded()))%", "of your year")
                }
            }
            VStack(alignment: .leading, spacing: 3) {
                if let song = card.topSong {
                    line("Top song", "\(song), \(card.topSongPlays.formatted()) plays")
                }
                if let first = card.firstPlayed {
                    line("First heard", first.formatted(.dateTime.month(.wide).year()))
                }
            }
            if let fan {
                VStack(alignment: .leading, spacing: 1) {
                    Text(fan.headline.uppercased())
                        .font(.caption.weight(.black))
                        .foregroundStyle(RecapFoil.gradient)
                    Text(fan.detail).font(.caption2.weight(.semibold)).opacity(0.8)
                }
            }
            Text(card.standout)
                .font(.subheadline.weight(.bold))
                .padding(.horizontal, 12).padding(.vertical, 7)
                .background(.white.opacity(0.2), in: Capsule())
        }
        .foregroundStyle(.white)
        .padding(18)
        .frame(width: 310)
        .background(LinearGradient(colors: [Color(red: 0.16, green: 0.1, blue: 0.4), Color(red: 0.05, green: 0.03, blue: 0.15)],
                                   startPoint: .top, endPoint: .bottom))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous).strokeBorder(RecapFoil.gradient, lineWidth: 5))
        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
    }

    private var initials: String {
        card.name.split(separator: " ").prefix(2).compactMap(\.first).map(String.init).joined()
    }

    private func stat(_ value: String, _ caption: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(value).font(.system(size: 22, weight: .heavy, design: .rounded)).monospacedDigit()
            Text(caption).font(.caption.weight(.semibold)).opacity(0.75)
        }
    }

    private func line(_ title: String, _ value: String) -> some View {
        (Text("\(title): ").bold() + Text(value))
            .font(.footnote)
            .lineLimit(1)
            .opacity(0.9)
    }
}

/// The year as a book: Spotify's Your Year as a Book.
struct RecapBookCover: View {
    let book: Recap.YearBook
    let year: Int

    var body: some View {
        HStack(spacing: 0) {
            Rectangle()
                .fill(.black.opacity(0.3))
                .frame(width: 18)
            VStack(spacing: 16) {
                Text(String(year))
                    .font(.system(.caption, design: .serif).weight(.bold))
                    .tracking(3)
                    .opacity(0.8)
                Spacer()
                Text(book.title)
                    .font(.system(size: 32, weight: .bold, design: .serif))
                    .multilineTextAlignment(.center)
                    .minimumScaleFactor(0.5)
                Rectangle().frame(width: 60, height: 2).opacity(0.7)
                Text(book.subtitle)
                    .font(.system(.callout, design: .serif).italic())
                    .multilineTextAlignment(.center)
                    .opacity(0.9)
                Spacer()
                Text("BY YOU")
                    .font(.system(.caption, design: .serif).weight(.bold))
                    .tracking(3)
                    .opacity(0.8)
            }
            .padding(22)
        }
        .foregroundStyle(Color(red: 0.98, green: 0.94, blue: 0.85))
        .frame(width: 250, height: 360)
        .background(LinearGradient(colors: [Color(red: 0.55, green: 0.12, blue: 0.16), Color(red: 0.3, green: 0.05, blue: 0.1)],
                                   startPoint: .topLeading, endPoint: .bottomTrailing))
        .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
        .shadow(color: .black.opacity(0.5), radius: 18, x: 6, y: 10)
    }
}

/// The receipt behind a top list: the top twenty, each with its month-by-month breakdown.
/// Spotify's Listening Receipts.
struct RecapReceipt: View {
    enum Kind: String, Identifiable {
        case songs, artists, albums

        var id: String { rawValue }
        var title: String { rawValue.uppercased() }
        /// Artists are ranked by time, the rest by plays.
        var byMinutes: Bool { self == .artists }
    }

    let kind: Kind
    let year: Int
    let entries: [Recap.Entry]

    @Environment(\.dismiss) private var dismiss
    @State private var opened: String?

    private static let ink = Color(red: 0.12, green: 0.12, blue: 0.14)
    private static let initials = ["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                VStack(spacing: 4) {
                    Text("RECEIPT").font(.system(.title, design: .monospaced).weight(.heavy))
                    Text("TOP \(kind.title) · \(String(year))").font(.system(.subheadline, design: .monospaced).weight(.semibold))
                }
                .frame(maxWidth: .infinity)
                dashes
                HStack {
                    Text("ITEM")
                    Spacer()
                    Text(kind.byMinutes ? "MIN" : "PLAYS")
                }
                .font(.system(.caption, design: .monospaced).weight(.bold))
                ForEach(Array(entries.enumerated()), id: \.element.id) { place, entry in
                    row(place + 1, entry)
                }
                dashes
                HStack {
                    Text("TOTAL")
                    Spacer()
                    Text(total.formatted())
                }
                .font(.system(.headline, design: .monospaced).weight(.heavy))
                Text("Tap a line for its months. Counted from your play log.")
                    .font(.system(.caption2, design: .monospaced))
                    .opacity(0.7)
                    .frame(maxWidth: .infinity)
                    .padding(.top, 6)
            }
            .foregroundStyle(Self.ink)
            .padding(22)
            .background(Color(red: 0.98, green: 0.97, blue: 0.94), in: RoundedRectangle(cornerRadius: 4))
            .padding(16)
        }
        .background(Color.black.opacity(0.92))
        .overlay(alignment: .topTrailing) {
            Button {
                dismiss()
            } label: {
                Image(systemName: "xmark")
                    .font(.headline.weight(.bold))
                    .foregroundStyle(.white)
                    .padding(10)
                    .background(.black.opacity(0.5), in: Circle())
            }
            .accessibilityLabel("Close")
            .padding(24)
        }
        .presentationDragIndicator(.visible)
    }

    private var total: Int {
        entries.reduce(0) { $0 + (kind.byMinutes ? $1.minutes : $1.plays) }
    }

    private var dashes: some View {
        Text(String(repeating: "- ", count: 40))
            .font(.system(.caption, design: .monospaced))
            .lineLimit(1)
            .opacity(0.5)
    }

    private func row(_ rank: Int, _ entry: Recap.Entry) -> some View {
        let values = kind.byMinutes ? entry.monthlyMinutes : entry.monthlyPlays
        let isOpen = opened == entry.id
        return VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(String(format: "%02d", rank)).font(.system(.subheadline, design: .monospaced).weight(.bold))
                VStack(alignment: .leading, spacing: 1) {
                    Text(entry.name.uppercased()).font(.system(.subheadline, design: .monospaced).weight(.semibold)).lineLimit(1)
                    if let detail = entry.detail {
                        Text(detail).font(.system(.caption, design: .monospaced)).opacity(0.7).lineLimit(1)
                    }
                }
                Spacer(minLength: 8)
                Text((kind.byMinutes ? entry.minutes : entry.plays).formatted())
                    .font(.system(.subheadline, design: .monospaced).weight(.bold))
            }
            monthBars(values)
            if isOpen {
                Text(zip(Calendar.current.shortMonthSymbols, values).filter { $0.1 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: "  "))
                    .font(.system(.caption, design: .monospaced))
                    .fixedSize(horizontal: false, vertical: true)
                if let first = entry.firstPlayed {
                    Text("FIRST PLAYED \(first.formatted(.dateTime.month(.abbreviated).day().year()).uppercased())")
                        .font(.system(.caption2, design: .monospaced).weight(.semibold))
                        .opacity(0.7)
                }
            }
        }
        .contentShape(Rectangle())
        .onTapGesture {
            withAnimation(.snappy) { opened = isOpen ? nil : entry.id }
        }
        .padding(.vertical, 4)
    }

    private func monthBars(_ values: [Int]) -> some View {
        let peak = max(values.max() ?? 1, 1)
        return HStack(alignment: .bottom, spacing: 3) {
            ForEach(Array(values.enumerated()), id: \.offset) { month, value in
                VStack(spacing: 2) {
                    RoundedRectangle(cornerRadius: 1)
                        .fill(Self.ink.opacity(value > 0 ? 0.85 : 0.15))
                        .frame(height: max(2, 22 * CGFloat(value) / CGFloat(peak)))
                    Text(Self.initials[month]).font(.system(size: 8, weight: .semibold, design: .monospaced)).opacity(0.6)
                }
                .frame(maxWidth: .infinity)
            }
        }
        .frame(height: 34, alignment: .bottom)
        .padding(.leading, 26)
    }
}

/// The top artist's video, played on its page: what stands in for Spotify's artist messages.
/// What was playing pauses for it and carries on after.
struct RecapArtistVideo: View {
    let video: VideoClient.Video

    @Environment(AppState.self) private var appState
    @State private var player: AVPlayer?
    @State private var resumes = false

    var body: some View {
        Group {
            if let player {
                VideoPlayer(player: player)
            } else {
                Color.black.overlay(ProgressView().tint(.white))
            }
        }
        .aspectRatio(16 / 9, contentMode: .fit)
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .onAppear {
            guard player == nil, let url = appState.video.client.masterURL(videoID: video.id) else { return }
            if appState.player.isPlaying {
                appState.player.pause()
                resumes = true
            }
            let made = AVPlayer(url: url)
            player = made
            made.play()
        }
        .onDisappear {
            player?.pause()
            player = nil
            if resumes {
                resumes = false
                appState.player.play()
            }
        }
    }
}
