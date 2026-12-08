import Foundation

/// Stats, Charts, one artist, album or song in the play log, one day, and Wrapped: worked
/// out from the play history with the same calls as the window's pages.
@MainActor
enum LocalHistoryPages {
    static func page(_ route: Route, app: AppState) async -> LocalPage? {
        switch route.head {
        case "stats": return await stats(app)
        case "charts": return await charts(app, route)
        case "listening": return await listening(app, route)
        case "day": return await day(app, route)
        case "recap": return await recap(app, year: Int(route.part(1) ?? "") ?? Calendar.current.component(.year, from: .now))
        case "history": return history(app, limit: Int(route.query["limit"] ?? "") ?? 100)
        default: return nil
        }
    }

    static func perform(_ name: String, _ ask: JSON, app: AppState) async -> LocalDone? {
        switch name {
        case "exportHistory":
            guard let path = ask["text"]?.string?.trimmingCharacters(in: .whitespaces), !path.isEmpty else {
                return .failed("Where to? A file path")
            }
            await app.history.loaded()
            let url = URL(fileURLWithPath: (path as NSString).expandingTildeInPath)
            do {
                try Data(StatsPage.csv(app.history.plays).utf8).write(to: url, options: .atomic)
                return .said("Saved \(app.history.plays.count) plays to \(url.path)")
            } catch {
                return .failed("Couldn't write \(url.path)")
            }
        case "playSongIDs":
            let songs = await LocalAPI.songs(ask["songs"]?.strings ?? [], app: app)
            guard !songs.isEmpty else { return .failed("Couldn't find those songs") }
            app.player.play(songs: songs, startingAt: 0, source: ask["source"]?.string ?? "Stats")
            return .done
        default:
            return nil
        }
    }

    static func plays(_ count: Int) -> String { count == 1 ? "1 play" : "\(count.formatted()) plays" }
    static func percent(_ share: Double) -> String { share > 0 && share < 0.01 ? "<1%" : "\(Int((share * 100).rounded()))%" }

    /// One subject's route: "listening?kind=artist&title=...&artistID=...".
    static func subjectRoute(_ subject: ListeningSubject) -> String {
        var query = ["kind": subject.kind.rawValue, "title": subject.title]
        if let value = subject.artist { query["artist"] = value }
        if let value = subject.songID { query["songID"] = value }
        if let value = subject.albumID { query["albumID"] = value }
        if let value = subject.artistID { query["artistID"] = value }
        if let value = subject.coverArt { query["art"] = value }
        return Route("listening", query: query).text
    }

    static func chartRow(_ row: ChartRow, rank: Int, kind: ListeningSubject.Kind, artist: String? = nil, detail: String? = nil) -> LocalRow {
        let subject: ListeningSubject
        switch kind {
        case .artist: subject = ListeningUI.artistSubject(row)
        case .album: subject = ListeningUI.albumSubject(row)
        case .song: subject = ListeningUI.songSubject(row, artist: artist)
        }
        return LocalRow(title: "\(rank)  \(row.title)", subtitle: row.subtitle, detail: detail ?? plays(row.plays), art: row.coverArt,
                        open: subjectRoute(subject))
    }

    // MARK: - Stats

    static func stats(_ app: AppState) async -> LocalPage {
        let history = app.history
        await history.loaded()
        let window = ListeningHistory.Window.all
        var page = LocalPage(route: "stats", title: "Stats")
        let year = Calendar.current.component(.year, from: .now)
        var wrapped = [LocalRow(title: "Your \(year) in Music", subtitle: "Your year so far: top songs, artists and albums, and how you listened.",
                                open: "recap/\(year)")]
        for past in history.recapYears() where past.year != year {
            wrapped.append(LocalRow(title: "Your \(past.year) in Music", subtitle: plays(past.plays), open: "recap/\(past.year)"))
        }
        page.sections.append(LocalSection(title: "Wrapped", rows: wrapped))

        let all = history.plays(in: window)
        let seconds = history.totalSeconds(in: window)
        var numbers: [LocalRow] = [
            LocalRow(title: "Plays", detail: all.count.formatted()),
            LocalRow(title: "Listened", detail: Charts.listened(seconds)),
            LocalRow(title: "Day streak", detail: "\(history.streak)"),
            LocalRow(title: "Skipped", detail: "\(app.skips.count(in: window))"),
        ]
        let totals = ListeningNumbers.of(history.plays)
        if totals.plays > 0 {
            numbers += [
                LocalRow(title: "Days with music", subtitle: "\(totals.daysListened) of \(totals.days)", detail: percent(totals.listenedShare)),
                LocalRow(title: "A day on average", detail: "\(totals.minutesPerDay) min"),
                LocalRow(title: "Longest streak", detail: "\(totals.longestStreak) days"),
            ]
            if let day = totals.biggestDay {
                numbers.append(LocalRow(title: "Your biggest day", subtitle: day.date.formatted(.dateTime.month(.abbreviated).day().year()),
                                        detail: "\(day.seconds / 3_600) h \(day.seconds % 3_600 / 60) min", open: dayRoute(day.date)))
            }
            if let weekday = totals.favouriteWeekday {
                numbers.append(LocalRow(title: "Your day of the week", subtitle: "\(percent(totals.weekdayShare)) of plays",
                                        detail: Calendar.current.weekdaySymbols[weekday - 1]))
            }
            numbers += [
                LocalRow(title: "After 10 PM", detail: percent(totals.nightShare)),
                LocalRow(title: "Different songs", subtitle: "\(totals.artists) artists, \(totals.albums) albums", detail: "\(totals.songs)"),
            ]
            if let top = totals.topArtist { numbers.append(LocalRow(title: "Your top artist", subtitle: top, detail: percent(totals.topArtistShare))) }
            numbers += [
                LocalRow(title: "From your top 10 artists", detail: percent(totals.topTenShare)),
                LocalRow(title: "On repeat", subtitle: "songs played 10 or more times", detail: percent(totals.repeatShare)),
            ]
        }
        let since = history.plays.first.map { " since \($0.at.formatted(.dateTime.month(.wide).year()))" } ?? ""
        page.sections.append(LocalSection(title: "Your Listening, All Time", style: .facts, rows: numbers,
                                          footer: history.plays.isEmpty ? "Nothing yet." : "Every play your server has logged\(since), from any player, with what this app recorded here and on your other devices."))

        let insights = StatsInsights.of(history.plays)
        if !insights.onRepeat.isEmpty {
            page.sections.append(LocalSection(title: "On Repeat", rows: insights.onRepeat.enumerated().map { chartRow($1, rank: $0 + 1, kind: .song) },
                                              footer: "What you've played most in the last two weeks."))
        }
        if !insights.rising.isEmpty {
            page.sections.append(LocalSection(title: "On the Rise", rows: insights.rising.map { mover in
                LocalRow(title: mover.artist.title, subtitle: "\(mover.recent) plays, up from \(mover.before)", detail: "+\(mover.change)",
                         art: mover.artist.coverArt, open: subjectRoute(ListeningUI.artistSubject(mover.artist)))
            }, footer: "Played more in the last 30 days than in the 30 before."))
        }
        if !insights.cooling.isEmpty {
            page.sections.append(LocalSection(title: "Cooling Off", rows: insights.cooling.map { mover in
                LocalRow(title: mover.artist.title, subtitle: "\(mover.recent) plays, down from \(mover.before)", detail: "\u{2212}\(-mover.change)",
                         art: mover.artist.coverArt, open: subjectRoute(ListeningUI.artistSubject(mover.artist)))
            }, footer: "Played less in the last 30 days than in the 30 before."))
        }
        if !insights.discoveries.isEmpty {
            page.sections.append(LocalSection(title: "New to You", rows: insights.discoveries.map { found in
                LocalRow(title: found.artist, subtitle: "First: \(found.firstSong)", detail: plays(found.plays), art: found.coverArt,
                         open: subjectRoute(ListeningSubject(kind: .artist, title: found.artist, artistID: found.artistID, coverArt: found.coverArt)))
            }, footer: "The artists you played for the first time in the last 30 days."))
        }
        page.sections.append(LocalSection(title: "Charts", rows: ChartSpan.allCases.map { span in
            LocalRow(title: span.title, open: Route("charts", query: ["span": span.rawValue]).text)
        }))
        let genres = history.topGenres(in: window)
        if !genres.isEmpty {
            page.sections.append(LocalSection(title: "Top Genres", rows: genres.enumerated().map { index, entry in
                LocalRow(title: "\(index + 1)  \(entry.name)", subtitle: entry.subtitle, detail: "\(entry.count)", open: Route.genre(entry.name))
            }))
        }
        let byHour = history.playsByHour(in: window)
        let byWeekday = history.playsByWeekday(in: window)
        let byMonth = history.playsByMonth()
        func bars(_ values: [Int], labels: [String]) -> [LocalRow] {
            let most = Double(max(1, values.max() ?? 1))
            return values.enumerated().map { index, value in
                LocalRow(title: labels.indices.contains(index) ? labels[index] : "", detail: "\(value)", value: Double(value) / most)
            }
        }
        page.sections.append(LocalSection(title: "When You Listen: Hour", style: .bars,
                                          rows: bars(byHour, labels: (0..<24).map { $0 == 0 ? "12a" : $0 < 12 ? "\($0)a" : $0 == 12 ? "12p" : "\($0 - 12)p" })))
        page.sections.append(LocalSection(title: "When You Listen: Day", style: .bars,
                                          rows: bars(byWeekday, labels: Calendar.current.shortWeekdaySymbols)))
        let months = byMonth.suffix(24)
        page.sections.append(LocalSection(title: "When You Listen: Month", style: .bars,
                                          rows: bars(months.map(\.count), labels: months.map { $0.date.formatted(.dateTime.month(.abbreviated).year(.twoDigits)) })))
        let skipped = SkipStats.mostSkipped(app.skips.skips, plays: history.plays)
        if !skipped.isEmpty {
            page.sections.append(LocalSection(title: "Most Skipped", rows: skipped.enumerated().map { index, song in
                LocalRow(title: "\(index + 1)  \(song.title)", subtitle: song.artist, detail: "\(song.skips) skipped · \(song.plays) plays")
            }, footer: "Skipped by hand early in a song, from every device that shares the log."))
        }
        page.sections.append(LocalSection(title: "Your Scores", rows: [
            LocalRow(title: "Your Scores", subtitle: "Counts, spread, the top by picks", open: "scores"),
            LocalRow(title: "Rank Songs", subtitle: "Two songs side by side: pick the better one", open: "rank"),
        ]))
        await app.libraryIndex.ensureLoaded(scope: app.scope.scope)
        let albums = app.libraryIndex.albums
        if !albums.isEmpty {
            let played = history.plays
            let library = await Task.detached(priority: .utility) { LibraryInsights.of(played, albums: albums) }.value
            if !library.decades.isEmpty {
                let most = Double(max(1, library.decades.map(\.plays).max() ?? 1))
                page.sections.append(LocalSection(title: "By Release Decade", style: .bars, rows: library.decades.map { decade in
                    LocalRow(title: decade.title, detail: plays(decade.plays), open: Route("albums", query: ["decade": String(decade.start)]).text,
                             value: Double(decade.plays) / most)
                }))
            }
            let explored = library.explored
            page.sections.append(LocalSection(title: "Library Explored", style: .facts, rows: [
                LocalRow(title: "Songs", subtitle: "\(explored.songsHeard.formatted()) of \(explored.songs.formatted())",
                         detail: percent(Double(explored.songsHeard) / Double(max(1, explored.songs)))),
                LocalRow(title: "Albums", subtitle: "\(explored.albumsHeard.formatted()) of \(explored.albums.formatted())",
                         detail: percent(Double(explored.albumsHeard) / Double(max(1, explored.albums)))),
                LocalRow(title: "Artists", subtitle: "\(explored.artistsHeard.formatted()) of \(explored.artists.formatted())",
                         detail: percent(Double(explored.artistsHeard) / Double(max(1, explored.artists)))),
            ]))
        }
        page.sections.append(LocalSection(title: "Your Data", rows: [
            LocalRow(title: "Every Play", subtitle: "The newest first", open: "history"),
        ], footer: "Every play, one row each.", actions: [
            LocalAction("Export History…", "exportHistory", ["text": "~/listening-history.csv"], ask: "path", prompt: "Save the history as CSV to"),
        ]))
        return page
    }

    static func dayRoute(_ date: Date) -> String {
        Route("day", date.formatted(.iso8601.year().month().day())).text
    }

    // MARK: - Charts

    static func charts(_ app: AppState, _ route: Route) async -> LocalPage {
        await app.history.loaded()
        let span = ChartSpan(rawValue: route.query["span"] ?? "") ?? .month
        let offset = Int(route.query["offset"] ?? "") ?? 0
        let limit = Int(route.query["limit"] ?? "") ?? 25
        let measure: ChartMeasure = route.query["by"] == "minutes" ? .minutes : .plays
        let period = ChartPeriod.current(span).offset(by: offset)
        let chart = app.history.plays.map(\.chartPlay)
        let (tracks, albums, artists) = await Task.detached(priority: .userInitiated) {
            (Charts.topTracks(chart, in: period, limit: limit, by: measure),
             Charts.topAlbums(chart, in: period, limit: limit, by: measure),
             Charts.topArtists(chart, in: period, limit: limit, by: measure))
        }.value
        var page = LocalPage(route: route.text, title: "Charts", subtitle: period.title())
        func detail(_ row: ChartRow) -> String { measure == .minutes ? Charts.listened(row.seconds) : plays(row.plays) }
        let ids = tracks.compactMap(\.songID)
        if !tracks.isEmpty {
            page.sections.append(LocalSection(title: "Songs", rows: tracks.enumerated().map { chartRow($1, rank: $0 + 1, kind: .song, detail: detail($1)) },
                                              actions: ids.isEmpty ? nil : [LocalAction("Play These", "playSongIDs", ["songs": .of(ids), "source": .string("Charts · \(period.title())")])]))
        }
        if !albums.isEmpty { page.sections.append(LocalSection(title: "Albums", rows: albums.enumerated().map { chartRow($1, rank: $0 + 1, kind: .album, detail: detail($1)) })) }
        if !artists.isEmpty { page.sections.append(LocalSection(title: "Artists", rows: artists.enumerated().map { chartRow($1, rank: $0 + 1, kind: .artist, detail: detail($1)) })) }
        if page.sections.isEmpty { page.empty = "Nothing played then." }
        func with(_ changes: [String: String?]) -> String {
            var next = route
            for (key, value) in changes { next.query[key] = value }
            return next.text
        }
        page.actions = [LocalAction("Earlier", "open", ["route": .string(with(["offset": String(offset - 1)]))])]
        if period.hasNext() { page.actions.append(LocalAction("Later", "open", ["route": .string(with(["offset": String(offset + 1)]))])) }
        page.actions += ChartSpan.allCases.map { option in
            LocalAction(option.title, "open", ["route": .string(with(["span": option.rawValue, "offset": nil]))], checked: option == span)
        }
        page.actions.append(LocalAction(measure == .plays ? "By Minutes" : "By Plays", "open",
                                        ["route": .string(with(["by": measure == .plays ? "minutes" : nil]))]))
        page.actions += Charts.limits.map { value in
            LocalAction("Top \(value)", "open", ["route": .string(with(["limit": String(value)]))], checked: value == limit)
        }
        return page
    }

    // MARK: - One subject, one day

    static func listening(_ app: AppState, _ route: Route) async -> LocalPage {
        let query = route.query
        let kind = ListeningSubject.Kind(rawValue: query["kind"] ?? "") ?? .artist
        let subject = ListeningSubject(kind: kind, title: query["title"] ?? "", artist: query["artist"], songID: query["songID"],
                                       albumID: query["albumID"], artistID: query["artistID"], coverArt: query["art"])
        await app.history.loaded()
        let played = app.history.plays
        let focus = await Task.detached(priority: .userInitiated) { ListeningInsights.focus(subject, in: played.map(\.chartPlay)) }.value
        var page = LocalPage(route: route.text, title: subject.title, subtitle: [kind.title, subject.artist].compactMap { $0 }.joined(separator: " · "),
                             art: subject.coverArt)
        if kind == .song, let id = subject.songID {
            page.actions.append(LocalAction("Play", "playSongIDs", ["songs": .of([id]), "source": .string(subject.title)]))
        }
        if let albumID = subject.albumID ?? focus.albumID { page.actions.append(LocalAction("Go to Album", "open", ["route": .string(Route.album(albumID))])) }
        if let artistID = subject.artistID { page.actions.append(LocalAction("Go to Artist", "open", ["route": .string(Route.artist(artistID))])) }
        guard focus.plays > 0 else {
            page.empty = "Not in your play log yet."
            return page
        }
        var facts = [
            LocalRow(title: "Plays", detail: focus.plays.formatted()),
            LocalRow(title: "Listened", detail: Charts.listened(focus.seconds)),
        ]
        if let rank = focus.rank { facts.append(LocalRow(title: "Rank", detail: "#\(rank) of \(focus.ofKind.formatted()) \(kind.plural)")) }
        if let first = focus.first { facts.append(LocalRow(title: "First heard", subtitle: kind == .song ? nil : focus.firstSong, detail: first.formatted(date: .abbreviated, time: .omitted))) }
        if let last = focus.last { facts.append(LocalRow(title: "Last played", detail: RelativeDateTimeFormatter().localizedString(for: last, relativeTo: .now))) }
        facts.append(LocalRow(title: "Days played", detail: focus.days.formatted()))
        facts.append(LocalRow(title: "Share of your listening", detail: percent(focus.share)))
        if let day = focus.biggestDay {
            facts.append(LocalRow(title: "Most in one day", subtitle: day.date.formatted(date: .abbreviated, time: .omitted), detail: plays(day.plays),
                                  open: dayRoute(day.date)))
        }
        page.sections.append(LocalSection(style: .facts, rows: facts))
        let most = Double(max(1, focus.byMonth.map(\.plays).max() ?? 1))
        page.sections.append(LocalSection(title: "Over Time", style: .bars, rows: focus.byMonth.map { month in
            LocalRow(title: month.month.formatted(.dateTime.month(.abbreviated).year(.twoDigits)), detail: "\(month.plays)", value: Double(month.plays) / most)
        }))
        if !focus.topSongs.isEmpty {
            let artist = kind == .artist ? subject.title : subject.artist
            page.sections.append(LocalSection(title: "Most Played Songs", rows: focus.topSongs.enumerated().map { chartRow($1, rank: $0 + 1, kind: .song, artist: artist) },
                                              actions: [LocalAction("Play These", "playSongIDs", ["songs": .of(focus.topSongs.compactMap(\.songID)), "source": .string(subject.title)])]))
        }
        if !focus.topAlbums.isEmpty {
            page.sections.append(LocalSection(title: "Most Played Albums", rows: focus.topAlbums.enumerated().map { chartRow($1, rank: $0 + 1, kind: .album) }))
        }
        return page
    }

    static func day(_ app: AppState, _ route: Route) async -> LocalPage {
        let text = route.part(1) ?? ""
        guard let date = ISO8601DateFormatter.day.date(from: text) else {
            return LocalPage(route: route.text, title: "A Day", empty: "Which day? day/2026-12-01")
        }
        await app.history.loaded()
        let played = app.history.plays
        let day = await Task.detached(priority: .userInitiated) { ListeningInsights.day(date, in: played.map(\.chartPlay)) }.value
        var page = LocalPage(route: route.text, title: date.formatted(date: .complete, time: .omitted))
        let artists = Set(day.plays.map { SearchRanking.normalised($0.artist) }).count
        page.sections.append(LocalSection(style: .facts, rows: [
            LocalRow(title: "Listened", detail: Charts.listened(day.seconds)),
            LocalRow(title: "Plays", detail: day.plays.count.formatted()),
            LocalRow(title: "Artists", detail: artists.formatted()),
        ]))
        guard !day.plays.isEmpty else {
            page.empty = "No music this day."
            return page
        }
        page.sections.append(LocalSection(title: "Top Artists", rows: day.artists.enumerated().map { chartRow($1, rank: $0 + 1, kind: .artist) }))
        let ids = day.plays.compactMap(\.songID)
        page.sections.append(LocalSection(title: "Every Play", rows: day.plays.enumerated().map { index, play in
            LocalRow(title: play.title, subtitle: play.artist, detail: play.at.formatted(date: .omitted, time: .shortened), art: play.coverArt,
                     do: LocalAction("Play from Here", "playSongIDs", ["songs": .of(Array(ids.dropFirst(min(index, ids.count)))), "source": .string(page.title)]))
        }, footer: "Choose a song to play the day from there."))
        return page
    }

    /// Every play, the newest first.
    static func history(_ app: AppState, limit: Int) -> LocalPage {
        let plays = app.history.plays.suffix(limit).reversed()
        var page = LocalPage(route: "history", title: "Every Play")
        page.sections = [LocalSection(rows: plays.map { play in
            LocalRow(title: play.title, subtitle: [play.artist, play.album].joined(separator: " · "),
                     detail: play.at.formatted(date: .abbreviated, time: .shortened), art: play.coverArt,
                     do: play.songID.isEmpty ? nil : LocalAction("Play", "playSongIDs", ["songs": .of([play.songID]), "source": "History"]))
        }, more: Route("history", query: ["limit": String(limit * 4)]).text)]
        if plays.isEmpty { page.empty = "Nothing played yet." }
        return page
    }

    // MARK: - Wrapped

    static func recap(_ app: AppState, year: Int) async -> LocalPage {
        await app.history.loaded()
        await app.libraryIndex.ensureLoaded(scope: app.scope.scope)
        let recap = await app.history.recap(year: year, skips: app.skips.skips.map(\.at), albums: app.libraryIndex.albums)
        var page = LocalPage(route: "recap/\(year)", title: "Your \(year) in Music")
        guard !recap.isEmpty else {
            page.empty = "Nothing has been played this year."
            return page
        }
        page.subtitle = "\(recap.minutes.formatted()) minutes · \(recap.plays.formatted()) plays · \(recap.songCount.formatted()) songs · \(recap.artistCount.formatted()) artists"
        if let first = recap.introTrack {
            page.sections.append(LocalSection(title: "Your First Song", rows: [LocalRow(title: first.name, subtitle: first.detail, art: first.coverArt,
                do: first.songID.map { LocalAction("Play", "playSongIDs", ["songs": .of([$0]), "source": .string(page.title)]) })]))
        }
        func entries(_ title: String, _ list: [Recap.Entry], detail: (Recap.Entry) -> String) -> LocalSection? {
            guard !list.isEmpty else { return nil }
            let ids = list.compactMap(\.songID)
            return LocalSection(title: title, rows: list.enumerated().map { index, entry in
                LocalRow(title: "\(index + 1)  \(entry.name)", subtitle: entry.detail, detail: detail(entry), art: entry.coverArt,
                         open: entry.albumID.map(Route.album),
                         do: entry.songID.map { LocalAction("Play", "playSongIDs", ["songs": .of([$0]), "source": .string(page.title)]) })
            }, actions: ids.isEmpty ? nil : [LocalAction("Play Your Top Songs", "playSongIDs", ["songs": .of(ids), "source": .string(page.title)])])
        }
        for section in [
            entries("Top Songs", recap.topSongs) { "\($0.plays.formatted()) plays" + ($0.peakMonth.map { ", most in \(Recap.monthName($0))" } ?? "") },
            entries("Top Artists", recap.topArtists) { "\($0.minutes.formatted()) minutes" },
            entries("Top Albums", recap.topAlbums) { "\($0.plays.formatted()) plays" },
            entries("Top Genres", recap.topGenres) { "\($0.minutes.formatted()) minutes" },
        ] {
            if let section { page.sections.append(section) }
        }
        var facts: [LocalRow] = []
        if let day = recap.biggestDay {
            facts.append(LocalRow(title: "Biggest day", subtitle: day.date.formatted(date: .abbreviated, time: .omitted),
                                  detail: "\(day.minutes.formatted()) minutes", open: dayRoute(day.date)))
        }
        facts.append(LocalRow(title: "Longest streak", detail: "\(recap.longestStreak) days in a row"))
        if let hour = recap.favouriteHour { facts.append(LocalRow(title: "Favourite hour", detail: Recap.hourName(hour))) }
        if recap.skips > 0 { facts.append(LocalRow(title: "Skipped early", detail: "\(recap.skips.formatted()) songs")) }
        if let status = recap.soundStatus { facts.append(LocalRow(title: "Sound Status", detail: status.title)) }
        if let age = recap.listeningAge { facts.append(LocalRow(title: "Listening Age", detail: "\(age.age)")) }
        page.sections.append(LocalSection(title: "How You Listened", style: .facts, rows: facts))
        let most = Double(max(1, recap.months.map(\.minutes).max() ?? 1))
        page.sections.append(LocalSection(title: "Month by Month", style: .bars, rows: recap.months.map { month in
            LocalRow(title: Recap.monthName(month.month), subtitle: month.artist, detail: "\(month.minutes.formatted()) min", value: Double(month.minutes) / most)
        }))
        return page
    }
}

extension ISO8601DateFormatter {
    /// "2026-12-01", in this computer's time zone, for a day's route.
    nonisolated(unsafe) static let day: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withFullDate]
        formatter.timeZone = .current
        return formatter
    }()
}
