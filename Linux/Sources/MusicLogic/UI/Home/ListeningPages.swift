import CGtk
import Foundation

extension Env {
    /// Plays songs named by id, in order, from the first: what a chart row, a day's plays or On
    /// Repeat carries. Fetched all at once and put back in order; one the server no longer has
    /// is left out.
    func playSongs(ids: [String], source: String) {
        let app = app
        Task { @MainActor in
            var found: [Int: Song] = [:]
            await withTaskGroup(of: (Int, Song?).self) { group in
                for (offset, id) in ids.enumerated() {
                    group.addTask { (offset, try? await app.client.song(id: id)) }
                }
                for await (offset, song) in group { if let song { found[offset] = song } }
            }
            let songs = ids.indices.compactMap { found[$0] }
            guard !songs.isEmpty else { return }
            play(songs, source: source)
        }
    }
}

/// Shared by the listening pages and Stats.
@MainActor
enum ListeningUI {
    static func plays(_ count: Int) -> String {
        count == 1 ? "1 play" : "\(count.formatted()) plays"
    }

    static func percent(_ share: Double) -> String {
        let value = share * 100
        if value > 0 && value < 0.1 { return "<0.1%" }
        if value < 10 { return String(format: "%.1f%%", value) }
        return "\(Int(value.rounded()))%"
    }

    static func day(_ date: Date) -> String {
        date.formatted(.dateTime.month(.abbreviated).day().year())
    }

    /// A row with artwork, for an artist (round) or anything else.
    static func artworkRow(_ env: Env, title: String, subtitle: String?, coverArt: String?, round: Bool, rank: Int? = nil,
                           trailing: String, action: (@MainActor () -> Void)?) -> ActionRow {
        let artwork = ArtworkView(env.app, size: .thumb, side: 40, shape: round ? .round : .thumb)
        artwork.show(coverArt, fallback: title)
        let row = ActionRow(title, subtitle: subtitle, action: action)
        if let rank { row.prefix(Label("\(rank)", "song-number")) }
        row.prefix(artwork.root)
        row.suffix(Label(trailing, "dim", "numeric"))
        if action != nil { row.chevron() }
        return row
    }

    static func artistSubject(_ row: ChartRow) -> ListeningSubject {
        .artist(row.title, id: row.artistID, coverArt: row.coverArt)
    }

    static func songSubject(_ row: ChartRow, artist: String? = nil) -> ListeningSubject {
        .song(row.title, artist: row.subtitle ?? artist ?? "", id: row.songID, albumID: row.albumID, artistID: row.artistID, coverArt: row.coverArt)
    }

    static func albumSubject(_ row: ChartRow) -> ListeningSubject {
        .album(row.title, artist: row.subtitle, id: row.albumID, artistID: row.artistID, coverArt: row.coverArt)
    }

    /// Big figures side by side, as Stats' own.
    static func figures(_ pairs: [(String, String)]) -> Widget {
        let box = Box.horizontal(spacing: 0).homogeneous()
        for (value, label) in pairs {
            box.append(Box.vertical(spacing: 2) {
                Label(value, "title-2", "accent", "numeric").xalign(0.5)
                Label(label, "caption", "dim").xalign(0.5)
            })
        }
        return box
    }
}

/// One artist, album or song in the play log: how much, since when, how it ranks, its months,
/// and for an artist or an album, which of its songs and albums were played most. The phone's
/// `ListeningDetailView`.
@MainActor
enum ListeningPage {
    static func make(_ env: Env, subject: ListeningSubject) -> NavigationPage {
        let app = env.app
        let body = Box.vertical(spacing: 24)
        let alive = body.liveness

        let artwork = ArtworkView(app, size: .card, side: 96, shape: subject.kind == .artist ? .round : .card)
        artwork.show(subject.coverArt, fallback: subject.title)
        let header = Box.horizontal(spacing: 16) {
            artwork.root
            Box.vertical(spacing: 4) {
                Label("Your Listening · \(subject.kind.title)", "caption", "dim").xalign(0)
                Label(subject.title, "title-2").xalign(0).wrap()
                if let artist = subject.artist { Label(artist, "dim").xalign(0) }
            }.valign(GTK_ALIGN_CENTER).hexpand()
        }
        body.append(header)

        let links = Box.horizontal(spacing: 10)
        switch subject.kind {
        case .song:
            if let id = subject.songID {
                links.append(Button("Play", icon: "media-playback-start-symbolic", "suggested-action", "pill") {
                    env.playSongs(ids: [id], source: subject.title)
                })
            }
            // Go to Album comes with the figures: the album is the latest play's.
            if let artistID = subject.artistID, let artist = subject.artist {
                links.append(Button("Go to Artist", icon: "avatar-default-symbolic", "pill") {
                    env.open(.artist(ArtistRef(id: artistID, name: artist)))
                })
            }
        case .album:
            if let albumID = subject.albumID {
                links.append(Button("Go to Album", icon: "media-optical-symbolic", "pill") {
                    env.open(.album(AlbumRef(id: albumID, name: subject.title, artist: subject.artist, coverArt: subject.coverArt)))
                })
            }
            if let artistID = subject.artistID, let artist = subject.artist {
                links.append(Button("Go to Artist", icon: "avatar-default-symbolic", "pill") {
                    env.open(.artist(ArtistRef(id: artistID, name: artist)))
                })
            }
        case .artist:
            if let artistID = subject.artistID {
                links.append(Button("Go to Artist", icon: "avatar-default-symbolic", "pill") {
                    env.open(.artist(ArtistRef(id: artistID, name: subject.title, coverArt: subject.coverArt)))
                })
            }
        }
        body.append(links)

        let content = Box.vertical(spacing: 24)
        content.append(Spinner().size(32).halign(GTK_ALIGN_CENTER).margin(24))
        body.append(content)

        var albumLink: Button?
        func fill(_ focus: ListeningInsights.Focus) {
            content.removeAll()
            if subject.kind == .song, albumLink == nil, let albumID = focus.albumID, let name = focus.album {
                let link = Button("Go to Album", icon: "media-optical-symbolic", "pill") {
                    env.open(.album(AlbumRef(id: albumID, name: name, artist: subject.artist, coverArt: subject.coverArt)))
                }
                links.append(link)
                albumLink = link
            }
            guard focus.plays > 0 else {
                content.append(Label("Not in your play log yet.", "dim").xalign(0))
                return
            }
            var pairs = [(focus.plays.formatted(), focus.plays == 1 ? "play" : "plays"), (Charts.listened(focus.seconds), "listened")]
            if let rank = focus.rank { pairs.append(("#\(rank)", "of \(focus.ofKind.formatted()) \(subject.kind.plural)")) }
            content.append(ListeningUI.figures(pairs))

            let facts = PreferencesGroup()
            if let first = focus.first {
                facts.add(ActionRow("First heard", subtitle: subject.kind == .song ? nil : focus.firstSong).suffix(Label(ListeningUI.day(first), "dim")))
            }
            if let last = focus.last {
                let formatter = RelativeDateTimeFormatter()
                facts.add(ActionRow("Last played").suffix(Label(formatter.localizedString(for: last, relativeTo: .now), "dim")))
            }
            facts.add(ActionRow("Days played").suffix(Label(focus.days.formatted(), "dim")))
            facts.add(ActionRow("Share of your listening").suffix(Label(ListeningUI.percent(focus.share), "dim")))
            if let day = focus.biggestDay {
                facts.add(ActionRow("Most in one day", subtitle: ListeningUI.day(day.date)) { env.open(.listeningDay(day.date)) }
                    .suffix(Label(ListeningUI.plays(day.plays), "dim")).chevron())
            }
            content.append(facts)

            let months = focus.byMonth
            content.append(RediscoverPage.section("Over Time", footer: nil,
                StatsPage.bars(months.map { Double($0.plays) }, height: 70,
                               labels: [months.first, months.count > 1 ? months.last : nil].compactMap { $0?.month.formatted(.dateTime.month(.abbreviated).year()) })))

            if !focus.topSongs.isEmpty {
                let group = PreferencesGroup("Most Played Songs")
                let songs = focus.topSongs
                for (index, row) in songs.enumerated() {
                    let line = ListeningUI.artworkRow(env, title: row.title, subtitle: nil, coverArt: row.coverArt, round: false, rank: index + 1,
                                                      trailing: ListeningUI.plays(row.plays)) {
                        env.open(.listening(ListeningUI.songSubject(row, artist: subject.kind == .artist ? subject.title : subject.artist)))
                    }
                    let play = Button(icon: "media-playback-start-symbolic", "flat", "circular") {
                        env.playSongs(ids: songs[index...].compactMap(\.songID), source: subject.title)
                    }
                    play.tooltip("Play from Here").valign(GTK_ALIGN_CENTER)
                    line.suffix(play)
                    group.add(line)
                }
                content.append(group)
            }
            if !focus.topAlbums.isEmpty {
                let group = PreferencesGroup("Most Played Albums")
                for (index, row) in focus.topAlbums.enumerated() {
                    group.add(ListeningUI.artworkRow(env, title: row.title, subtitle: nil, coverArt: row.coverArt, round: false, rank: index + 1,
                                                     trailing: ListeningUI.plays(row.plays)) {
                        env.open(.listening(ListeningUI.albumSubject(row)))
                    })
                }
                content.append(group)
            }
        }

        func refresh() {
            let plays = app.history.plays
            Task { @MainActor in
                let focus = await Task.detached(priority: .userInitiated) {
                    ListeningInsights.focus(subject, in: plays.map(\.chartPlay))
                }.value
                guard alive.isAlive else { return }
                fill(focus)
            }
        }
        body.observe {
            _ = app.history.plays.count
            refresh()
        }
        return Page.make(subject.title, content: body.margin(horizontal: 12, vertical: 24))
    }
}

/// One day of the play log: how long, who, and every play in order. The phone's `ListeningDayView`.
@MainActor
enum ListeningDayPage {
    static func make(_ env: Env, date: Date) -> NavigationPage {
        let app = env.app
        let body = Box.vertical(spacing: 24)
        let alive = body.liveness
        body.append(Box.vertical(spacing: 2) {
            Label(date.formatted(.dateTime.weekday(.wide)), "dim").xalign(0)
            Label(date.formatted(.dateTime.month(.wide).day().year()), "title-2").xalign(0)
        })
        let content = Box.vertical(spacing: 24)
        content.append(Spinner().size(32).halign(GTK_ALIGN_CENTER).margin(24))
        body.append(content)

        func fill(_ day: ListeningInsights.Day) {
            content.removeAll()
            let artists = Set(day.plays.map { SearchRanking.normalised($0.artist) }).count
            content.append(ListeningUI.figures([(Charts.listened(day.seconds), "listened"),
                                                (day.plays.count.formatted(), day.plays.count == 1 ? "play" : "plays"),
                                                (artists.formatted(), "artists")]))
            guard !day.plays.isEmpty else {
                content.append(Label("No music this day.", "dim").xalign(0))
                return
            }
            let top = PreferencesGroup("Top Artists")
            for (index, row) in day.artists.enumerated() {
                top.add(ListeningUI.artworkRow(env, title: row.title, subtitle: nil, coverArt: row.coverArt, round: true, rank: index + 1,
                                               trailing: ListeningUI.plays(row.plays)) {
                    env.open(.listening(ListeningUI.artistSubject(row)))
                })
            }
            content.append(top)

            let every = PreferencesGroup("Every Play", description: "Click a song to play the day from there.")
            let plays = day.plays
            for (index, play) in plays.enumerated() {
                let artwork = ArtworkView(app, size: .thumb, side: 36, shape: .thumb)
                artwork.show(play.coverArt, fallback: play.title)
                let row = ActionRow(play.title, subtitle: play.artist) {
                    // From the clicked play on, up to fifty: a day can hold hundreds.
                    env.playSongs(ids: plays[index...].prefix(50).map(\.songID), source: ListeningUI.day(date))
                }
                row.prefix(Label(play.at.formatted(date: .omitted, time: .shortened), "caption", "dim", "numeric").widthChars(8).xalign(0))
                row.prefix(artwork.root)
                every.add(row)
            }
            content.append(every)
        }

        func refresh() {
            let plays = app.history.plays
            Task { @MainActor in
                let day = await Task.detached(priority: .userInitiated) {
                    ListeningInsights.day(date, in: plays.map(\.chartPlay))
                }.value
                guard alive.isAlive else { return }
                fill(day)
            }
        }
        body.observe {
            _ = app.history.plays.count
            refresh()
        }
        return Page.make(ListeningUI.day(date), content: body.margin(horizontal: 12, vertical: 24))
    }
}

/// The artist and album pages' way into their listening page: plays, rank and since when, as a
/// panel that shows itself once it is known that the thing has been played.
@MainActor
enum ListeningPanel {
    static func make(_ env: Env, subject: @escaping @MainActor () -> ListeningSubject) -> Widget {
        let app = env.app
        let summary = Label("", "side-fact").xalign(0).wrap().maxWidthChars(30)
        let open = Button("Your Listening", icon: "view-list-bullet-symbolic", "flat") { env.open(.listening(subject())) }
        open.halign(GTK_ALIGN_START)
        let panel = Box.vertical(spacing: 6) {
            Label("Your Listening", "side-heading").xalign(0)
            summary
            open
        }.css("glass", "side-panel").visible(false)
        let alive = panel.liveness
        panel.observe {
            _ = app.history.plays.count
            let plays = app.history.plays
            let current = subject()
            Task { @MainActor in
                let focus = await Task.detached(priority: .utility) {
                    ListeningInsights.focus(current, in: plays.map(\.chartPlay))
                }.value
                guard alive.isAlive else { return }
                panel.isVisible = focus.plays > 0
                var parts = [ListeningUI.plays(focus.plays), Charts.listened(focus.seconds)]
                if let rank = focus.rank { parts.append("#\(rank) of your \(current.kind.plural)") }
                if let first = focus.first { parts.append("since \(first.formatted(.dateTime.month(.abbreviated).year()))") }
                summary.text = parts.joined(separator: " · ")
                open.label = "See All"
            }
        }
        return panel
    }
}

/// Stats' new sections on the desktop: lately, the years side by side, the decades and the
/// library explored, built from what `StatsInsights` and `LibraryInsights` worked out.
@MainActor
enum StatsInsightSections {
    static func recent(_ env: Env, _ insights: StatsInsights) -> [Widget] {
        var out: [Widget] = []
        if !insights.onRepeat.isEmpty {
            let group = PreferencesGroup("On Repeat", description: "What you've played most in the last two weeks. Click a song to play the list from there.")
            let rows = insights.onRepeat
            for (index, row) in rows.enumerated() {
                let line = ListeningUI.artworkRow(env, title: row.title, subtitle: row.subtitle, coverArt: row.coverArt, round: false, rank: index + 1,
                                                  trailing: ListeningUI.plays(row.plays)) {
                    env.playSongs(ids: rows[index...].compactMap(\.songID), source: "On Repeat")
                }
                group.add(line)
            }
            out.append(group)
        }
        for (title, movers, footer) in [
            ("On the Rise", insights.rising, "Played more in the last 30 days than in the 30 before."),
            ("Cooling Off", insights.cooling, "Played less in the last 30 days than in the 30 before."),
        ] where !movers.isEmpty {
            let group = PreferencesGroup(title, description: footer)
            for mover in movers {
                let change = mover.change > 0 ? "+\(mover.change)" : "\u{2212}\(-mover.change)"
                let row = ListeningUI.artworkRow(env, title: mover.artist.title,
                                                 subtitle: "\(mover.recent) plays, \(mover.change > 0 ? "up" : "down") from \(mover.before)",
                                                 coverArt: mover.artist.coverArt, round: true, trailing: change) {
                    env.open(.listening(ListeningUI.artistSubject(mover.artist)))
                }
                group.add(row)
            }
            out.append(group)
        }
        if !insights.discoveries.isEmpty {
            let count = insights.discoveryCount
            let description = count == 1 ? "The artist you played for the first time in the last 30 days."
                : "Artists you played for the first time in the last 30 days: \(count) in all\(count > insights.discoveries.count ? ", the most played shown" : "")."
            let group = PreferencesGroup("New to You", description: description)
            for found in insights.discoveries {
                group.add(ListeningUI.artworkRow(env, title: found.artist,
                                                 subtitle: "Found \(found.firstHeard.formatted(.dateTime.month(.abbreviated).day())) with \(found.firstSong)",
                                                 coverArt: found.coverArt, round: true, trailing: ListeningUI.plays(found.plays)) {
                    env.open(.listening(.artist(found.artist, id: found.artistID, coverArt: found.coverArt)))
                })
            }
            out.append(group)
        }
        return out
    }

    /// Each year's top five artists and songs, side by side, the newest at the right.
    static func thenAndNow(_ env: Env, _ eras: [ListeningInsights.Era]) -> Widget? {
        guard !eras.isEmpty else { return nil }
        let row = Box.horizontal(spacing: 12)
        for era in eras {
            let card = Box.vertical(spacing: 8).css("glass", "side-panel").size(width: 260)
            card.append(Label(String(era.year), "title-2", "accent", "numeric").xalign(0))
            card.append(Label("\(era.plays.formatted()) plays · \(Charts.listened(era.seconds))", "caption", "dim").xalign(0))
            for (title, rows, isArtist) in [("ARTISTS", era.artists, true), ("SONGS", era.songs, false)] {
                card.append(Label(title, "caption", "dim").xalign(0).margins(top: 6))
                let list = ListBox().css("boxed-list")
                for (index, entry) in rows.enumerated() {
                    let line = Box.horizontal(spacing: 8) {
                        Label("\(index + 1)", "caption", "dim", "numeric").widthChars(2).xalign(1)
                        Box.vertical(spacing: 0) {
                            Label(entry.title).xalign(0).ellipsize()
                            if !isArtist, let subtitle = entry.subtitle { Label(subtitle, "caption", "dim").xalign(0).ellipsize() }
                        }.hexpand()
                        Label("\(entry.plays)", "caption", "dim", "numeric")
                    }.margin(horizontal: 8, vertical: 4)
                    list.append(line) {
                        env.open(.listening(isArtist ? ListeningUI.artistSubject(entry) : ListeningUI.songSubject(entry)))
                    }
                }
                card.append(list)
            }
            row.append(card)
        }
        let scroller = ScrolledWindow(row, horizontal: GTK_POLICY_AUTOMATIC, vertical: GTK_POLICY_NEVER)
        // Opens on the newest year, at the right.
        scroller.onMap {
            Task { @MainActor in
                // Once the cards are laid out, so the far end is known.
                try? await Task.sleep(for: .milliseconds(50))
                let adjustment = gtk_scrolled_window_get_hadjustment(scroller.widget.cast())
                gtk_adjustment_set_value(adjustment, gtk_adjustment_get_upper(adjustment))
            }
        }
        return RediscoverPage.section("Then and Now", footer: "Each year's top five artists and songs, the newest at the right. Click one for its own story.", scroller)
    }

    static func library(_ env: Env, _ insights: LibraryInsights) -> [Widget] {
        var out: [Widget] = []
        if !insights.decades.isEmpty {
            let total = max(insights.decades.reduce(0) { $0 + $1.plays }, 1)
            let peak = Double(max(insights.decades.map(\.plays).max() ?? 1, 1))
            var description = "When the music you play came out, from each album's original release year. Click a decade for its albums."
            if insights.undated > 0 { description += " \(insights.undated.formatted()) plays are of albums with no year, or not in the library." }
            let group = PreferencesGroup("By Release Decade", description: description)
            for decade in insights.decades {
                let bar = LevelBar(min: 0, max: 1)
                bar.value = Double(decade.plays) / peak
                let row = ActionRow(decade.title) { env.open(.decade(decade.start)) }
                row.suffix(bar.size(width: 220).valign(GTK_ALIGN_CENTER))
                row.suffix(Label("\(decade.plays.formatted()) · \(ListeningUI.percent(Double(decade.plays) / Double(total)))", "dim", "numeric").widthChars(14).xalign(1))
                row.chevron()
                group.add(row)
            }
            out.append(group)
        }
        let explored = insights.explored
        if explored.albums > 0 {
            let group = PreferencesGroup("Library Explored", description: "How much of your library you have played at least once, each record counted once even when both library folders hold it.")
            for (title, heard, total, share) in [
                ("Songs", explored.songsHeard, explored.songs, explored.songShare),
                ("Albums", explored.albumsHeard, explored.albums, explored.albumShare),
                ("Artists", explored.artistsHeard, explored.artists, explored.artistShare),
            ] {
                let bar = LevelBar(min: 0, max: 1)
                bar.value = share
                let row = ActionRow(title, subtitle: "\(heard.formatted()) of \(total.formatted())")
                row.suffix(bar.size(width: 220).valign(GTK_ALIGN_CENTER))
                row.suffix(Label(ListeningUI.percent(share), "accent", "numeric").widthChars(6).xalign(1))
                group.add(row)
            }
            out.append(group)
            if !explored.unplayed.isEmpty {
                out.append(Shelf.make("Never Played, by Artists You Love", cards: explored.unplayed.map { Cards.album(env, $0) }))
            }
        }
        return out
    }
}
