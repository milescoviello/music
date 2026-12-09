import SwiftUI
import UniformTypeIdentifiers

/// Listening statistics, all time, and what the server holds.
///
/// Every figure is all time: there is no window to pick. The play log they come from is
/// the server's own, every play any player logged back to the first (Plex's era
/// included), which `TasteSync` brings in through sonic, with what this app and the other
/// devices recorded.
///
/// One list of each thing (asked for 11-28: some of it read like duplicates). The ranked songs,
/// albums and artists are Charts' alone; Home has the recently played. No way to clear the
/// history from here.
struct StatsView: View {
    @Environment(AppState.self) private var appState
    @Environment(ListeningHistory.self) private var history
    @Environment(LibraryScopeStore.self) private var scope

    @State private var figures = HistoryFigures()
    @State private var scan: ScanStatus?
    @State private var starred: Starred2?
    @State private var nowPlaying: [NowPlayingEntry] = []
    /// The log in figures, worked out off the main thread for the log it was made from.
    @State private var numbers: (key: NumbersKey, value: ListeningNumbers)?
    /// Where you stand among your top artists' listeners, from ListenBrainz through sonic.
    @State private var standing: [SonicClient.Standing] = []
    /// The songs skipped most, worked out off the main thread for the skips and plays it was made from.
    @State private var skipped: [SkipStats.Song] = []
    /// The year whose Wrapped is open: this one from the card, an earlier one from Earlier Years.
    @State private var wrapped: WrappedYear?
    /// Every year there is a Wrapped of, newest first (`Recap.years`), worked out with the insights.
    @State private var wrappedYears: [ListeningYear] = []
    /// The server's own count of its play log: the all-time figures, when it can be had.
    @State private var server: SonicClient.ServerPlaysSummary?
    @State private var isPickingImport = false
    @State private var isImporting = false
    @State private var importReport: String?
    /// A day tapped in Every Day, or your biggest day, opened on its own page.
    @State private var openedDay: Date?
    /// Lately and the years side by side, and the same against the library, each for what it was made from.
    @State private var insights: (key: PlayLogKey, value: StatsInsights)?
    @State private var libraryInsights: (key: LibraryInsightsKey, value: LibraryInsights)?
    /// The simulator tour's listening page (`MUSIC_SHOW=stats`).
    @State private var tourSubject: ListeningSubject?

    var body: some View {
        ScrollViewReader { proxy in
        List {
            Group {
                Section {
                    Button {
                        wrapped = WrappedYear(year: thisYear)
                    } label: {
                        HStack(spacing: 14) {
                            Image(systemName: "sparkles")
                                .font(.title.weight(.bold))
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Your \(String(thisYear)) Wrapped")
                                    .font(.title3.weight(.heavy))
                                Text("Your year in music, a story at a time")
                                    .font(.subheadline)
                                    .opacity(0.85)
                            }
                            Spacer(minLength: 0)
                            Image(systemName: "chevron.right")
                        }
                        .foregroundStyle(.white)
                        .padding(.vertical, 10)
                    }
                    .listRowBackground(
                        LinearGradient(colors: [Color.appTint, Color(red: 0.12, green: 0.84, blue: 0.38)],
                                       startPoint: .topLeading, endPoint: .bottomTrailing)
                    )
                    earlierWrapped
                }
                // In the same order on Linux (StatsPage): the whole picture; what is playing lately;
                // the tops, all time or by period; when you listen, over the day, the week and every
                // day; what you pass over, your scores and picks, and what of the library you reach; then what is live, the
                // server and this phone, and your data.
                listeningSection
                if let insights = insights?.value { RecentInsightSections(insights: insights) }
                ChartsSections()
                genreSection.id("genres")
                standingSection.id("standing")
                shapeSection.id("shape")
                calendarSection
                skippedSection
                RatingSections().id("scores")
                if let libraryInsights = libraryInsights?.value { LibraryInsightSections(insights: libraryInsights) }
                nowPlayingSection
                librarySection.id("library")
                StorageSection()
                dataSection.id("data")
            }
            .glassRow()
        }
        .navigationTitle("Stats")
        .fullScreenCover(item: $wrapped) { RecapView(year: $0.year) }
        .navigationDestination(item: $openedDay) { day in
            ListeningDayView(date: day).pageBackdrop()
        }
        .playerClearance()
        .refreshable { await load() }
        .task { await load() }
        .task(id: numbersKey) { await work(numbersKey) }
        .task(id: skipKey) { await rankSkips(skipKey) }
        .task(id: PlayLogKey(history)) { await workInsights() }
        .task(id: scope.generation) { await appState.libraryIndex.ensureLoaded(scope: scope.scope) }
        .task(id: libraryInsightsKey) { await workLibraryInsights(libraryInsightsKey) }
        #if targetEnvironment(simulator)
        .navigationDestination(item: $tourSubject) { subject in
            ListeningDetailView(subject: subject).pageBackdrop()
        }
        // The Duo look check (MainTabView.openFromLaunchEnvironment): Wrapped on its own, or with
        // MUSIC_SHOW=stats a tour down the screen, a section every 5 s, then a day and an artist's
        // listening page, for the pictures.
        .task {
            let show = ProcessInfo.processInfo.environment["MUSIC_SHOW"]
            if show == "stats" {
                try? await Task.sleep(for: .seconds(15))
                // In Numbers as the bottom of the screen above On Repeat: scrolled to directly, it stayed put
                for (section, anchor) in [("onrepeat", UnitPoint.bottom), ("onrepeat", .top), ("newtoyou", .top), ("genres", .top),
                                          ("explored", .top), ("data", .top)] {
                    try? await Task.sleep(for: .seconds(5))
                    withAnimation { proxy.scrollTo(section, anchor: anchor) }
                }
                try? await Task.sleep(for: .seconds(5))
                openedDay = numbers?.value.biggestDay?.date
                try? await Task.sleep(for: .seconds(5))
                openedDay = nil
                try? await Task.sleep(for: .seconds(2))
                let all = ChartPeriod(span: .all, start: .distantPast, end: .distantFuture)
                if let top = Charts.topArtists(history.plays.map(\.chartPlay), in: all, limit: 1).first {
                    tourSubject = .artist(top.title, id: top.artistID, coverArt: top.coverArt)
                }
            }
            if show == "scores" {
                // Your Scores and stay there (`RatingSections`), for its pictures.
                try? await Task.sleep(for: .seconds(15))
                withAnimation { proxy.scrollTo("scores", anchor: .top) }
            }
            guard show == "wrapped" else { return }
            // Long enough for the first sync to bring the stand-in's plays in, and for a picture of Stats.
            try? await Task.sleep(for: .seconds(20))
            wrapped = WrappedYear(year: thisYear)
        }
        #endif
        }
    }

    // MARK: - Listening

    @ViewBuilder
    private var listeningSection: some View {
        Section {
            VStack(spacing: 4) {
                Text(totalMinutes.formatted())
                    .font(.system(size: 48, weight: .heavy, design: .rounded).monospacedDigit())
                    .foregroundStyle(Color.appTint)
                    .minimumScaleFactor(0.5)
                    .lineLimit(1)
                Text("minutes listened")
                    .font(.headline)
                Text(hoursAndDays)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 6)

            HStack {
                figure(totalPlays.formatted(), "plays")
                Divider()
                figure("\(log.streak)", "day streak")
                Divider()
                figure(appState.skips.count(in: .all).formatted(), "skipped")
            }
            .frame(maxWidth: .infinity)

            numbersGrid
        } header: {
            Text("Your Listening, All Time")
        } footer: {
            if let first = firstPlay {
                Text("Every play your server has logged since \(first.formatted(.dateTime.month(.wide).day().year())), from any player.")
            } else {
                Text("Nothing yet. The server's play log comes in when the app next reaches it.")
            }
        }
    }

    // MARK: - In numbers

    /// What the numbers were made from: the log, by its length and its two ends, and the day.
    struct NumbersKey: Equatable, Sendable {
        var count: Int
        var first: UUID?
        var last: UUID?
        var day: Date
    }

    private var numbersKey: NumbersKey {
        let plays = history.plays
        return NumbersKey(count: plays.count, first: plays.first?.id, last: plays.last?.id,
                          day: Calendar.current.startOfDay(for: .now))
    }

    /// The figures off the main thread, then the standing for the top artists they name.
    private func work(_ key: NumbersKey) async {
        let plays = history.plays
        let made = await Task.detached(priority: .userInitiated) { ListeningNumbers.of(plays) }.value
        guard !Task.isCancelled else { return }
        numbers = (key, made)
        let top = current.artists.prefix(6).map { (name: $0.name, plays: $0.count) }
        guard !top.isEmpty else { return }
        let client = SonicClient(configuration: appState.sonic.configuration)
        if let answer = try? await client.standing(Array(top)), !Task.isCancelled {
            standing = answer.filter { $0.topPercent != nil || $0.times != nil }
            await Diagnostics.shared.record("stats", "standing for \(top.count) artists: \(standing.count) answered")
        }
    }

    private func workInsights() async {
        let key = PlayLogKey(history)
        guard insights?.key != key else { return }
        let plays = history.plays
        let year = thisYear
        let (made, years) = await Task.detached(priority: .userInitiated) {
            (StatsInsights.of(plays), Recap.years(ListeningShape.years(plays), thisYear: year))
        }.value
        guard !Task.isCancelled else { return }
        insights = (key, made)
        wrappedYears = years
    }

    // MARK: - Wrapped

    struct WrappedYear: Identifiable {
        let year: Int
        var id: Int { year }
    }

    private var thisYear: Int {
        Calendar.current.component(.year, from: .now)
    }

    /// The years before this one with plays in the log, as a menu under the card: one row
    /// however far back the log goes.
    @ViewBuilder
    private var earlierWrapped: some View {
        let earlier = wrappedYears.filter { $0.year != thisYear }
        if !earlier.isEmpty {
            Menu {
                ForEach(earlier) { year in
                    Button {
                        wrapped = WrappedYear(year: year.year)
                    } label: {
                        Text("Your \(String(year.year)) Wrapped")
                        Text("\(year.plays.formatted()) plays")
                    }
                }
            } label: {
                HStack {
                    Label("Earlier Years", systemImage: "calendar")
                    Spacer()
                    Image(systemName: "chevron.up.chevron.down")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
                .contentShape(Rectangle())
            }
        }
    }

    /// What the library figures depend on: the log, and which album list, by its size and scope.
    struct LibraryInsightsKey: Hashable, Sendable {
        let log: PlayLogKey
        let albums: Int
        let scope: String?
    }

    private var libraryInsightsKey: LibraryInsightsKey {
        LibraryInsightsKey(log: PlayLogKey(history), albums: appState.libraryIndex.albums.count, scope: appState.libraryIndex.loadedScope)
    }

    private func workLibraryInsights(_ key: LibraryInsightsKey) async {
        guard libraryInsights?.key != key else { return }
        let albums = appState.libraryIndex.albums
        guard !albums.isEmpty else { return }
        let plays = history.plays
        let made = await Task.detached(priority: .utility) { LibraryInsights.of(plays, albums: albums) }.value
        guard !Task.isCancelled else { return }
        libraryInsights = (key, made)
    }

    /// What the skip ranking depends on: how many skips and how many plays there are now.
    struct SkipKey: Equatable, Sendable {
        var skips: Int
        var plays: Int
    }

    private var skipKey: SkipKey {
        SkipKey(skips: appState.skips.skips.count, plays: history.plays.count)
    }

    private func rankSkips(_ key: SkipKey) async {
        let skips = appState.skips.skips
        let plays = history.plays
        let made = await Task.detached(priority: .userInitiated) { SkipStats.mostSkipped(skips, plays: plays) }.value
        guard !Task.isCancelled else { return }
        skipped = made
    }

    /// What was In Numbers, under the totals it adds to: the two said the same things twice.
    @ViewBuilder
    private var numbersGrid: some View {
        if let numbers = numbers?.value, numbers.plays > 0 {
            // As many columns as fit: two on the phone folded, more on the Duo unfolded.
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12, alignment: .topLeading)],
                      alignment: .leading, spacing: 14) {
                tile(percent(numbers.listenedShare), "of days had music",
                     "\(numbers.daysListened.formatted()) of \(numbers.days.formatted())")
                tile("\(numbers.minutesPerDay.formatted()) min", "a day on average", nil)
                tile("\(numbers.longestStreak.formatted()) days", "longest streak", nil)
                if let day = numbers.biggestDay {
                    Button {
                        openedDay = day.date
                    } label: {
                        tile(duration(day.seconds), "your biggest day", day.date.formatted(.dateTime.month(.abbreviated).day().year()))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
                if let weekday = numbers.favouriteWeekday {
                    tile(Calendar.current.weekdaySymbols[weekday - 1], "your day of the week",
                         "\(percent(numbers.weekdayShare)) of plays")
                }
                tile(percent(numbers.nightShare), "after 10 PM", "night listening")
                tile(numbers.songs.formatted(), "different songs", nil)
                tile(numbers.artists.formatted(), "different artists", "\(numbers.albums.formatted()) albums")
                if let top = numbers.topArtist {
                    tile(percent(numbers.topArtistShare), "of plays were", top)
                }
                tile(percent(numbers.topTenShare), "from your top 10 artists", nil)
                tile(percent(numbers.repeatShare), "on repeat", "songs played 10+ times")
                if let first = numbers.first, Calendar.current.component(.year, from: first) < Calendar.current.component(.year, from: .now) {
                    tile(numbers.newArtistsThisYear.formatted(), "new artists this year", nil)
                }
            }
            .padding(.vertical, 6)
            .id("numbers")
        }
    }

    private func tile(_ value: String, _ label: String, _ detail: String?) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(value)
                .font(.title3.weight(.bold).monospacedDigit())
                .foregroundStyle(Color.appTint)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
            Text(label)
                .font(.caption)
                .lineLimit(1)
            if let detail {
                Text(detail)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func percent(_ share: Double) -> String {
        let value = share * 100
        return value > 0 && value < 1 ? "<1%" : "\(Int(value.rounded()))%"
    }

    private func duration(_ seconds: Int) -> String {
        let hours = seconds / 3_600, minutes = seconds % 3_600 / 60
        return hours > 0 ? "\(hours) h \(minutes) min" : "\(minutes) min"
    }

    // MARK: - Top listener

    @ViewBuilder
    private var standingSection: some View {
        if !standing.isEmpty {
            Section {
                ForEach(standing) { row in
                    HStack(spacing: Metrics.itemSpacing) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(row.name).lineLimit(1)
                            Text(standingDetail(row))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                        Spacer(minLength: 8)
                        if let top = row.topPercent {
                            Text("Top \(topPercent(top))")
                                .font(.headline.monospacedDigit())
                                .foregroundStyle(Color.appTint)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            } header: {
                Text("Top Listener")
            } footer: {
                Text("Against everyone on ListenBrainz who plays each artist: how many listeners they have and how much they play. "
                     + "Your place is exact when you outplay one of their top listeners and estimated otherwise.")
            }
        }
    }

    private func standingDetail(_ row: SonicClient.Standing) -> String {
        var parts = ["\(row.plays.formatted()) plays"]
        if let times = row.times {
            parts.append(times >= 1.05 ? "\(times.formatted(.number.precision(.fractionLength(0...1))))x the average listener"
                                       : "about the average listener")
        }
        if let listeners = row.listeners { parts.append("\(listeners.formatted()) listeners") }
        return parts.joined(separator: " · ")
    }

    private func topPercent(_ value: Double) -> String {
        if value < 0.1 { return "0.1%" }
        if value < 1 { return "\(value.formatted(.number.precision(.fractionLength(1))))%" }
        if value < 10 { return "\(Int(value.rounded(.up)))%" }
        return "\(Int(value.rounded()))%"
    }

    // MARK: - Your data

    @ViewBuilder
    private var dataSection: some View {
        Section {
            if !history.plays.isEmpty {
                ShareLink(item: log.csv) {
                    Label("Export History", systemImage: "square.and.arrow.up")
                }
            }
            Button {
                isPickingImport = true
            } label: {
                Label(isImporting ? "Importing…" : "Import from Spotify, YouTube or Apple Music", systemImage: "square.and.arrow.down")
            }
            .disabled(isImporting)
        } header: {
            Text("Your Data")
        } footer: {
            Text(importReport ?? "Export is every play, one row each. Import takes Spotify's extended streaming history, a Google Takeout of YouTube and YouTube Music history (from the channel you listened on), or Apple's data export (Apple Media Services). The zip as it downloads is fine, and importing one again adds nothing twice.")
        }
        .fileImporter(isPresented: $isPickingImport, allowedContentTypes: [.zip, .json, .html, .commaSeparatedText, .data],
                      allowsMultipleSelection: true) { result in
            guard case let .success(files) = result, !files.isEmpty else { return }
            Task { await importHistory(files) }
        }
    }

    /// Each picked file to the service, which reads it into the shared play log; then a sync, so
    /// its plays are here at once rather than at the next one. Copied out first: a file from
    /// Files or iCloud is only readable while its security scope is open.
    private func importHistory(_ files: [URL]) async {
        isImporting = true
        defer { isImporting = false }
        let client = SonicClient(configuration: appState.sonic.configuration)
        var lines: [String] = []
        for file in files {
            let copy = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + "-" + file.lastPathComponent)
            defer { try? FileManager.default.removeItem(at: copy) }
            do {
                let scoped = file.startAccessingSecurityScopedResource()
                let copied = Result { try FileManager.default.copyItem(at: file, to: copy) }
                if scoped { file.stopAccessingSecurityScopedResource() }
                try copied.get()
                let result = try await client.importHistory(file: copy)
                let name = ["apple": "Apple Music", "spotify": "Spotify"][result.source] ?? "YouTube"
                let years = [result.first, result.last].compactMap { $0 }
                    .map { Calendar.current.component(.year, from: Date(timeIntervalSince1970: $0)) }
                let span = years.count == 2 ? (years[0] == years[1] ? " from \(years[0])" : " from \(years[0]) to \(years[1])") : ""
                lines.append("\(name): \(result.plays.formatted()) plays\(span), \(result.matched.formatted()) in your library, \(result.added.formatted()) new.")
                await Diagnostics.shared.record(
                    "history", "imported \(file.lastPathComponent): \(result.source), \(result.plays) plays\(span), \(result.matched) in the library, \(result.added) new"
                )
            } catch {
                let said: String
                if case let SonicError.refused(message) = error { said = message } else { said = error.localizedDescription }
                lines.append("\(file.lastPathComponent): \(said)")
                await Diagnostics.shared.record("history", "import of \(file.lastPathComponent) failed: \(Diagnostics.describe(error))")
            }
        }
        importReport = lines.joined(separator: "\n")
        await appState.taste.sync()
    }

    /// The play log's figures for this redraw, worked out only when the log has changed.
    private var log: HistoryFigures.Log { figures.log(of: history) }
    private var current: HistoryFigures.Windowed { figures.windowed(.all, of: history) }

    /// The server's count when it answered, which is the whole log; the copy here otherwise. The
    /// two agree once the copy has read the log (TasteSync checks), so this is the same number
    /// either way, only sooner.
    private var totalSeconds: Int { max(server?.seconds ?? 0, current.seconds) }
    private var totalPlays: Int { max(server?.plays ?? 0, current.count) }
    private var totalMinutes: Int { totalSeconds / 60 }
    private var firstPlay: Date? {
        [server?.first.map(Date.init(timeIntervalSince1970:)), history.plays.first?.at].compactMap { $0 }.min()
    }

    private var hoursAndDays: String {
        let hours = totalSeconds / 3_600
        let days = Double(totalSeconds) / 86_400
        return "\(hours.formatted()) hours, or \(days.formatted(.number.precision(.fractionLength(1)))) days of music"
    }

    private func figure(_ value: String, _ label: String) -> some View {
        VStack(spacing: 2) {
            Text(value)
                .font(.title3.weight(.semibold).monospacedDigit())
                .foregroundStyle(Color.appTint)
            Text(label)
                .font(.caption2)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
    }

    // MARK: - Shape of listening

    private var shapeSection: some View {
        Section("When You Listen") {
            HourChart(values: current.byHour)
                .frame(height: 90)
                .listRowInsets(EdgeInsets(top: 12, leading: 16, bottom: 4, trailing: 16))

            WeekdayChart(values: current.byWeekday)
                .frame(height: 70)
                .listRowInsets(EdgeInsets(top: 4, leading: 16, bottom: 4, trailing: 16))

            MonthChart(months: log.byMonth)
                .frame(height: 70)
                .listRowInsets(EdgeInsets(top: 4, leading: 16, bottom: 12, trailing: 16))
        }
    }

    // MARK: - Every day

    /// The whole log as a calendar: a row a year, a square a day, shaded by how long it was
    /// listened to. A year with nothing in it is a row of empty squares, so a gap shows.
    @ViewBuilder
    private var calendarSection: some View {
        if !log.calendars.isEmpty {
            Section {
                ForEach(log.calendars, id: \.year) { year in
                    YearGrid(year: year) { day in openedDay = day }
                        .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
                }
            } header: {
                Text("Every Day")
            } footer: {
                Text("Each square is a day, darker the longer you listened: half an hour, an hour, two hours. The newest weeks are at the right. Tap a day to see what you played.")
            }
        }
    }

    // MARK: - Most skipped

    @ViewBuilder
    private var skippedSection: some View {
        if !skipped.isEmpty {
            Section {
                ForEach(Array(skipped.enumerated()), id: \.element.id) { index, song in
                    HStack(spacing: Metrics.itemSpacing) {
                        Text("\(index + 1)")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(.tertiary)
                            .frame(width: 20, alignment: .trailing)

                        VStack(alignment: .leading, spacing: 1) {
                            Text(song.title).lineLimit(1)
                            Text(song.artist)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }

                        Spacer(minLength: 8)

                        VStack(alignment: .trailing, spacing: 1) {
                            Text("\(song.skips) skipped")
                                .font(.footnote.monospacedDigit())
                                .foregroundStyle(Color.appTint)
                            Text("\(song.plays) plays")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            } header: {
                Text("Most Skipped")
            } footer: {
                Text("Skipped by hand early in a song, from every device that shares the log. A song's plays are counted beside its skips.")
            }
        }
    }

    // MARK: - Tops

    /// Charts has the songs, albums and artists; genres only here.
    @ViewBuilder
    private var genreSection: some View {
        rankSection("Top Genres", current.genres)
    }

    @ViewBuilder
    private func rankSection(_ title: String, _ entries: [ListeningHistory.Ranked]) -> some View {
        if !entries.isEmpty {
            Section(title) {
                ForEach(Array(entries.enumerated()), id: \.element.id) { index, entry in
                    HStack(spacing: Metrics.itemSpacing) {
                        Text("\(index + 1)")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(.tertiary)
                            .frame(width: 20, alignment: .trailing)

                        VStack(alignment: .leading, spacing: 1) {
                            Text(entry.name).lineLimit(1)
                            if let subtitle = entry.subtitle {
                                Text(subtitle)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }

                        Spacer(minLength: 8)

                        Text("\(entry.count)")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(Color.appTint)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    // MARK: - Elsewhere

    @ViewBuilder
    private var nowPlayingSection: some View {
        if !nowPlaying.isEmpty {
            Section {
                ForEach(nowPlaying) { entry in
                    HStack(spacing: Metrics.itemSpacing) {
                        ArtworkImage(
                            id: entry.coverArt,
                            size: .thumb,
                            cornerRadius: Metrics.radiusThumb
                        )
                        .frame(width: Metrics.thumbSmall, height: Metrics.thumbSmall)

                        VStack(alignment: .leading, spacing: 1) {
                            Text(entry.title ?? "Unknown").lineLimit(1)
                            Text([entry.artist, entry.playerName]
                                .compactMap { $0 }
                                .joined(separator: " · "))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                    }
                }
            } header: {
                Text("Playing Now")
            } footer: {
                Text("Anything your account is playing, on any device.")
            }
        }
    }

    // MARK: - Library and storage

    @ViewBuilder
    private var librarySection: some View {
        if scan?.count != nil || starred != nil || scan?.lastScanAt != nil {
        Section {
            if let count = scan?.count {
                LabeledContent("Tracks", value: "\(count)")
            }
            if let starred {
                LabeledContent("Favourite songs", value: "\(starred.songs.count)")
                LabeledContent("Favourite albums", value: "\(starred.albums.count)")
            }
            if let last = scan?.lastScanAt {
                LabeledContent(
                    "Last scan",
                    value: last.formatted(date: .abbreviated, time: .shortened)
                )
            }
        } header: {
            Text("Library")
        }
        }
    }

    private func load() async {
        async let status = try? appState.client.scanStatus()
        async let stars = try? appState.client.starred()
        async let playing = try? appState.client.nowPlaying()
        async let counted = try? SonicClient(configuration: appState.sonic.configuration)
            .serverPlaysSummary(user: appState.credentials?.username ?? "")

        scan = await status
        starred = await stars
        nowPlaying = await playing ?? []
        if let counted = await counted { server = counted }
        let here = history.plays
        await Diagnostics.shared.record(
            "stats",
            "shown: \(totalPlays) plays, \(totalMinutes) min (server \(server.map { "\($0.plays) plays, \($0.seconds / 60) min" } ?? "unknown"); "
                + "here \(here.count) plays, \(current.seconds / 60) min, \(here.reduce(0) { $0 + ($1.duration > 0 ? 0 : 1) }) with no length)"
        )
    }
}

/// What the screen works out from the play log, kept from one redraw to the next.
///
/// Every figure walks the whole log, up to 20,000 plays, several with calendar arithmetic,
/// and the export formats a date for every play. All of it ran in the body: once for each
/// server answer arriving as the screen opened, and again for every download that finished
/// while it was open. None of it changes until the log does, or the day.
@MainActor
private final class HistoryFigures {
    struct Log {
        let streak: Int
        let byMonth: [(date: Date, count: Int)]
        let csv: String
        /// Every year of the log, empty ones included, and each year's grid of days.
        let years: [ListeningYear]
        let calendars: [ListeningCalendar.Year]
    }

    struct Windowed {
        let count: Int
        let seconds: Int
        let byHour: [Int]
        let byWeekday: [Int]
        let artists: [ListeningHistory.Ranked]
        let albums: [ListeningHistory.Ranked]
        let songs: [ListeningHistory.Ranked]
        let genres: [ListeningHistory.Ranked]
    }

    /// What the figures were worked out from: the log's length and its two ends, and the
    /// day, which moves the windows and the streak.
    private struct Key: Equatable {
        let count: Int
        let first: UUID?
        let last: UUID?
        let day: Date
    }

    private var key: Key?
    private var madeLog: Log?
    private var madeWindows: [ListeningHistory.Window: Windowed] = [:]

    func log(of history: ListeningHistory) -> Log {
        refresh(history)
        if let madeLog { return madeLog }
        let years = history.years()
        let seconds = history.secondsByDay()
        let made = Log(
            streak: history.streak, byMonth: history.playsByMonth(), csv: Self.csv(history.plays),
            years: years, calendars: years.compactMap { ListeningCalendar.year($0.year, seconds: seconds) }
        )
        madeLog = made
        return made
    }

    func windowed(_ window: ListeningHistory.Window, of history: ListeningHistory) -> Windowed {
        refresh(history)
        if let known = madeWindows[window] { return known }
        let made = Windowed(
            count: history.plays(in: window).count,
            seconds: history.totalSeconds(in: window),
            byHour: history.playsByHour(in: window),
            byWeekday: history.playsByWeekday(in: window),
            artists: history.topArtists(in: window),
            albums: history.topAlbums(in: window),
            songs: history.topSongs(in: window),
            genres: history.topGenres(in: window)
        )
        madeWindows[window] = made
        return made
    }

    /// Reading the log here is also what has the screen redraw when it changes.
    private func refresh(_ history: ListeningHistory) {
        let plays = history.plays
        let now = Key(
            count: plays.count, first: plays.first?.id, last: plays.last?.id,
            day: Calendar.current.startOfDay(for: .now)
        )
        guard now != key else { return }
        key = now
        madeLog = nil
        madeWindows = [:]
    }

    /// One row per play, so a spreadsheet can do whatever this screen does not.
    private static func csv(_ plays: [ListeningHistory.Play]) -> String {
        let formatter = ISO8601DateFormatter()
        func escaped(_ field: String) -> String {
            "\"" + field.replacingOccurrences(of: "\"", with: "\"\"") + "\""
        }
        let header = "played_at,title,artist,album,genre,seconds"
        let rows = plays.map { play in
            [
                formatter.string(from: play.at),
                escaped(play.title),
                escaped(play.artist),
                escaped(play.album),
                escaped(play.genre ?? ""),
                String(play.duration),
            ].joined(separator: ",")
        }
        return ([header] + rows).joined(separator: "\n")
    }
}

/// Its own view, because it reads the downloads catalog: in the screen's body, every
/// track a download finished redrew all of Stats, and the artwork figure is a listing of
/// a directory.
private struct StorageSection: View {
    @Environment(DownloadCenter.self) private var downloads

    var body: some View {
        Section("On This Phone") {
            LabeledContent("Downloaded", value: "\(downloads.catalog.entries.count) tracks")
            LabeledContent("Audio", value: downloads.catalog.totalBytes.asFileSize)
            LabeledContent("Artwork", value: ArtworkStore.diskUsage().asFileSize)
        }
    }
}

/// Plays by day of the week, Sunday first, with the day's first letter under each bar.
private struct WeekdayChart: View {
    let values: [Int]

    var body: some View {
        let peak = max(values.max() ?? 1, 1)
        let calendar = Calendar.current

        HStack(alignment: .bottom, spacing: 8) {
            ForEach(Array(values.enumerated()), id: \.offset) { day, value in
                VStack(spacing: 4) {
                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                        .fill(value == 0 ? Color.secondary.opacity(0.15) : Color.appTint)
                        .frame(height: max(2, CGFloat(value) / CGFloat(peak) * 50))
                    Text(calendar.veryShortWeekdaySymbols[day])
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
                .frame(maxWidth: .infinity)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("\(calendar.weekdaySymbols[day]): \(value) plays")
            }
        }
    }
}

/// One year of the calendar: a square a day, a column a week, shaded by the time listened.
/// It opens on its newest weeks, at the right.
private struct YearGrid: View {
    let year: ListeningCalendar.Year
    /// A day tapped, by where it starts.
    var onTap: (Date) -> Void = { _ in }

    private let side: CGFloat = 11
    private let gap: CGFloat = 2

    var body: some View {
        let step = side + gap
        HStack(alignment: .center, spacing: 8) {
            Text(String(year.year))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 36, alignment: .leading)

            ScrollView(.horizontal, showsIndicators: false) {
                Canvas { context, _ in
                    for cell in year.cells {
                        let rect = CGRect(x: CGFloat(cell.column) * step, y: CGFloat(cell.row) * step, width: side, height: side)
                        context.fill(Path(roundedRect: rect, cornerRadius: 2.5), with: .color(Self.fill(cell.shade)))
                    }
                }
                .frame(width: CGFloat(year.columns) * step, height: 7 * step)
                .contentShape(Rectangle())
                .onTapGesture(coordinateSpace: .local) { point in
                    let column = Int(point.x / step), row = Int(point.y / step)
                    if let cell = year.cells.first(where: { $0.column == column && $0.row == row }) {
                        onTap(cell.date)
                    }
                }
            }
            .defaultScrollAnchor(.trailing)
            .frame(height: 7 * step)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(year.year): \(year.cells.filter { $0.seconds > 0 }.count) days with music")
    }

    private static func fill(_ shade: Int) -> Color {
        guard shade > 0 else { return Color.secondary.opacity(0.15) }
        return Color.appTint.opacity([0.35, 0.6, 0.8, 1][shade - 1])
    }
}

/// Plays by hour of day. A bar chart rather than Swift Charts: this is one axis of
/// twenty-four integers, and the framework dependency buys nothing at that size.
private struct HourChart: View {
    let values: [Int]

    var body: some View {
        let peak = max(values.max() ?? 1, 1)

        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(values.enumerated()), id: \.offset) { hour, value in
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(value == 0 ? Color.secondary.opacity(0.15) : Color.appTint)
                        .frame(height: max(2, CGFloat(value) / CGFloat(peak) * 60))
                        .accessibilityLabel("\(hour):00, \(value) plays")
                }
            }

            HStack {
                Text("12a").font(.caption2).foregroundStyle(.tertiary)
                Spacer()
                Text("12p").font(.caption2).foregroundStyle(.tertiary)
                Spacer()
                Text("11p").font(.caption2).foregroundStyle(.tertiary)
            }
        }
    }
}

/// The last 30 days.
/// Plays per month, from the first in the log to this one: all time, like the rest.
private struct MonthChart: View {
    let months: [(date: Date, count: Int)]

    var body: some View {
        let peak = max(months.map(\.count).max() ?? 1, 1)

        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .bottom, spacing: 2) {
                ForEach(Array(months.enumerated()), id: \.offset) { _, month in
                    RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                        .fill(month.count == 0 ? Color.secondary.opacity(0.15) : Color.appTint.opacity(0.8))
                        .frame(height: max(2, CGFloat(month.count) / CGFloat(peak) * 44))
                        .accessibilityLabel("\(month.date.formatted(.dateTime.month(.wide).year())): \(month.count) plays")
                }
            }
            if let first = months.first?.date {
                Text("By month, since \(first.formatted(.dateTime.month(.abbreviated).year()))")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
            }
        }
    }
}
