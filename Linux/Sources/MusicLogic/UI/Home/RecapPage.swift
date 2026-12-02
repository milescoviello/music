import CGtk
import Foundation

/// A year in music, as one long page: what the play log says about it. This year from Stats,
/// or any earlier one in the log from Earlier Years there. In the order the 2026 Wrapped tells
/// it, with what it added (his ask, 12-02), worked out in Core as on the phone: the first song,
/// the top three and when each was found, receipts behind the top lists, the artists as cards,
/// Sound Status, Listening Age, Listening Place, the year as a book and the Time Machine. Then,
/// from ListenBrainz through the service, as they come: each card artist's standing among their
/// listeners, the Audio Twin and the Wrapped Party, and the top artist's video.
@MainActor
enum RecapPage {
    static func make(_ env: Env, year wanted: Int) -> NavigationPage {
        let app = env.app
        let body = Box.vertical(spacing: 24).margin(horizontal: 12, vertical: 24)
        body.append(Spinner().size(32).halign(GTK_ALIGN_CENTER))
        let alive = body.liveness
        // Off the main thread: the stories read every play in the log. The library's albums
        // give the release years for the Listening Age.
        Task { @MainActor in
            await app.libraryIndex.ensureLoaded(scope: app.scope.scope)
            let recap = await app.history.recap(year: wanted, skips: app.skips.skips.map(\.at), albums: app.libraryIndex.albums)
            guard alive.isAlive else { return }
            body.removeAll()
            fill(body, env, recap, wanted: wanted)
        }
        return Page.make("Your \(String(wanted))", content: body)
    }

    private static func fill(_ body: Box, _ env: Env, _ recap: Recap, wanted: Int) {
        let app = env.app
        let year = String(recap.year)

        guard !recap.isEmpty else {
            body.append(StatusPage(icon: "audio-x-generic-symbolic", title: "Nothing Yet", description: wanted == Calendar.current.component(.year, from: .now)
                ? "Nothing has been played this year." : "Nothing was played in \(year).", child: nil))
            return
        }

        let intro = Box.vertical(spacing: 6) {
            Label("Your \(year) in music", "title-1").xalign(0.5)
            Label(recap.minutes.formatted(), "recap-big", "accent", "numeric").xalign(0.5)
            Label("minutes listened", "title-4", "dim").xalign(0.5)
            Label("\(recap.plays.formatted()) plays · \(recap.songCount.formatted()) songs · \(recap.artistCount.formatted()) artists", "dim").xalign(0.5)
        }
        // Only when the log begins after the year's first week, as on the phone: before, every
        // year said its log began on the 1st of January.
        if let since = recap.since, Calendar.current.component(.dayOfYear, from: since) > 7 {
            intro.append(Label("Counted since \(since.formatted(.dateTime.month(.wide).day())), when the play log began.", "caption", "dim").xalign(0.5))
        }
        body.append(intro)

        if let first = recap.introTrack {
            let group = PreferencesGroup("Your First Song", description: "Where \(year) started.")
            let row = ActionRow(first.name, subtitle: [first.detail, recap.since?.formatted(.dateTime.month(.wide).day().hour().minute())]
                .compactMap { $0 }.joined(separator: " · "))
            artwork(app, first.coverArt, first.name, on: row)
            group.add(row)
            body.append(group)
        }

        if !recap.topGenres.isEmpty {
            let group = PreferencesGroup("Top Genres", description: "Play one to hear its sound: its most played song.")
            for (place, genre) in recap.topGenres.enumerated() {
                let song = recap.genreSongs[genre.id]
                let row = ActionRow(genre.name, subtitle: [song.map { [$0.name, $0.detail].compactMap { $0 }.joined(separator: " · ") },
                                                          "\(genre.minutes.formatted()) minutes"].compactMap { $0 }.joined(separator: " · "))
                row.prefix(Label("\(place + 1)", "song-number"))
                if let song, let id = song.songID {
                    row.suffix(Button(icon: "media-playback-start-symbolic", "flat", "circular") {
                        Task { @MainActor in
                            guard let found = try? await app.client.song(id: id) else {
                                env.toast("Couldn't reach the server for that song")
                                return
                            }
                            env.play([found], source: "Your \(year): \(genre.name)")
                        }
                    }.tooltip("Play \(song.name)").valign(GTK_ALIGN_CENTER))
                }
                group.add(row)
            }
            body.append(group)
        }

        if !recap.topSongs.isEmpty {
            let group = PreferencesGroup("Your Top Three Songs", description: "How often, when you found each, and when it peaked.")
            for (place, song) in recap.topSongs.prefix(3).enumerated() {
                var parts = [song.detail, "\(song.plays.formatted()) plays"].compactMap { $0 }
                if let found = foundLine(song, recap) { parts.append(found) }
                if let month = song.peakMonth { parts.append("most in \(Recap.monthName(month))") }
                let row = ActionRow(song.name, subtitle: parts.joined(separator: " · ")).subtitleLines(2)
                row.prefix(Label("\(place + 1)", "song-number"))
                artwork(app, song.coverArt, song.name, on: row)
                group.add(row)
            }
            body.append(group)
        }

        receipt(body, app, "Top Songs", recap.topSongs, art: true) { "\($0.plays.formatted()) plays" }
        receipt(body, app, "Top Albums", recap.topAlbums, art: true) { "\($0.plays.formatted()) plays" }

        var fanLabels: [String: Label] = [:]
        if !recap.artistCards.isEmpty {
            let cards = FlowBox(spacing: 12).columns(min: 1, max: 5)
            for card in recap.artistCards {
                let (widget, fan) = tradingCard(app, card, year: recap.year)
                cards.append(widget)
                fanLabels[card.name.lowercased()] = fan
            }
            body.append(RediscoverPage.section("Your Top Artists", footer: "Your top five, each as a card.", cards))
        }
        let videoSlot = Box.vertical(spacing: 0)
        body.append(videoSlot)
        receipt(body, app, "Top Artists", recap.topArtists, art: false) { "\($0.minutes.formatted()) minutes" }

        if let status = recap.soundStatus {
            body.append(PreferencesGroup("Sound Status") {
                ActionRow(status.title, subtitle: status.line).subtitleLines(3)
            })
        }

        let habits = PreferencesGroup("How You Listened")
        func fact(_ title: String, _ value: String) {
            habits.add(ActionRow(title).suffix(Label(value, "accent")))
        }
        if let day = recap.biggestDay {
            fact("Biggest day", "\(day.minutes) minutes, \(day.date.formatted(.dateTime.weekday(.wide).month(.wide).day()))")
        }
        fact("Longest streak", "\(recap.longestStreak) days in a row")
        if let hour = recap.favouriteHour { fact("Favourite hour", Recap.hourName(hour)) }
        if recap.skips > 0 { fact("Skipped early", "\(recap.skips.formatted()) songs") }
        body.append(habits)

        if let age = recap.listeningAge { body.append(listeningAge(age)) }

        if let place = recap.place {
            body.append(PreferencesGroup("Listening Place") {
                ActionRow(place.name, subtitle: place.reason).subtitleLines(2)
            })
        }
        if let book = recap.book {
            body.append(PreferencesGroup("Your Year as a Book") {
                ActionRow(book.title, subtitle: book.subtitle).subtitleLines(2)
            })
        }
        let twinSlot = Box.vertical(spacing: 0)
        body.append(twinSlot)

        if recap.months.count > 1 {
            let months = PreferencesGroup("Month by Month")
            for month in recap.months {
                months.add(ActionRow(Calendar.current.monthSymbols[month.month - 1], subtitle: month.artist)
                    .suffix(Label("\(month.minutes) min", "dim")))
            }
            body.append(months)
        }

        if let machine = recap.timeMachine {
            var notes: [String] = []
            if let constant = machine.constant { notes.append("\(constant.name) made your top five in \(constant.years) of these years.") }
            if let biggest = machine.biggest, biggest.minutes > recap.minutes {
                notes.append("Your biggest year was \(biggest.year): \(biggest.minutes.formatted()) minutes.")
            } else {
                notes.append("\(year) is your biggest year yet.")
            }
            let group = PreferencesGroup("Time Machine", description: notes.joined(separator: " "))
            for look in machine.years {
                let row = ActionRow(look.topArtist ?? "Nothing", subtitle: [look.topSong, "\(look.minutes.formatted()) minutes"]
                    .compactMap { $0 }.joined(separator: " · "))
                row.prefix(Label(String(look.year), "song-number"))
                group.add(row)
            }
            body.append(group)
        }

        let partySlot = Box.vertical(spacing: 24)
        body.append(partySlot)

        loadCompany(env, recap, fans: fanLabels, video: videoSlot, twin: twinSlot, party: partySlot)

        body.append(PreferencesGroup {
            ButtonRow("Play Your Top Songs", icon: "media-playback-start-symbolic", suggested: true) {
                Task { @MainActor in
                    if !(await app.playRecap(recap)) { env.toast("Couldn't reach the server for those songs") }
                }
            }
        })
    }

    /// A top list with its receipt: the first ten, the rest to twenty under them, and each
    /// one opening to its months, as Spotify's Listening Receipts.
    private static func receipt(_ body: Box, _ app: AppState, _ title: String, _ entries: [Recap.Entry], art: Bool,
                                detail: (Recap.Entry) -> String) {
        guard !entries.isEmpty else { return }
        let group = PreferencesGroup(title, description: entries.count >= 3 ? "Open one for its months." : nil)
        func row(_ place: Int, _ entry: Recap.Entry) -> Widget {
            let row = ExpanderRow(entry.name, subtitle: [entry.detail, detail(entry)].compactMap { $0 }.joined(separator: " · "))
            row.prefix(Label("\(place + 1)", "song-number"))
            if art {
                let artwork = ArtworkView(app, size: .thumb, side: 40, shape: .thumb)
                artwork.show(entry.coverArt, fallback: entry.name)
                row.prefix(artwork.root)
                row.keep(artwork)
            }
            let byMinutes = title == "Top Artists"
            let values = byMinutes ? entry.monthlyMinutes : entry.monthlyPlays
            let months = zip(Calendar.current.shortMonthSymbols, values).filter { $0.1 > 0 }
                .map { "\($0.0) \($0.1.formatted())" }.joined(separator: " · ")
            row.add(ActionRow(byMinutes ? "Minutes by month" : "Plays by month", subtitle: months).subtitleLines(3))
            if let first = entry.firstPlayed {
                row.add(ActionRow("First played").suffix(Label(first.formatted(.dateTime.month(.wide).day().year()), "dim")))
            }
            return row
        }
        for (place, entry) in entries.prefix(10).enumerated() { group.add(row(place, entry)) }
        if entries.count > 10 {
            let rest = ExpanderRow("\(11) to \(entries.count)", subtitle: "The rest of the receipt")
            for (place, entry) in entries.enumerated().dropFirst(10) { rest.add(row(place, entry)) }
            group.add(rest)
        }
        body.append(group)
    }

    /// The standings, the listeners like you and the artist's video, each into its place as it
    /// comes; a service that cannot answer leaves the places empty.
    private static func loadCompany(_ env: Env, _ recap: Recap, fans: [String: Label], video: Box, twin: Box, party: Box) {
        let app = env.app
        let alive = video.liveness
        Task { @MainActor in
            let client = SonicClient(configuration: app.sonic.configuration)
            let range = Recap.listenBrainzRange(for: recap.year)
            if let top = recap.artistCards.first, let song = top.topSong, app.video.isAvailable,
               let found = try? await app.video.client.match(artist: top.name, title: song, duration: nil).video {
                guard alive.isAlive else { return }
                let row = ActionRow(song, subtitle: "The one of theirs you played most, its video")
                row.suffix(Button("Watch", icon: "media-playback-start-symbolic", "pill") { app.video.watch(found) }.valign(GTK_ALIGN_CENTER))
                video.append(PreferencesGroup("A Video from \(top.name)") { row })
            }
            let cards = recap.artistCards.map { (name: $0.name, plays: $0.plays) }
            if let range, !cards.isEmpty, let ranked = try? await client.standing(cards, range: range) {
                guard alive.isAlive else { return }
                for standing in ranked {
                    guard let label = fans[standing.name.lowercased()],
                          let fan = Recap.FanStanding(topPercent: standing.topPercent, rank: standing.rank,
                                                      exact: standing.exact, listeners: standing.listeners) else { continue }
                    label.text = "\(fan.headline). \(fan.detail)."
                    label.visible(true)
                }
            }
            guard range != nil, !recap.artistPlays.isEmpty,
                  let company = try? await client.company(year: recap.year, artists: recap.artistPlays) else { return }
            guard alive.isAlive else { return }
            if let found = company.twin { twin.append(audioTwin(env, found)) }
            if let made = Recap.Party.make(recap, company: company) {
                for widget in wrappedParty(made) { party.append(widget) }
            }
        }
    }

    /// Spotify's Audio Twin: the listener whose year was most like yours, on ListenBrainz, and a
    /// song of theirs you have never played.
    private static func audioTwin(_ env: Env, _ twin: Recap.Listener) -> Widget {
        var facts: [String] = ["The listener on ListenBrainz whose year sounded most like yours."]
        if !twin.shared.isEmpty { facts.append("You both played \(Recap.list(twin.shared.prefix(3).map(\.name))).") }
        if let day = twin.weekday { facts.append("Listens most on \(day)s.") }
        if let all = twin.allTime { facts.append("\(all.formatted()) listens logged in all.") }
        let group = PreferencesGroup("Your Audio Twin")
        group.add(ActionRow(twin.alias, subtitle: facts.joined(separator: " ")).subtitleLines(4))
        if let gift = twin.gift {
            let row = ActionRow("A gift from your twin: \(gift.title)", subtitle: gift.inLibrary
                ? "\(gift.artist) · in your library, never played" : "\(gift.artist) · not in your library")
            if let id = gift.songID {
                row.suffix(Button(icon: "media-playback-start-symbolic", "flat", "circular") {
                    Task { @MainActor in
                        guard let song = try? await env.app.client.song(id: id) else {
                            env.toast("Couldn't reach the server for that song")
                            return
                        }
                        env.play([song], source: "From your Audio Twin")
                    }
                }.tooltip("Play \(gift.title)").valign(GTK_ALIGN_CENTER))
            }
            group.add(row)
        }
        return group
    }

    /// Spotify's Wrapped Party, with the listeners most like you on ListenBrainz for guests:
    /// the year side by side, the awards and the quiz.
    private static func wrappedParty(_ party: Recap.Party) -> [Widget] {
        let guests = PreferencesGroup("Your Wrapped Party", description: "You and the listeners most like you on ListenBrainz.")
        for guest in party.guests {
            guests.add(ActionRow(guest.name, subtitle: "\(guest.artists.formatted()) artists · most of all \(guest.topArtist)")
                .suffix(Label("\(guest.listens.formatted()) plays", guest.isYou ? "accent" : "dim")))
        }
        let awards = PreferencesGroup("Party Awards")
        for award in party.awards {
            awards.add(ActionRow(award.title, subtitle: award.why).suffix(Label(award.winner, "accent")))
        }
        var widgets: [Widget] = [guests, awards]
        if let quiz = party.quiz {
            let group = PreferencesGroup("Party Quiz", description: quiz.question)
            let answer = ActionRow("", subtitle: quiz.reveal).subtitleLines(2)
            let options = Box.horizontal(spacing: 6)
            let choices = ActionRow("Who was it?").suffix(options)
            for (index, option) in quiz.options.enumerated() {
                options.append(Button(option, "pill") {
                    answer.title = index == quiz.answer ? "Right!" : "Not quite"
                    group.remove(choices)
                    group.add(answer)
                })
            }
            group.add(choices)
            widgets.append(group)
        }
        return widgets
    }

    private static func tradingCard(_ app: AppState, _ card: Recap.ArtistCard, year: Int) -> (Widget, Label) {
        let artwork = ArtworkView(app, size: .full, side: 150, shape: .card)
        artwork.show(card.coverArt, fallback: card.name)
        // Held to a card's width, the words wrapping inside it: a wrapping label asks for its
        // whole text's width, and the cards took half the page each.
        func line(_ text: String, _ classes: [String], lines: Int32 = 3) -> Label {
            let label = Label(text).lines(lines).xalign(0)
            gtk_label_set_max_width_chars(label.widget.cast(), 1)
            for name in classes { gtk_widget_add_css_class(label.widget, name) }
            return label
        }
        let box = Box.vertical(spacing: 6) {
            line("#\(card.rank) · \(year)", ["caption", "dim"])
            artwork.root.halign(GTK_ALIGN_CENTER)
            line(card.name, ["title-3"], lines: 2)
            line("\(card.minutes.formatted()) minutes · \(card.plays.formatted()) plays", ["caption"])
            line("\(card.songs.formatted()) songs · \(Int((card.share * 100).rounded()))% of your year", ["caption", "dim"])
            if let song = card.topSong {
                line("Top song: \(song)", ["caption"], lines: 2)
            }
            line(card.standout, ["caption", "accent"])
        }
        // Filled in when the service says where you stand among their listeners.
        let fan = line("", ["caption"]).visible(false)
        box.append(fan)
        box.css("trading-card")
        box.size(width: 182)
        box.keep(artwork)
        return (box, fan)
    }

    /// Spotify's Listening Age, with last year's to guess against first when there is one.
    private static func listeningAge(_ age: Recap.ListeningAge) -> Widget {
        let group = PreferencesGroup("Listening Age")
        let answer = ActionRow("\(age.age)", subtitle: [
            "Mostly music from \(age.eraName).",
            age.changeLine ?? "Most of what you played came out around \(age.era), the music people tend to love at eighteen.",
        ].joined(separator: " ")).subtitleLines(3)
        guard let lastYear = age.lastYearAge, let change = age.change else {
            group.add(answer)
            return group
        }
        let question = ActionRow("Last year you were \(lastYear)", subtitle: "Older or younger this year?")
        func guess(_ title: String, _ picked: Recap.ListeningAge.Change) -> Widget {
            Button(title, "pill") {
                group.remove(question)
                answer.title = "\(age.age): \(picked == change ? "you called it" : "not quite")"
                group.add(answer)
            }.valign(GTK_ALIGN_CENTER)
        }
        question.suffix(Box.horizontal(spacing: 6) {
            guess("Younger", .younger)
            guess("Same", .same)
            guess("Older", .older)
        })
        group.add(question)
        return group
    }

    /// When a song was first played, as its line says it: "found May 2024", or a day this year.
    private static func foundLine(_ entry: Recap.Entry, _ recap: Recap) -> String? {
        guard let first = entry.firstPlayed else { return nil }
        if Calendar.current.component(.year, from: first) == recap.year {
            // A log that starts this year cannot say it was found then.
            guard recap.timeMachine != nil else { return nil }
            return "found \(first.formatted(.dateTime.month(.wide).day()))"
        }
        return "found \(first.formatted(.dateTime.month(.wide).year()))"
    }

    private static func artwork(_ app: AppState, _ id: String?, _ name: String, on row: ActionRow) {
        let artwork = ArtworkView(app, size: .thumb, side: 40, shape: .thumb)
        artwork.show(id, fallback: name)
        row.prefix(artwork.root)
        row.keep(artwork)
    }
}
