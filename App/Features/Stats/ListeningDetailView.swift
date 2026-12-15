import SwiftUI

/// What the play log's statistics are worked out from, by its length, its two ends and the day:
/// none of them changes until one of those does.
struct PlayLogKey: Hashable, Sendable {
    let count: Int
    let first: UUID?
    let last: UUID?
    let day: Date
    /// Which library's plays (`ListeningHistory.filterRevision`).
    let library: Int

    @MainActor
    init(_ history: ListeningHistory) {
        let plays = history.shown
        count = plays.count
        first = plays.first?.id
        last = plays.last?.id
        day = Calendar.current.startOfDay(for: .now)
        library = history.filterRevision
    }
}

extension AppState {
    /// Plays songs named by id, in order, from the first: what a chart row, a day's plays or
    /// On Repeat carries. Fetched all at once and put back in order; a song the server no longer
    /// has is left out.
    func playSongs(ids: [String], source: String) {
        let client = client
        Task {
            var found: [Int: Song] = [:]
            await withTaskGroup(of: (Int, Song?).self) { group in
                for (offset, id) in ids.enumerated() {
                    group.addTask { (offset, try? await client.song(id: id)) }
                }
                for await (offset, song) in group {
                    if let song { found[offset] = song }
                }
            }
            let songs = ids.indices.compactMap { found[$0] }
            guard !songs.isEmpty else { return }
            player.play(songs: songs, startingAt: 0, source: source)
        }
    }
}

/// One artist, album or song in the play log: how much, since when, how it ranks, its months,
/// and for an artist or an album, which of its songs and albums were played most.
///
/// Opened from Charts, Stats' other lists and the artist and album pages' Your Listening row.
struct ListeningDetailView: View {
    @Environment(AppState.self) private var appState
    @Environment(ListeningHistory.self) private var history

    let subject: ListeningSubject

    @State private var made: (key: PlayLogKey, focus: ListeningInsights.Focus)?

    private var focus: ListeningInsights.Focus? {
        guard let made, made.key == PlayLogKey(history) else { return nil }
        return made.focus
    }

    var body: some View {
        List {
            Group {
                Section { header }

                if let focus {
                    if focus.plays == 0 {
                        Section {
                            Text("Not in your play log yet.")
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        figuresSection(focus)
                        factsSection(focus)
                        Section {
                            MonthBars(months: focus.byMonth)
                                .frame(height: 80)
                                .listRowInsets(EdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 16))
                        } header: {
                            Text("Over Time")
                        }
                        if subject.kind == .song, let id = subject.songID {
                            SongEnergySection(songID: id)
                        }
                        if !focus.topSongs.isEmpty { topSongsSection(focus.topSongs) }
                        if !focus.topAlbums.isEmpty { topAlbumsSection(focus.topAlbums) }
                    }
                } else {
                    Section {
                        ProgressView().frame(maxWidth: .infinity)
                    }
                }

                linksSection
            }
            .glassRow()
        }
        .navigationTitle(subject.title)
        .navigationBarTitleDisplayMode(.inline)
        .playerClearance()
        .task(id: PlayLogKey(history)) { await work() }
    }

    private func work() async {
        let key = PlayLogKey(history)
        guard made?.key != key else { return }
        let plays = history.shown
        let subject = subject
        let focus = await Task.detached(priority: .userInitiated) {
            ListeningInsights.engineFocus(plays, subject)
        }.value
        guard !Task.isCancelled else { return }
        made = (key, focus)
    }

    // MARK: - Header

    private var header: some View {
        HStack(spacing: 16) {
            if subject.kind == .artist {
                ArtistArtwork(id: subject.coverArt, diameter: 88, initials: subject.title.monogram)
            } else {
                ArtworkImage(id: subject.coverArt, size: .card, cornerRadius: Metrics.radiusCard, fallbackText: subject.title)
                    .frame(width: 88, height: 88)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text("Your Listening · \(subject.kind.title)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Text(subject.title)
                    .font(.title3.weight(.bold))
                    .lineLimit(2)
                if let artist = subject.artist {
                    Text(artist)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
    }

    // MARK: - Figures

    private func figuresSection(_ focus: ListeningInsights.Focus) -> some View {
        Section {
            HStack {
                figure(focus.plays.formatted(), focus.plays == 1 ? "play" : "plays")
                Divider()
                figure(Charts.listened(focus.seconds), "listened")
                Divider()
                if let rank = focus.rank {
                    figure("#\(rank)", "of \(focus.ofKind.formatted()) \(subject.kind.plural)")
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 4)
        }
    }

    private func figure(_ value: String, _ label: String) -> some View {
        VStack(spacing: 2) {
            Text(value)
                .font(.title3.weight(.bold).monospacedDigit())
                .foregroundStyle(Color.appTint)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
            Text(label)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .frame(maxWidth: .infinity)
    }

    private func factsSection(_ focus: ListeningInsights.Focus) -> some View {
        Section {
            if let first = focus.first {
                LabeledContent("First heard") {
                    VStack(alignment: .trailing, spacing: 1) {
                        Text(first.formatted(.dateTime.month(.abbreviated).day().year()))
                        if subject.kind != .song, let song = focus.firstSong {
                            Text(song).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                }
            }
            if let last = focus.last {
                LabeledContent("Last played", value: last.formatted(.relative(presentation: .named)))
            }
            LabeledContent("Days played", value: focus.days.formatted())
            LabeledContent("Share of your listening", value: Self.percent(focus.share))
            if let day = focus.biggestDay {
                NavigationLink(value: Destination.listeningDay(day.date)) {
                    LabeledContent("Most in one day") {
                        VStack(alignment: .trailing, spacing: 1) {
                            Text(day.plays == 1 ? "1 play" : "\(day.plays) plays")
                            Text(day.date.formatted(.dateTime.month(.abbreviated).day().year()))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }

    static func percent(_ share: Double) -> String {
        let value = share * 100
        if value > 0 && value < 0.1 { return "<0.1%" }
        if value < 10 { return "\(value.formatted(.number.precision(.fractionLength(1))))%" }
        return "\(Int(value.rounded()))%"
    }

    // MARK: - Its songs and albums

    private func topSongsSection(_ rows: [ChartRow]) -> some View {
        Section {
            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                NavigationLink(value: Destination.listening(.song(row.title, artist: row.subtitle ?? subject.title, id: row.songID,
                                                                 albumID: row.albumID, artistID: row.artistID, coverArt: row.coverArt))) {
                    StatsRankRow(rank: index + 1, title: row.title, subtitle: nil,
                                 coverArt: row.coverArt, round: false, trailing: row.plays == 1 ? "1 play" : "\(row.plays) plays")
                }
                .contextMenu {
                    Button {
                        appState.playSongs(ids: rows[index...].compactMap(\.songID), source: subject.title)
                    } label: {
                        Label("Play from Here", systemImage: "play.fill")
                    }
                }
            }
        } header: {
            Text("Most Played Songs")
        } footer: {
            Text("Touch and hold a song to play the list from there.")
        }
    }

    private func topAlbumsSection(_ rows: [ChartRow]) -> some View {
        Section("Most Played Albums") {
            ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                NavigationLink(value: Destination.listening(.album(row.title, artist: row.subtitle, id: row.albumID,
                                                                  artistID: row.artistID, coverArt: row.coverArt))) {
                    StatsRankRow(rank: index + 1, title: row.title, subtitle: nil, coverArt: row.coverArt, round: false,
                                 trailing: row.plays == 1 ? "1 play" : "\(row.plays) plays")
                }
            }
        }
    }

    // MARK: - Out to the library

    @ViewBuilder
    private var linksSection: some View {
        Section {
            switch subject.kind {
            case .song:
                if let id = subject.songID {
                    Button {
                        appState.playSongs(ids: [id], source: subject.title)
                    } label: {
                        Label("Play", systemImage: "play.fill")
                    }
                }
                if let albumID = focus?.albumID, let name = focus?.album {
                    NavigationLink(value: Destination.album(AlbumRef(id: albumID, name: name, artist: subject.artist, coverArt: subject.coverArt))) {
                        Label("Go to Album", systemImage: "square.stack")
                    }
                }
                if let artistID = subject.artistID, let artist = subject.artist {
                    NavigationLink(value: Destination.artist(ArtistRef(id: artistID, name: artist))) {
                        Label("Go to Artist", systemImage: "music.mic")
                    }
                }
            case .album:
                if let albumID = subject.albumID {
                    NavigationLink(value: Destination.album(AlbumRef(id: albumID, name: subject.title, artist: subject.artist, coverArt: subject.coverArt))) {
                        Label("Go to Album", systemImage: "square.stack")
                    }
                }
                if let artistID = subject.artistID, let artist = subject.artist {
                    NavigationLink(value: Destination.artist(ArtistRef(id: artistID, name: artist))) {
                        Label("Go to Artist", systemImage: "music.mic")
                    }
                }
            case .artist:
                if let artistID = subject.artistID {
                    NavigationLink(value: Destination.artist(ArtistRef(id: artistID, name: subject.title, coverArt: subject.coverArt))) {
                        Label("Go to Artist", systemImage: "music.mic")
                    }
                }
            }
        }
    }
}

/// One day of the play log: how long, who, and every play in order. Opened from a square in
/// Every Day, your biggest day, or an artist's or song's most-in-one-day.
struct ListeningDayView: View {
    @Environment(AppState.self) private var appState
    @Environment(ListeningHistory.self) private var history

    let date: Date

    @State private var made: (key: PlayLogKey, day: ListeningInsights.Day)?

    private var day: ListeningInsights.Day? {
        guard let made, made.key == PlayLogKey(history) else { return nil }
        return made.day
    }

    var body: some View {
        List {
            Group {
                Section {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(date.formatted(.dateTime.weekday(.wide)))
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.secondary)
                        Text(date.formatted(.dateTime.month(.wide).day().year()))
                            .font(.title2.weight(.bold))
                    }
                    .padding(.vertical, 4)
                    if let day {
                        HStack {
                            figure(Charts.listened(day.seconds), "listened")
                            Divider()
                            figure(day.plays.count.formatted(), day.plays.count == 1 ? "play" : "plays")
                            Divider()
                            figure(Set(day.plays.map { SearchRanking.normalised($0.artist) }).count.formatted(), "artists")
                        }
                        .frame(maxWidth: .infinity)
                    }
                }

                if let day {
                    if day.plays.isEmpty {
                        Section {
                            Text("No music this day.").foregroundStyle(.secondary)
                        }
                    } else {
                        Section("Top Artists") {
                            ForEach(Array(day.artists.enumerated()), id: \.element.id) { index, row in
                                NavigationLink(value: Destination.listening(.artist(row.title, id: row.artistID, coverArt: row.coverArt))) {
                                    StatsRankRow(rank: index + 1, title: row.title, subtitle: nil, coverArt: row.coverArt, round: true,
                                                 trailing: row.plays == 1 ? "1 play" : "\(row.plays) plays")
                                }
                            }
                        }
                        Section {
                            ForEach(Array(day.plays.enumerated()), id: \.offset) { index, play in
                                Button {
                                    // From the tapped play on, up to fifty: a day can hold hundreds.
                                    let ids = day.plays[index...].prefix(50).map(\.songID)
                                    appState.playSongs(ids: Array(ids), source: date.formatted(.dateTime.month(.abbreviated).day().year()))
                                } label: {
                                    HStack(spacing: Metrics.itemSpacing) {
                                        Text(play.at.formatted(date: .omitted, time: .shortened))
                                            .font(.caption.monospacedDigit())
                                            .foregroundStyle(.secondary)
                                            .frame(width: 64, alignment: .leading)
                                        ArtworkImage(id: play.coverArt, size: .thumb, cornerRadius: 4, fallbackText: play.title)
                                            .frame(width: 36, height: 36)
                                        VStack(alignment: .leading, spacing: 1) {
                                            Text(play.title).lineLimit(1)
                                            Text(play.artist).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                        }
                                        Spacer(minLength: 0)
                                    }
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        } header: {
                            Text("Every Play")
                        } footer: {
                            Text("Tap a song to play the day from there.")
                        }
                    }
                } else {
                    Section { ProgressView().frame(maxWidth: .infinity) }
                }
            }
            .glassRow()
        }
        .navigationTitle(date.formatted(.dateTime.month(.abbreviated).day().year()))
        .navigationBarTitleDisplayMode(.inline)
        .playerClearance()
        .task(id: PlayLogKey(history)) { await work() }
    }

    private func work() async {
        let key = PlayLogKey(history)
        guard made?.key != key else { return }
        let plays = history.shown
        let date = date
        let day = await Task.detached(priority: .userInitiated) {
            ListeningInsights.engineDay(plays, date)
        }.value
        guard !Task.isCancelled else { return }
        made = (key, day)
    }

    private func figure(_ value: String, _ label: String) -> some View {
        VStack(spacing: 2) {
            Text(value)
                .font(.title3.weight(.bold).monospacedDigit())
                .foregroundStyle(Color.appTint)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
            Text(label).font(.caption2).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
    }
}

/// A numbered row with artwork, a title, maybe a subtitle and a figure at the end: the shape of
/// every ranked list in Stats.
struct StatsRankRow: View {
    let rank: Int?
    let title: String
    let subtitle: String?
    let coverArt: String?
    let round: Bool
    let trailing: String

    var body: some View {
        HStack(spacing: Metrics.itemSpacing) {
            if let rank {
                Text("\(rank)")
                    .font(.footnote.monospacedDigit())
                    .foregroundStyle(.tertiary)
                    .frame(width: 20, alignment: .trailing)
            }
            if round {
                ArtistArtwork(id: coverArt, diameter: 40, initials: title.monogram)
            } else {
                ArtworkImage(id: coverArt, size: .thumb, cornerRadius: 4, fallbackText: title)
                    .frame(width: 40, height: 40)
            }
            VStack(alignment: .leading, spacing: 1) {
                Text(title).lineLimit(1)
                if let subtitle {
                    Text(subtitle).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            Text(trailing)
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .contentShape(Rectangle())
    }
}

/// Plays a month as bars, oldest at the left, with the first and last month underneath.
struct MonthBars: View {
    let months: [MonthPlays]

    var body: some View {
        let peak = max(months.map(\.plays).max() ?? 1, 1)
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(months.enumerated()), id: \.offset) { _, month in
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(month.plays == 0 ? Color.secondary.opacity(0.15) : Color.appTint.opacity(0.85))
                        .frame(height: max(2, CGFloat(month.plays) / CGFloat(peak) * 56))
                        .accessibilityLabel("\(month.month.formatted(.dateTime.month(.wide).year())): \(month.plays) plays")
                }
            }
            if let first = months.first?.month, let last = months.last?.month {
                HStack {
                    Text(first.formatted(.dateTime.month(.abbreviated).year()))
                    Spacer()
                    if first != last { Text(last.formatted(.dateTime.month(.abbreviated).year())) }
                }
                .font(.caption2)
                .foregroundStyle(.tertiary)
            }
        }
    }
}

/// The artist and album pages' way into their listening page: how much it was played, its rank
/// and since when, in one row. The page works the figures out (`focus(of:in:)`) and leaves the
/// row out for something never played.
struct YourListeningRow: View {
    let subject: ListeningSubject
    let focus: ListeningInsights.Focus
    /// A card of its own, for a page that is not a list.
    var boxed = false

    var body: some View {
        NavigationLink(value: Destination.listening(subject)) {
            HStack(spacing: Metrics.itemSpacing) {
                Image(systemName: "chart.bar.xaxis")
                    .font(.title3)
                    .foregroundStyle(Color.appTint)
                    .frame(width: 28)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Your Listening").font(.headline)
                    Text(summary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
                Spacer(minLength: 0)
                if boxed {
                    Image(systemName: "chevron.right")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
            }
            .padding(boxed ? 14 : 0)
            .background {
                if boxed {
                    RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.secondary.opacity(0.12))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private var summary: String {
        var parts = [focus.plays == 1 ? "1 play" : "\(focus.plays.formatted()) plays", Charts.listened(focus.seconds)]
        if let rank = focus.rank { parts.append("#\(rank) of your \(subject.kind.plural)") }
        if let first = focus.first { parts.append("since \(first.formatted(.dateTime.month(.abbreviated).year()))") }
        return parts.joined(separator: " · ")
    }

    /// The figures for a page's row, off the main thread.
    @MainActor
    static func focus(of subject: ListeningSubject, in history: ListeningHistory) async -> ListeningInsights.Focus {
        let plays = history.shown
        return await Task.detached(priority: .utility) {
            ListeningInsights.engineFocus(plays, subject)
        }.value
    }
}

/// A song's loudness over its length, from its analysis: where it builds and where it rests.
private struct SongEnergySection: View {
    @Environment(AppState.self) private var appState
    let songID: String

    var body: some View {
        let store = appState.trackAnalyses
        Section {
            switch store.state(for: songID) {
            case .found(let found):
                let energy = found.analysis.energy.values
                CurveShape(values: energy, floor: max(energy.min() ?? -60, -60))
                    .fill(Color.appTint.opacity(0.5))
                    .frame(height: 70)
                    .listRowInsets(EdgeInsets(top: 12, leading: 16, bottom: 12, trailing: 16))
                    .accessibilityLabel("The song's energy over its length")
            case .reading:
                ProgressView().frame(maxWidth: .infinity)
            case .notYet, .unreachable, .unreadable:
                Text("No analysis of this song yet").foregroundStyle(.secondary)
            }
        } header: {
            Text("Energy Over the Song")
        } footer: {
            Text("Estimated from the audio")
        }
        .task(id: songID) { store.request(songID) }
    }
}

