import SwiftUI

/// Stats' lately: On Repeat, On the Rise, Cooling Off and New to You. Sections, not a screen,
/// so they sit in Stats' own list.
struct RecentInsightSections: View {
    @Environment(AppState.self) private var appState

    let insights: StatsInsights

    var body: some View {
        if !insights.onRepeat.isEmpty { onRepeatSection(insights.onRepeat) }
        if !insights.rising.isEmpty {
            moverSection("On the Rise", insights.rising, footer: "Played more in the last 30 days than in the 30 before.")
                .id("rising")
        }
        if !insights.cooling.isEmpty {
            moverSection("Cooling Off", insights.cooling, footer: "Played less in the last 30 days than in the 30 before.")
        }
        if !insights.discoveries.isEmpty { newSection(insights.discoveries, count: insights.discoveryCount) }
    }

    private func onRepeatSection(_ rows: [ChartRow]) -> some View {
        Section {
            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                Button {
                    appState.playSongs(ids: rows[index...].compactMap(\.songID), source: "On Repeat")
                } label: {
                    StatsRankRow(rank: index + 1, title: row.title, subtitle: row.subtitle, coverArt: row.coverArt, round: false,
                                 trailing: "\(row.plays) plays")
                }
                .buttonStyle(.plain)
            }
        } header: {
            Text("On Repeat")
        } footer: {
            Text("What you've played most in the last two weeks. Tap a song to play the list from there.")
        }
        .id("onrepeat")
    }

    private func moverSection(_ title: String, _ movers: [ListeningInsights.Mover], footer: String) -> some View {
        Section {
            ForEach(movers) { mover in
                NavigationLink(value: Destination.listening(.artist(mover.artist.title, id: mover.artist.artistID, coverArt: mover.artist.coverArt))) {
                    HStack(spacing: Metrics.itemSpacing) {
                        ArtistArtwork(id: mover.artist.coverArt, diameter: 40, initials: mover.artist.title.monogram)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(mover.artist.title).lineLimit(1)
                            Text("\(mover.recent) plays, \(mover.change > 0 ? "up" : "down") from \(mover.before)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 8)
                        Text(mover.change > 0 ? "+\(mover.change)" : "\u{2212}\(-mover.change)")
                            .font(.headline.monospacedDigit())
                            .foregroundStyle(mover.change > 0 ? Color.appTint : Color.secondary)
                    }
                }
            }
        } header: {
            Text(title)
        } footer: {
            Text(footer)
        }
    }

    private func newSection(_ found: [ListeningInsights.Discovery], count: Int) -> some View {
        Section {
            ForEach(found) { artist in
                NavigationLink(value: Destination.listening(.artist(artist.artist, id: artist.artistID, coverArt: artist.coverArt))) {
                    HStack(spacing: Metrics.itemSpacing) {
                        ArtistArtwork(id: artist.coverArt, diameter: 40, initials: artist.artist.monogram)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(artist.artist).lineLimit(1)
                            Text("Found \(artist.firstHeard.formatted(.dateTime.month(.abbreviated).day())) with \(artist.firstSong)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 8)
                        Text(artist.plays == 1 ? "1 play" : "\(artist.plays) plays")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
            }
        } header: {
            Text("New to You")
        } footer: {
            Text(count == 1 ? "The artist you played for the first time in the last 30 days."
                            : "Artists you played for the first time in the last 30 days: \(count) in all\(count > found.count ? ", the most played shown" : "").")
        }
        .id("newtoyou")
    }
}

/// Each year's top five artists and songs, side by side, oldest at the left. In place of a list
/// of years: each card has the year's plays and time too.
struct ThenAndNowSection: View {
    let eras: [ListeningInsights.Era]

    var body: some View {
        if !eras.isEmpty {
            Section {
                ScrollView(.horizontal) {
                    LazyHStack(alignment: .top, spacing: 12) {
                        ForEach(eras) { era in
                            EraCard(era: era)
                        }
                    }
                    .padding(.vertical, 12)
                }
                .contentMargins(.horizontal, 16, for: .scrollContent)
                .scrollIndicators(.hidden)
                .defaultScrollAnchor(.trailing)
                .listRowInsets(EdgeInsets())
            } header: {
                Text("Then and Now")
            } footer: {
                Text("Each year's top five artists and songs, the newest at the right. Tap one for its own story.")
            }
            .id("thenandnow")
        }
    }
}

private struct EraCard: View {
    let era: ListeningInsights.Era

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 1) {
                Text(String(era.year))
                    .font(.title2.weight(.heavy).monospacedDigit())
                    .foregroundStyle(Color.appTint)
                Text("\(era.plays.formatted()) plays · \(Charts.listened(era.seconds))")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            group("Artists") {
                ForEach(Array(era.artists.enumerated()), id: \.element.id) { index, row in
                    NavigationLink(value: Destination.listening(.artist(row.title, id: row.artistID, coverArt: row.coverArt))) {
                        line(index + 1, row.title, nil, row.plays)
                    }
                    .buttonStyle(.plain)
                }
            }

            group("Songs") {
                ForEach(Array(era.songs.enumerated()), id: \.element.id) { index, row in
                    NavigationLink(value: Destination.listening(.song(row.title, artist: row.subtitle ?? "", id: row.songID,
                                                                     albumID: row.albumID, artistID: row.artistID, coverArt: row.coverArt))) {
                        line(index + 1, row.title, row.subtitle, row.plays)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .padding(14)
        .frame(width: 250, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color.secondary.opacity(0.12)))
    }

    private func group<Content: View>(_ title: String, @ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title.uppercased())
                .font(.caption2.weight(.semibold))
                .foregroundStyle(.secondary)
            content()
        }
    }

    private func line(_ rank: Int, _ title: String, _ subtitle: String?, _ plays: Int) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text("\(rank)")
                .font(.caption.monospacedDigit())
                .foregroundStyle(.tertiary)
                .frame(width: 12, alignment: .trailing)
            VStack(alignment: .leading, spacing: 0) {
                Text(title).font(.subheadline).lineLimit(1)
                if let subtitle {
                    Text(subtitle).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 4)
            Text("\(plays)")
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
        }
        .contentShape(Rectangle())
    }
}

/// Stats against the library: the decades the music came out in, and how much of the library
/// has been heard, with the albums never played by the artists played most, from the library's
/// album list (`LibraryIndex`).
struct LibraryInsightSections: View {
    let insights: LibraryInsights

    var body: some View {
        if !insights.decades.isEmpty { decadesSection(insights.decades, undated: insights.undated) }
        if insights.explored.albums > 0 { exploredSection(insights.explored) }
    }

    private func decadesSection(_ decades: [ListeningInsights.Decade], undated: Int) -> some View {
        let peak = max(decades.map(\.plays).max() ?? 1, 1)
        let total = max(decades.reduce(0) { $0 + $1.plays }, 1)
        return Section {
            ForEach(decades) { decade in
                NavigationLink(value: Destination.decade(decade.start)) {
                    HStack(spacing: Metrics.itemSpacing) {
                        Text(decade.title)
                            .font(.subheadline.weight(.semibold).monospacedDigit())
                            .frame(width: 54, alignment: .leading)
                        GeometryReader { proxy in
                            Capsule()
                                .fill(Color.appTint.opacity(0.85))
                                .frame(width: max(4, proxy.size.width * CGFloat(decade.plays) / CGFloat(peak)), height: 10)
                                .frame(maxHeight: .infinity, alignment: .center)
                        }
                        .frame(height: 22)
                        VStack(alignment: .trailing, spacing: 0) {
                            Text(decade.plays.formatted())
                                .font(.caption.monospacedDigit())
                            Text(ListeningDetailView.percent(Double(decade.plays) / Double(total)))
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        .frame(width: 56, alignment: .trailing)
                    }
                }
                .accessibilityLabel("\(decade.title): \(decade.plays) plays")
            }
        } header: {
            Text("By Release Decade")
        } footer: {
            Text("When the music you play came out, from each album's original release year. Tap a decade for its albums."
                 + (undated > 0 ? " \(undated.formatted()) plays are of albums with no year, or not in the library." : ""))
        }
    }

    private func exploredSection(_ explored: ListeningInsights.Explored) -> some View {
        Section {
            share("Songs", explored.songsHeard, of: explored.songs, explored.songShare)
            share("Albums", explored.albumsHeard, of: explored.albums, explored.albumShare)
            share("Artists", explored.artistsHeard, of: explored.artists, explored.artistShare)

            if !explored.unplayed.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Never played, by artists you love")
                        .font(.subheadline.weight(.semibold))
                        .padding(.horizontal, 16)
                    ScrollView(.horizontal) {
                        LazyHStack(alignment: .top, spacing: Metrics.itemSpacing) {
                            ForEach(explored.unplayed) { album in
                                NavigationLink(value: Destination.album(AlbumRef(id: album.id, name: album.name, artist: album.artist, coverArt: album.coverArt))) {
                                    VStack(alignment: .leading, spacing: 4) {
                                        ArtworkImage(id: album.coverArt, size: .card, cornerRadius: Metrics.radiusCard, fallbackText: album.name)
                                            .frame(width: 120, height: 120)
                                        Text(album.name).font(.caption).lineLimit(1)
                                        Text([album.artist, (album.originalReleaseDate?.year ?? album.year).map { String($0) }]
                                            .compactMap { $0 }.joined(separator: " · "))
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                    }
                                    .frame(width: 120)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    .contentMargins(.horizontal, 16, for: .scrollContent)
                    .scrollIndicators(.hidden)
                }
                .padding(.vertical, 10)
                .listRowInsets(EdgeInsets())
            }
        } header: {
            Text("Library Explored")
        } footer: {
            Text("How much of your library you have played at least once, each record counted once even when both library folders hold it.")
        }
        .id("explored")
    }

    private func share(_ title: String, _ heard: Int, of total: Int, _ fraction: Double) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(title)
                Spacer()
                Text("\(heard.formatted()) of \(total.formatted())")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                Text(ListeningDetailView.percent(fraction))
                    .font(.subheadline.weight(.semibold).monospacedDigit())
                    .foregroundStyle(Color.appTint)
                    .frame(width: 56, alignment: .trailing)
            }
            ProgressView(value: fraction)
                .tint(Color.appTint)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}
