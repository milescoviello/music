import CGtk
import Foundation

/// Rediscover: forgotten favourites, never-played tracks, a year and a month ago.
@MainActor
enum RediscoverPage {
    static func make(_ env: Env) -> NavigationPage {
        let app = env.app
        let model = RediscoverModel()
        let body = Box.vertical(spacing: 24)
        body.keep(model)
        let rebuild = Observer {
            _ = model.isLoading
            _ = model.neverPlayed
            _ = model.yearAgo
            _ = model.monthAgo
            let forgotten = model.forgotten
            _ = forgotten
            // Each play: a favourite played drops out of Forgotten Favourites.
            _ = app.history.plays.count
            fill(body, model: model, env: env)
        }
        body.keep(rebuild)
        body.observe {
            let scope = app.scope.scope
            _ = app.scope.generation
            Task { await model.load(appState: app, scope: scope) }
        }
        return Page.make("Rediscover", content: body.margin(horizontal: 12, vertical: 24)) { bar in
            bar.end(Button(icon: "view-refresh-symbolic", "flat") { Task { await model.load(appState: app, scope: app.scope.scope) } }.tooltip("Refresh"))
        }
    }

    private static func fill(_ body: Box, model: RediscoverModel, env: Env) {
        let app = env.app
        body.removeAll()
        if model.isEmpty {
            if model.isLoading {
                body.append(Spinner().size(32).halign(GTK_ALIGN_CENTER).margin(48))
            } else {
                body.append(StatusPage(icon: "document-open-recent-symbolic", title: "Nothing to Rediscover", description: "Star a few tracks, and this fills in as your library ages."))
            }
            return
        }
        let forgotten = model.forgotten.remaining(after: app.history)
        if !forgotten.isEmpty {
            let lastPlayed: (Song) -> String? = { model.lastPlayedText(for: $0) }
            let list = SongList.make(env, forgotten, source: "Forgotten Favourites", trailing: lastPlayed)
            body.append(section("Forgotten Favourites", footer: "Starred, and least recently played. A favourite you have never played at all comes first.", list))
        }
        if !model.neverPlayed.isEmpty {
            let list = SongList.make(env, model.neverPlayed, source: "Never Played")
            let reroll = Button("Show Me Another Handful", icon: "view-refresh-symbolic", "flat") {
                Task { await model.reroll(appState: app, scope: app.scope.scope) }
            }
            reroll.halign(GTK_ALIGN_START)
            let box = Box.vertical(spacing: 6)
            box.append(list)
            box.append(reroll)
            body.append(section("Never Played", footer: "Most of a library has never been played once.", box))
        }
        if !model.yearAgo.isEmpty {
            body.append(section("A Year Ago Today", footer: nil, SongList.make(env, model.yearAgo, source: "A Year Ago Today")))
        }
        if !model.monthAgo.isEmpty {
            body.append(section("A Month Ago", footer: nil, SongList.make(env, model.monthAgo, source: "A Month Ago")))
        }
    }

    static func section(_ title: String, footer: String?, _ content: Widget) -> Widget {
        let box = Box.vertical(spacing: 8) {
            Label(title, "shelf-title")
            content
        }
        if let footer { box.append(Label(footer, "caption", "dim").wrap()) }
        return box
    }
}

/// Trip Mode: how long, at what quality, and the plan that packs it — the phone's model.
@MainActor
enum TripModePage {
    static func make(_ env: Env) -> NavigationPage {
        let app = env.app
        let model = TripModeModel()
        let days = SpinRow("Days", min: 1, max: 21, step: 1, value: Double(model.days)) { value in
            model.days = Int(value)
            model.replan(downloads: app.downloads)
        }
        let hours = SpinRow("Hours a day", min: 1, max: 12, step: 1, value: Double(model.hoursPerDay)) { value in
            model.hoursPerDay = Int(value)
            model.replan(downloads: app.downloads)
        }
        let needed = ActionRow("Music needed")
        let neededValue = Label("", "dim")
        needed.suffix(neededValue)
        let qualities = DownloadQuality.allCases
        let quality = ComboRow("Quality", options: qualities.map(\.label), selected: qualities.firstIndex(of: model.quality) ?? 0) { index in
            guard qualities.indices.contains(index) else { return }
            model.quality = qualities[index]
            model.replan(downloads: app.downloads)
        }
        let qualityDetail = Label("", "caption", "dim").wrap()

        let plan = PreferencesGroup("The Plan", description: "Built from your favourites, today's mixes and what you play most — whole albums where it can, and never the same recording twice.")
        func figure(_ title: String) -> (ActionRow, Label) {
            let row = ActionRow(title)
            let value = Label("", "dim")
            row.suffix(value)
            plan.add(row)
            return (row, value)
        }
        let songs = figure("Songs").1
        let time = figure("Playing time").1
        let already = figure("Already downloaded").1
        let toDownload = figure("To download").1
        let free = figure("Free space").1
        let warning = Label("Some of it was left out — there isn't room at this quality.", "caption", "warning").wrap()
        let pack = Button("Download", icon: "folder-download-symbolic", "suggested-action", "pill") { model.pack(appState: app) }
        let packing = PreferencesGroup("What Gets Packed")

        let body = Box.vertical(spacing: 24) {
            PreferencesGroup("How Long") {
                days
                hours
                needed
            }
            PreferencesGroup("Quality", description: "Original is what this app normally downloads. The other three are transcoded by the server on the way out, which is the only way a long trip fits.") {
                quality
            }
            qualityDetail
            plan
            warning
            pack.halign(GTK_ALIGN_START)
            packing
        }.margin(horizontal: 12, vertical: 24)
        body.keep(model)

        body.observe {
            neededValue.text = model.targetText
            qualityDetail.text = model.quality.detail
            let current = model.plan
            songs.text = "\(current.songCount)"
            time.text = current.seconds.asLongDuration
            already.text = "\(current.alreadyCount) songs"
            toDownload.text = current.bytesToDownload.asFileSize
            free.text = model.freeBytes.asFileSize
            warning.isVisible = current.isSpaceLimited
            pack.label = current.toDownload.isEmpty ? "Already Packed" : "Download \(current.toDownload.count) Songs"
            pack.isSensitive = !current.toDownload.isEmpty
        }
        let packingRows = Box.vertical(spacing: 0)
        packing.add(packingRows)
        packing.observe {
            let groups = model.plan.groups
            packingRows.removeAll()
            packing.isVisible = !groups.isEmpty
            for group in groups {
                packingRows.append(ActionRow(group.name, subtitle: "\(group.songs.count) songs\(group.subtitle.map { " · \($0)" } ?? "")"))
            }
        }
        body.observe {
            _ = app.downloads.catalog.entries.count
            model.replan(downloads: app.downloads)
        }
        Task { await model.load(appState: app, scope: app.scope.scope) }
        return Page.make("Trip Mode", content: body)
    }
}

/// Stats, all time: plays, hours, streaks, when you listen and the top lists from the play
/// log -- the server's own, every play any player logged, with what this app and the other
/// devices recorded -- and what the server knows across every device.
@MainActor
enum StatsPage {
    static func make(_ env: Env) -> NavigationPage {
        let app = env.app
        let history = app.history
        // All time, always: no window to pick.
        let window = ListeningHistory.Window.all
        let local = Box.vertical(spacing: 24)
        let libraryInsights = Box.vertical(spacing: 24)
        var libraryGeneration = 0

        func fillLibraryInsights() {
            libraryGeneration += 1
            let mine = libraryGeneration
            let plays = history.plays
            let alive = libraryInsights.liveness
            Task { @MainActor in
                await app.libraryIndex.ensureLoaded(scope: app.scope.scope)
                let albums = app.libraryIndex.albums
                guard alive.isAlive, mine == libraryGeneration, !albums.isEmpty else { return }
                let made = await Task.detached(priority: .utility) { LibraryInsights.of(plays, albums: albums) }.value
                guard alive.isAlive, mine == libraryGeneration else { return }
                libraryInsights.removeAll()
                for section in StatsInsightSections.library(env, made) { libraryInsights.append(section) }
            }
        }

        func fill() {
            local.removeAll()
            fillLibraryInsights()
            let plays = history.plays(in: window)
            let seconds = history.totalSeconds(in: window)
            let hours = seconds < 3_600 ? "\(seconds / 60)m"
                : (Double(seconds) / 3_600 < 10 ? String(format: "%.1fh", Double(seconds) / 3_600) : "\(seconds / 3_600)h")
            let figures = Box.horizontal(spacing: 0) {
                figure("\(plays.count)", "plays")
                figure(hours, "listened")
                figure("\(history.streak)", "day streak")
                figure("\(app.skips.count(in: window))", "skipped")
            }.homogeneous()
            let since = history.plays.first.map { " since \($0.at.formatted(.dateTime.month(.wide).year()))" } ?? ""
            local.append(RediscoverPage.section("Your Listening, All Time",
                footer: history.plays.isEmpty ? "Nothing yet. The server's play log comes in when the app next reaches it." : "Every play your server has logged\(since), from any player, with what this app recorded here and on your other devices.",
                figures))

            // Lately, and the years side by side, worked out together.
            let insights = StatsInsights.of(history.plays)
            for section in StatsInsightSections.recent(env, insights) { local.append(section) }

            let byHour = history.playsByHour(in: window)
            let byWeekday = history.playsByWeekday(in: window)
            let byMonth = history.playsByMonth()
            local.append(RediscoverPage.section("When You Listen", footer: nil, Box.vertical(spacing: 12) {
                bars(byHour.map(Double.init), height: 70, labels: ["12a", "12p", "11p"])
                bars(byWeekday.map(Double.init), height: 50, labels: Calendar.current.veryShortWeekdaySymbols, centered: true)
                bars(byMonth.map { Double($0.count) }, height: 50,
                     labels: byMonth.first.map { ["By month, since \($0.date.formatted(.dateTime.month(.abbreviated).year()))"] } ?? [])
            }))

            // Every day, and the years: the whole log, a square a day and a row a year.
            let daySeconds = history.secondsByDay()
            let years = history.years()
            let calendars = years.compactMap { ListeningCalendar.year($0.year, seconds: daySeconds) }
            if !calendars.isEmpty {
                let grids = calendars.map { yearGrid($0) { day in env.open(.listeningDay(day)) } }
                local.append(RediscoverPage.section("Every Day", footer: "Each square is a day, darker the longer you listened: half an hour, an hour, two hours. The newest weeks are at the right. Click a day to see what you played.",
                    Box.vertical(spacing: 8) { grids }))
            }
            // Each year's top artists and songs, in place of a list of years.
            if let thenAndNow = StatsInsightSections.thenAndNow(env, insights.eras) { local.append(thenAndNow) }
            // Charts, below, has the songs, albums and artists; genres only here.
            for (title, entries) in [
                ("Top Genres", history.topGenres(in: window)),
            ] where !entries.isEmpty {
                let group = PreferencesGroup(title)
                for (index, entry) in entries.enumerated() {
                    let row = ActionRow(entry.name, subtitle: entry.subtitle)
                    row.prefix(Label("\(index + 1)", "song-number"))
                    row.suffix(Label("\(entry.count)", "accent"))
                    group.add(row)
                }
                local.append(group)
            }
            let skipped = SkipStats.mostSkipped(app.skips.skips, plays: history.plays)
            if !skipped.isEmpty {
                let group = PreferencesGroup("Most Skipped", description: "Skipped by hand early in a song, from every device that shares the log. A song's plays are counted beside its skips.")
                for (index, song) in skipped.enumerated() {
                    let row = ActionRow(song.title, subtitle: song.artist)
                    row.prefix(Label("\(index + 1)", "song-number"))
                    row.suffix(Label("\(song.skips) skipped · \(song.plays) plays", "accent"))
                    group.add(row)
                }
                local.append(group)
            }
            let numbers = ListeningNumbers.of(history.plays)
            if numbers.plays > 0 {
                let group = PreferencesGroup("In Numbers")
                func row(_ title: String, _ value: String, _ detail: String? = nil) {
                    let line = ActionRow(title, subtitle: detail)
                    line.suffix(Label(value, "accent"))
                    group.add(line)
                }
                func percent(_ share: Double) -> String {
                    share > 0 && share < 0.01 ? "<1%" : "\(Int((share * 100).rounded()))%"
                }
                row("Days with music", percent(numbers.listenedShare), "\(numbers.daysListened) of \(numbers.days)")
                row("A day on average", "\(numbers.minutesPerDay) min")
                row("Longest streak", "\(numbers.longestStreak) days")
                if let day = numbers.biggestDay {
                    row("Your biggest day", "\(day.seconds / 3_600) h \(day.seconds % 3_600 / 60) min",
                        day.date.formatted(.dateTime.month(.abbreviated).day().year()))
                }
                if let weekday = numbers.favouriteWeekday {
                    row("Your day of the week", Calendar.current.weekdaySymbols[weekday - 1], "\(percent(numbers.weekdayShare)) of plays")
                }
                row("After 10 PM", percent(numbers.nightShare))
                row("Different songs", "\(numbers.songs)", "\(numbers.artists) artists, \(numbers.albums) albums")
                if let top = numbers.topArtist { row("Your top artist", percent(numbers.topArtistShare), top) }
                row("From your top 10 artists", percent(numbers.topTenShare))
                row("On repeat", percent(numbers.repeatShare), "songs played 10 or more times")
                local.append(group)
            }
            if !history.plays.isEmpty {
                local.append(PreferencesGroup(description: "Every play, one row each.") {
                    ButtonRow("Export History…", icon: "document-save-symbolic") {
                        FilePicker.save(Data(csv(history.plays).utf8), suggestedName: "listening-history.csv", title: "Export Listening History")
                    }
                })
            }
        }

        let server = Box.vertical(spacing: 24)
        let year = Calendar.current.component(.year, from: .now)
        let recap = PreferencesGroup(description: "Your year so far: top songs, artists and albums, and how you listened.") {
            ButtonRow("Your \(year) in Music", icon: "starred-symbolic", suggested: true) { env.open(.recap) }
        }
        let body = Box.vertical(spacing: 24) {
            recap
            local
            // The decades and the library explored, once the library's album list is in. Beside
            // `local`, not in it: `fill` empties that, and a box taken out of the tree is gone.
            libraryInsights
            ChartsPage.section(env)
            server
        }.margin(horizontal: 12, vertical: 24)
        let alive = body.liveness
        Task { @MainActor in
            await history.loaded()
            guard alive.isAlive else { return }
            fill()
            async let status = try? app.client.scanStatus()
            async let stars = try? app.client.starred()
            async let frequent = try? app.client.mostPlayedAlbums(size: 10)
            async let playing = try? app.client.nowPlaying()
            async let recent = try? app.native.recentlyPlayed(limit: 25)
            async let top = try? app.native.mostPlayedRecordings(limit: 25)
            let (scan, starred, mostPlayed, nowPlaying, recentTracks, topTracks) = await (status, stars, frequent ?? [], playing ?? [], recent ?? [], top ?? [])
            guard alive.isAlive else { return }
            if !topTracks.isEmpty {
                let group = PreferencesGroup("Most Played Tracks", description: "Every device, all time.")
                for (index, song) in topTracks.prefix(10).enumerated() {
                    let row = ActionRow(song.title, subtitle: song.artist)
                    row.prefix(Label("\(index + 1)", "song-number"))
                    row.suffix(Label("\(song.playCount ?? 0)", "dim"))
                    group.add(row)
                }
                server.append(group)
            }
            if !recentTracks.isEmpty {
                let group = PreferencesGroup("Recently Played", description: "From Navidrome — so a track played on another device shows here too.")
                let formatter = RelativeDateTimeFormatter()
                formatter.unitsStyle = .abbreviated
                for song in recentTracks.prefix(15) {
                    let row = ActionRow(song.title, subtitle: song.artist)
                    row.suffix(Label(song.playDate.map { formatter.localizedString(for: $0, relativeTo: .now) } ?? "", "dim"))
                    group.add(row)
                }
                server.append(group)
            }
            if !nowPlaying.isEmpty {
                let group = PreferencesGroup("Playing Now", description: "Anything your account is playing, on any device.")
                for entry in nowPlaying {
                    let artwork = ArtworkView(app, size: .thumb, side: 40, shape: .thumb)
                    artwork.show(entry.coverArt, fallback: entry.title)
                    let row = ActionRow(entry.title ?? "Unknown", subtitle: [entry.artist, entry.playerName].compactMap { $0 }.joined(separator: " · "))
                    row.prefix(artwork.root)
                    group.add(row)
                }
                server.append(group)
            }
            let library = PreferencesGroup("Library", description: "From the server, so this counts every play however you made it.")
            @MainActor func value(_ title: String, _ text: String) {
                library.add(ActionRow(title).suffix(Label(text, "dim")))
            }
            if let count = scan?.count { value("Tracks", "\(count)") }
            if let starred {
                value("Favourite songs", "\(starred.songs.count)")
                value("Favourite albums", "\(starred.albums.count)")
            }
            if let last = scan?.lastScanAt { value("Last scan", last.formatted(date: .abbreviated, time: .shortened)) }
            server.append(library)
            if !mostPlayed.isEmpty {
                server.append(Shelf.make("Most Played, All Time", cards: mostPlayed.map { Cards.album(env, $0) }))
            }
            let storage = PreferencesGroup("On This Computer")
            storage.add(ActionRow("Downloaded").suffix(Label("\(app.downloads.catalog.entries.count) tracks", "dim")))
            storage.add(ActionRow("Audio").suffix(Label(app.downloads.catalog.totalBytes.asFileSize, "dim")))
            storage.add(ActionRow("Artwork").suffix(Label(ArtworkStore.diskUsage().asFileSize, "dim")))
            server.append(storage)
        }
        return Page.make("Stats", content: body)
    }

    /// One year of the calendar as a grid, laid out by `ListeningCalendar` as the phone lays
    /// it out. The grid scrolls sideways when the year is wider than the page.
    static func yearGrid(_ year: ListeningCalendar.Year, onTap: (@MainActor (Date) -> Void)? = nil) -> Widget {
        let side = 11.0, step = 13.0
        let grid = DrawingArea(width: Int32(Double(year.columns) * step), height: Int32(7 * step)) { cairo, _, _ in
            for cell in year.cells {
                if cell.shade == 0 {
                    cairo.color(red: 0.5, green: 0.5, blue: 0.5, alpha: 0.15)
                } else {
                    cairo.color(Style.tint, alpha: [0.35, 0.6, 0.8, 1][cell.shade - 1])
                }
                cairo.roundedRectangle(Double(cell.column) * step, Double(cell.row) * step, side, side, radius: 2.5)
                cairo.fill()
            }
        }
        if let onTap {
            let click = gtk_gesture_click_new()!
            gtk_gesture_single_set_button(click.cast(), 1)
            Signal.connect(click, "released", press: { _, x, y in
                let column = Int(x / step), row = Int(y / step)
                if let cell = year.cells.first(where: { $0.column == column && $0.row == row }) { onTap(cell.date) }
            })
            gtk_widget_add_controller(grid.widget, click.cast())
            grid.tooltip("Click a day to see what you played")
        }
        let scroller = ScrolledWindow(grid, horizontal: GTK_POLICY_AUTOMATIC, vertical: GTK_POLICY_NEVER)
        return Box.horizontal(spacing: 8) {
            Label(String(year.year), "caption", "dim").widthChars(4).xalign(0).valign(GTK_ALIGN_CENTER)
            scroller.hexpand()
        }
    }

    private static func figure(_ value: String, _ label: String) -> Widget {
        Box.vertical(spacing: 2) {
            Label(value, "title-2", "accent", "numeric").xalign(0.5)
            Label(label, "caption", "dim").xalign(0.5)
        }
    }

    /// A row of bars, tallest at `height`, with a few labels underneath. `centered` puts each
    /// label under the middle of its bar's slot, for a bar per day of the week; otherwise the
    /// labels sit at the ends and spread between.
    static func bars(_ values: [Double], height: Int32, labels: [String], centered: Bool = false) -> Widget {
        let peak = max(values.max() ?? 1, 1)
        let chart = DrawingArea(height: height) { cairo, width, chartHeight in
            guard !values.isEmpty else { return }
            let slot = width / Double(values.count)
            for (index, value) in values.enumerated() {
                let barHeight = max(2, value / peak * chartHeight)
                cairo.color(Style.tint, alpha: value == 0 ? 0.15 : 0.9)
                cairo.roundedRectangle(Double(index) * slot + 1, chartHeight - barHeight, max(1, slot - 2), barHeight, radius: 1.5)
                cairo.fill()
            }
        }
        chart.hexpand()
        let legend = Box.horizontal()
        for (index, label) in labels.enumerated() {
            let text = Label(label, "caption", "dimmer")
            if centered {
                legend.append(text.hexpand().xalign(0.5))
            } else {
                if index > 0 { legend.append(Spacer()) }
                legend.append(text)
            }
        }
        return Box.vertical(spacing: 4) {
            chart
            legend
        }
    }

    private static func csv(_ plays: [ListeningHistory.Play]) -> String {
        let formatter = ISO8601DateFormatter()
        func escaped(_ field: String) -> String { "\"" + field.replacingOccurrences(of: "\"", with: "\"\"") + "\"" }
        let rows = plays.map { play in
            [formatter.string(from: play.at), escaped(play.title), escaped(play.artist), escaped(play.album), escaped(play.genre ?? ""), String(play.duration)].joined(separator: ",")
        }
        return (["played_at,title,artist,album,genre,seconds"] + rows).joined(separator: "\n")
    }
}

/// Charts from the play history: tracks, albums and artists for a week, month, season,
/// year, decade or all time, stepping back through past periods. A section of Stats, not a
/// page of its own (one place for both, as on the phone).
@MainActor
enum ChartsPage {
    private enum Kind: String, CaseIterable {
        case tracks = "Tracks", albums = "Albums", artists = "Artists"
    }

    static func section(_ env: Env) -> Box {
        let app = env.app
        let defaults = UserDefaults.standard
        var span = ChartSpan(rawValue: defaults.string(forKey: "charts.span") ?? "") ?? .all
        var limit = defaults.object(forKey: "charts.limit") as? Int ?? 25
        var hemisphere = Hemisphere(rawValue: defaults.string(forKey: "charts.hemisphere") ?? "") ?? .north
        var measure = ChartMeasure(rawValue: defaults.string(forKey: "charts.measure") ?? "") ?? .plays
        var period: ChartPeriod?
        var kind: Kind = .tracks
        var generation = 0

        let title = Label("", "heading").xalign(0.5).hexpand()
        let back = Button(icon: "go-previous-symbolic", "flat", "circular")
        let forward = Button(icon: "go-next-symbolic", "flat", "circular")
        let periodRow = Box.horizontal(spacing: 8) {
            back
            title
            forward
        }
        let spanCombo = ComboRow("Span", options: ChartSpan.allCases.map(\.title), selected: ChartSpan.allCases.firstIndex(of: span) ?? 1) { index in
            span = ChartSpan.allCases[index]
            defaults.set(span.rawValue, forKey: "charts.span")
            period = nil
        }
        let kinds = Box.horizontal().css("linked").halign(GTK_ALIGN_CENTER)
        let measures = Box.horizontal().css("linked").halign(GTK_ALIGN_CENTER)
        let list = ListBox()
        let body = Box.vertical(spacing: 18) {
            PreferencesGroup { spanCombo }
            periodRow
            kinds
            measures
            list
        }
        let alive = body.liveness

        func shown() -> ChartPeriod { period ?? ChartPeriod.current(span) }

        func refresh() {
            let current = shown()
            periodRow.isVisible = span != .all
            title.text = current.title(hemisphere: hemisphere)
            forward.isSensitive = current.hasNext()
            generation += 1
            let mine = generation
            let plays = app.history.plays
            Task { @MainActor in
                var rows: [ChartRow]
                // The server's counts are plays only, so minutes are ranked from the play log.
                if span == .all, kind == .albums, measure == .plays {
                    let albums = (try? await app.client.mostPlayedAlbums(size: limit, scope: app.scope.scope)) ?? []
                    rows = albums.map { ChartRow(id: $0.id, title: $0.name, subtitle: $0.artist, plays: $0.playCount ?? 0, albumID: $0.id, artistID: $0.artistId, coverArt: $0.coverArt) }
                } else {
                    let currentKind = kind
                    let currentLimit = limit
                    let currentMeasure = measure
                    rows = await Task.detached(priority: .userInitiated) { () -> [ChartRow] in
                        let chart = plays.map { $0.chartPlay }
                        switch currentKind {
                        case .tracks: return Charts.topTracks(chart, in: current, limit: currentLimit, by: currentMeasure)
                        case .albums: return Charts.topAlbums(chart, in: current, limit: currentLimit, by: currentMeasure)
                        case .artists: return Charts.topArtists(chart, in: current, limit: currentLimit, by: currentMeasure)
                        }
                    }.value
                }
                guard alive.isAlive, mine == generation else { return }
                show(rows)
            }
        }

        func show(_ rows: [ChartRow]) {
            list.removeAll()
            if rows.isEmpty {
                list.placeholder(Label(span == .all ? "Nothing played yet." : "Nothing played in this \(span.title.lowercased()).", "dim").margin(24))
                return
            }
            for (index, row) in rows.enumerated() {
                let artwork = ArtworkView(app, size: .thumb, side: 40, shape: kind == .artists ? .round : .thumb)
                artwork.show(row.coverArt, fallback: row.title)
                let line = Box.horizontal(spacing: 12) {
                    Label("\(index + 1)", "heading", "dim").widthChars(3).xalign(1)
                    artwork.root
                    Box.vertical(spacing: 2) {
                        Label(row.title).ellipsize()
                        if let subtitle = row.subtitle { Label(subtitle, "caption", "dim").ellipsize() }
                    }.hexpand().valign(GTK_ALIGN_CENTER)
                    Label(measure == .minutes ? Charts.listened(row.seconds) : (row.plays == 1 ? "1 play" : "\(row.plays) plays"), "song-meta")
                }.margin(horizontal: 12, vertical: 6)
                // A click opens its own story; a song's play button plays the chart from it.
                if kind == .tracks {
                    let playButton = Button(icon: "media-playback-start-symbolic", "flat", "circular") { play(fromTrack: index, rows: rows) }
                    playButton.tooltip("Play from Here").valign(GTK_ALIGN_CENTER)
                    line.append(playButton)
                }
                list.append(line) {
                    switch kind {
                    case .tracks: env.open(.listening(ListeningUI.songSubject(row)))
                    case .albums: env.open(.listening(ListeningUI.albumSubject(row)))
                    case .artists: env.open(.listening(ListeningUI.artistSubject(row)))
                    }
                }
            }
        }

        func play(fromTrack index: Int, rows: [ChartRow]) {
            let ids = rows[index...].compactMap(\.songID)
            let source = "Charts · \(shown().title(hemisphere: hemisphere))"
            Task { @MainActor in
                var found: [Int: Song] = [:]
                await withTaskGroup(of: (Int, Song?).self) { group in
                    for (offset, id) in ids.enumerated() {
                        group.addTask { (offset, try? await app.client.song(id: id)) }
                    }
                    for await (offset, song) in group { if let song { found[offset] = song } }
                }
                env.play(ids.indices.compactMap { found[$0] }, source: source)
            }
        }

        var firstKind: ToggleButton?
        for option in Kind.allCases {
            let toggle = ToggleButton(option.rawValue)
            if let firstKind { toggle.group(with: firstKind) } else { firstKind = toggle }
            toggle.isActive = option == kind
            kinds.append(toggle)
            Signal.connect(toggle.widget, "toggled") {
                guard toggle.isActive else { return }
                kind = option
                refresh()
            }
        }
        var firstMeasure: ToggleButton?
        for option in ChartMeasure.allCases {
            let toggle = ToggleButton(option.title)
            if let firstMeasure { toggle.group(with: firstMeasure) } else { firstMeasure = toggle }
            toggle.isActive = option == measure
            measures.append(toggle)
            Signal.connect(toggle.widget, "toggled") {
                guard toggle.isActive else { return }
                measure = option
                defaults.set(measure.rawValue, forKey: "charts.measure")
                refresh()
            }
        }
        back.onClicked { period = shown().offset(by: -1); refresh() }
        forward.onClicked { period = shown().offset(by: 1); refresh() }
        Signal.connect(spanCombo.widget, "notify::selected", pointer: { _ in refresh() })
        body.observe {
            _ = app.history.plays.count
            refresh()
        }
        Task { await app.history.loaded() }

        let options = MenuButton(icon: "emblem-system-symbolic", "flat") {
            Menu([[
                .choice("Length", options: Charts.limits.map { (String($0), "Top \($0)") }, selected: String(limit)) { value in
                    limit = Int(value) ?? 25
                    defaults.set(limit, forKey: "charts.limit")
                    refresh()
                },
                .choice("Hemisphere", options: [(Hemisphere.north.rawValue, "Northern Hemisphere"), (Hemisphere.south.rawValue, "Southern Hemisphere")], selected: hemisphere.rawValue) { value in
                    hemisphere = Hemisphere(rawValue: value) ?? .north
                    defaults.set(hemisphere.rawValue, forKey: "charts.hemisphere")
                    refresh()
                },
            ]])
        }
        let header = Box.horizontal(spacing: 8) {
            Label("Charts", "heading").xalign(0).hexpand()
            options
        }
        return Box.vertical(spacing: 12) {
            header
            body
        }
    }
}
