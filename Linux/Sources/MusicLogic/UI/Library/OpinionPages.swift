import CGtk
import Foundation

/// His scores, picks and notes (`Opinions`) on the desktop: the phone's `OpinionSheet`,
/// `OpinionRow`, `CompareView` and `RatingSections`, the GTK way.
@MainActor
enum OpinionViews {
    /// "8.7", or "Rate", in a line of text: his own in the accent colour. Opens the dialog.
    static func scoreButton(_ app: AppState, song: @escaping @MainActor () -> Song?) -> Button {
        let button = Button("Rate", "flat", "np-score")
        button.onClicked {
            guard let song = song() else { return }
            present(app, Opinions.Item(song: song))
        }
        button.observe {
            _ = app.opinions.generation
            guard let song = song() else { return }
            let score = app.opinions.score(of: song)
            button.label = score.map { glyph($0) } ?? "☆ Rate"
            button.setCSS("filled", score?.basis == .yours)
            button.tooltip(score.map(spoken) ?? "Rate and Note")
        }
        return button
    }

    /// A score in a line of text: a filled star for his own, a hollow one for a place or a guess.
    static func glyph(_ score: Opinions.Score) -> String {
        "\(score.basis == .yours ? "★" : "☆") \(score.text)"
    }

    static func spoken(_ score: Opinions.Score) -> String {
        "\(score.text) out of 10" + (score.basis == .yours ? "" : score.basis == .picks ? ", from picks" : ", a guess")
    }

    static func basis(_ score: Opinions.Score?, entry: Opinions.Ranking.Entry?, placed: Int) -> String {
        var parts: [String] = []
        switch score?.basis {
        case .yours?: parts.append("Your score")
        case .picks?: parts.append("Where your picks put it")
        case .guess?: parts.append("A guess from your listening and old stars")
        case .stars?: parts.append("A guess from its old stars")
        case nil: parts.append("No score yet")
        }
        if let entry, let rank = entry.rank {
            parts.append("#\(rank) of \(placed) by picks")
        } else if let entry, entry.games > 0 {
            parts.append("\(entry.games) of \(Opinions.Ranking.placedAt) picks to place it")
        }
        return parts.joined(separator: " · ")
    }

    /// An album's or an artist's score and note, as the pages' side panels are, with a way to
    /// rank its songs: the phone's `OpinionRow`.
    static func panel(_ env: Env, _ item: Opinions.Item, rank scope: RankScope,
                      serverStars: @escaping @MainActor () -> Int = { 0 }) -> Widget {
        let app = env.app
        let heading = Label("Your Score", "side-heading").xalign(0)
        let value = Label("", "title-2", "numeric").xalign(0)
        let note = Label("", "side-fact").xalign(0).wrap().maxWidthChars(30).lines(4).ellipsize()
        let rate = Button("Rate and Note", icon: "starred-symbolic", "flat") { present(app, item) }
        let rank = Button(item.about == .album ? "Rank Its Songs" : "Rank Their Songs", icon: "view-sort-descending-symbolic", "flat") {
            env.open(.rank(scope))
        }
        let panel = Box.vertical(spacing: 6) {
            heading
            value
            note
            rate.halign(GTK_ALIGN_START)
            rank.halign(GTK_ALIGN_START)
        }.css("glass", "side-panel")
        panel.observe {
            _ = app.opinions.generation
            let score = app.opinions.score(of: item, serverStars: serverStars())
            let words = app.opinions.note(item)
            value.text = score?.text ?? "No score yet"
            value.setCSS("accent", score?.basis == .yours)
            value.setCSS("dim-label", score?.basis != .yours)
            note.text = words ?? (score?.basis == .guess || score?.basis == .stars ? "A guess, until you rate it or picks place it." : "")
            note.isVisible = !note.text.isEmpty
        }
        return panel
    }

    // MARK: - The dialog

    /// A score from 0 to 10 in tenths and a note: the phone's sheet.
    static func present(_ app: AppState, _ item: Opinions.Item) {
        let opinions = app.opinions
        let current = opinions.score(of: item)
        let entry = item.about == .song ? opinions.entry(item) : nil
        let given = opinions.given(item)
        var value = given ?? current?.value ?? 5
        // A dialog opened on a guess saves nothing unless the score is moved.
        var isScoring = given != nil
        var dialog: OpaquePointer?

        let number = Label("", "title-1", "numeric", "score-number").xalign(0.5)
        let basis = Label("", "dim-label", "caption").wrap().justify(GTK_JUSTIFY_CENTER).xalign(0.5)
        let scale = Scale(min: 0, max: 10, step: 0.1, value: value).hexpand().marks([0, 2, 4, 6, 8, 10])
        func show() {
            // With no score yet, the slider's own number, dim until it is moved, as on the phone.
            number.text = isScoring ? Opinions.text(value) : (current?.text ?? Opinions.text(value))
            number.setCSS("accent", isScoring)
            number.setCSS("dim-label", !isScoring && current == nil)
            basis.text = isScoring ? "Your score"
                : current == nil ? "No score yet: move the slider"
                : OpinionViews.basis(current, entry: entry, placed: opinions.ranking.order.count)
        }
        func set(_ new: Double) {
            value = Opinions.tenth(new)
            isScoring = true
            if abs(scale.value - value) > 0.001 { scale.value = value }
            show()
        }
        scale.onUserChange { set($0) }
        let minus = Button(icon: "list-remove-symbolic", "circular") { set(value - 0.1) }.tooltip("A tenth lower")
        let plus = Button(icon: "list-add-symbolic", "circular") { set(value + 0.1) }.tooltip("A tenth higher")
        show()

        var suggestion: Widget?
        if let placed = entry?.score, let given, abs(placed - given) >= 1 {
            suggestion = Button("Your picks put it at \(Opinions.text(placed)): use that", "flat") { set(placed) }
                .halign(GTK_ALIGN_CENTER)
        }

        let note = TextView(text: opinions.note(item) ?? "")
        let noteBox = ScrolledWindow(note).size(height: 140).css("card", "note-box")

        func save() {
            if isScoring, value != opinions.given(item) { opinions.setScore(value, for: item) }
            opinions.setNote(note.text, for: item)
            if let dialog { Dialogs.close(dialog) }
        }
        let buttons = Box.horizontal(spacing: 8) {
            if given != nil {
                Button("Take Back Your Score", "destructive-action") {
                    opinions.setScore(nil, for: item)
                    opinions.setNote(note.text, for: item)
                    if let dialog { Dialogs.close(dialog) }
                }.tooltip("Picks, or a guess from your listening and old stars, give it a score again")
            }
            Spacer()
            Button("Cancel") { if let dialog { Dialogs.close(dialog) } }
            Button("Save", "suggested-action") { save() }
        }

        let content = Box.vertical(spacing: 14) {
            Box.vertical(spacing: 2) {
                Label(item.title, "heading").wrap().justify(GTK_JUSTIFY_CENTER).xalign(0.5)
                if let artist = item.artist, item.about != .artist {
                    Label(artist, "dim-label").ellipsize().xalign(0.5)
                }
            }
            number
            basis
            Box.horizontal(spacing: 10) {
                minus.valign(GTK_ALIGN_CENTER)
                scale
                plus.valign(GTK_ALIGN_CENTER)
            }
            suggestion
            Label("Your Note", "heading").xalign(0)
            noteBox
            buttons
        }.margin(horizontal: 18, vertical: 12)

        let title: String
        switch item.about {
        case .song: title = "Rate the Song"
        case .album: title = "Rate the Album"
        case .artist: title = "Rate the Artist"
        }
        dialog = Dialogs.sheet(title, content: content, width: 460, height: 480)
    }

    // MARK: - Stats

    /// Stats' scores and picks, refilled whenever an opinion changes: the phone's
    /// `RatingSections`, in the same place.
    static func statsBox(_ env: Env) -> Widget {
        let app = env.app
        let box = Box.vertical(spacing: 24)
        var shown = -1
        box.observe {
            let generation = app.opinions.generation
            guard generation != shown else { return }
            shown = generation
            box.removeAll()
            for group in groups(env, app.opinions.summary()) { box.append(group) }
        }
        return box
    }

    private static func groups(_ env: Env, _ summary: Opinions.Summary) -> [Widget] {
        let app = env.app
        var groups: [Widget] = []
        let scored = summary.yours + summary.fromPicks + summary.guessed
        let main = PreferencesGroup("Your Scores", description: "Scores run from 0 to 10 in tenths. A song's is yours if you gave it one; else where your picks put it, once it has \(Opinions.Ranking.placedAt); else a guess from what you have played and skipped this past month or two, its old stars and any picks it has.")
        let rank = ActionRow("Rank Songs", subtitle: "Two songs side by side: pick the better one", icon: "view-sort-descending-symbolic") {
            env.open(.rank(.all))
        }
        rank.chevron()
        main.add(rank)
        let counts = ActionRow("\(scored) songs with a score",
                               subtitle: "\(summary.yours) yours · \(summary.fromPicks) from picks · \(summary.guessed) guessed")
        if let average = summary.average { counts.suffix(Label("average \(Opinions.text(average))", "dim-label", "numeric")) }
        main.add(counts)
        main.add(ActionRow("\(summary.picks) picks, \(summary.lastWeek) this week",
                           subtitle: "\(summary.placed) songs placed" + (summary.notes > 0 ? " · \(summary.notes) note\(summary.notes == 1 ? "" : "s")" : "")))
        main.add(spread(summary.spread))
        groups.append(main)

        if !summary.top.isEmpty {
            let top = PreferencesGroup("Top by Your Picks")
            for row in summary.top.prefix(10) {
                let line = ActionRow(row.item.title, subtitle: row.item.artist) {
                    app.player.hear(Song(item: row.item))
                }
                line.prefix(Label("\(row.rank)", "song-number"))
                line.suffix(Label("\(Opinions.text(row.score)) · \(wins(row.wins)) of \(row.games)", "dim-label", "numeric"))
                top.add(line)
            }
            let all = ActionRow("The Whole Ranking") { env.open(.rank(.all)) }
            all.chevron()
            top.add(all)
            groups.append(top)
        }
        if !summary.disagreements.isEmpty {
            let group = PreferencesGroup("Your Score and Your Picks Disagree", description: "A point or more apart. Click one to look at its score again.")
            for row in summary.disagreements.prefix(6) {
                let line = ActionRow(row.item.title, subtitle: row.item.artist) { present(app, row.item) }
                line.suffix(Label("yours \(Opinions.text(row.yours)) · picks \(Opinions.text(row.picks))", "accent", "numeric"))
                group.add(line)
            }
            groups.append(group)
        }
        for (title, list, album) in [("Best-Scored Albums", summary.albums, true), ("Best-Scored Artists", summary.artists, false)]
            where !list.isEmpty {
            let group = PreferencesGroup(title, description: "By the average of their songs' scores, three songs or more.")
            for (index, entry) in list.prefix(5).enumerated() {
                let line = ActionRow(entry.title, subtitle: entry.artist) {
                    guard let id = entry.id else { return }
                    env.open(album ? Destination.album(AlbumRef(id: id, name: entry.title, artist: entry.artist))
                                   : Destination.artist(ArtistRef(id: id, name: entry.title)))
                }
                line.prefix(Label("\(index + 1)", "song-number"))
                line.suffix(Label("\(Opinions.text(entry.average)) · \(entry.songs) songs", "accent", "numeric"))
                group.add(line)
            }
            groups.append(group)
        }
        return groups
    }

    /// Songs at each whole score, 0 to 9 (10 with the 9s), as bars.
    private static func spread(_ counts: [Int]) -> Widget {
        let most = max(counts.max() ?? 0, 1)
        let bars = Box.horizontal(spacing: 4).homogeneous()
        for (score, count) in counts.enumerated() {
            let height = Int32(max(3, 70 * Double(count) / Double(most)))
            let bar = Box.vertical {}.css("score-bar").size(height: height).valign(GTK_ALIGN_END)
            bar.setCSS("empty", count == 0)
            bars.append(Box.vertical(spacing: 3) {
                Label(count > 0 ? "\(count)" : "", "caption", "dim-label", "numeric")
                bar
                Label("\(score)", "caption", "dim-label", "numeric")
            }.valign(GTK_ALIGN_END))
        }
        return bars.size(height: 110).margin(horizontal: 12, vertical: 10)
    }

    static func wins(_ wins: Double) -> String {
        wins == wins.rounded() ? "\(Int(wins))" : String(format: "%.1f", wins)
    }
}

/// Two songs side by side, the better one picked, and the ranking the picks make: the phone's
/// `CompareView`. Only ever opened by hand; both songs can be heard while choosing, the queue
/// after them as it was, and moving between them counts as no skip (`isComparing`).
@MainActor
enum ComparePage {
    private final class State {
        var source: Opinions.Source
        var songs: [Song] = []
        var pair: (Opinions.Item, Opinions.Item)?
        var made: [(id: String, pair: (Opinions.Item, Opinions.Item))] = []
        var showsRanking = false

        init(source: Opinions.Source) { self.source = source }
    }

    static func make(_ env: Env, scope: RankScope) -> NavigationPage {
        let app = env.app
        let opinions = app.opinions
        let player = app.player
        let state: State
        let sources: [Opinions.Source]
        let title: String
        switch scope {
        case .all:
            state = State(source: .close); sources = [.close, .played, .queue]; title = "Rank Songs"
        case let .album(album):
            state = State(source: .album); sources = [.album, .close, .played, .queue]; title = album.name
        case let .artist(artist):
            state = State(source: .artist); sources = [.artist, .close, .played, .queue]; title = artist.name
        case .queue:
            state = State(source: .queue); sources = [.close, .played, .queue]; title = "Rank Against the Queue"
        }

        let picking = Box.vertical(spacing: 18)
        let ranking = Box.vertical(spacing: 18)
        let stack = Stack().add(picking, name: "pick").add(ranking, name: "ranking")

        let undo = Button(icon: "edit-undo-symbolic", "flat").tooltip("Undo the last pick")
        undo.isSensitive = false
        // Where the pairs come from, as the phone's menu: one row of buttons, there being room.
        let sourceRow = Box.horizontal().css("linked").halign(GTK_ALIGN_CENTER)
        var firstSource: ToggleButton?
        for option in sources {
            let toggle = ToggleButton(option.title)
            if let firstSource { toggle.group(with: firstSource) } else { firstSource = toggle }
            toggle.isActive = option == state.source
            sourceRow.append(toggle)
            Signal.connect(toggle.widget, "toggled") {
                guard toggle.isActive, state.source != option else { return }
                state.source = option
                next()
            }
        }

        func card(_ item: Opinions.Item, wins result: Opinions.Result) -> Widget {
            let artwork = ArtworkView(app, size: .card, side: 220, shape: .card)
            artwork.show(item.coverArt, fallback: item.album ?? item.title)
            let play = Button(icon: "media-playback-start-symbolic", "circular", "osd") { player.hear(Song(item: item)) }
            let ahead = Button("+30s", "flat") { player.skip(by: 30) }.tooltip("Thirty seconds on")
            play.observe {
                let playing = player.currentSong?.id == item.id
                play.icon = playing && player.isPlaying ? "media-playback-pause-symbolic" : "media-playback-start-symbolic"
                play.tooltip(playing && player.isPlaying ? "Pause" : "Play “\(item.title)”")
                ahead.isVisible = playing
            }
            return Box.vertical(spacing: 8) {
                artwork.root.halign(GTK_ALIGN_CENTER)
                Box.horizontal(spacing: 6) { play; ahead }.halign(GTK_ALIGN_CENTER)
                Label(item.title, "heading").wrap().justify(GTK_JUSTIFY_CENTER).lines(2).ellipsize().xalign(0.5)
                Label(item.artist ?? "", "dim-label").ellipsize().xalign(0.5)
                Button("This One", "suggested-action", "pill") { choose(result) }.halign(GTK_ALIGN_CENTER)
            }.hexpand()
        }

        func choose(_ result: Opinions.Result) {
            guard let pair = state.pair else { return }
            let id = opinions.pick(pair.0, pair.1, result, from: state.source)
            state.made.append((id, pair))
            undo.isSensitive = true
            next()
        }
        undo.onClicked {
            guard let last = state.made.popLast() else { return }
            opinions.unpick(last.id)
            undo.isSensitive = !state.made.isEmpty
            state.pair = last.pair
            showPair()
        }

        func showPair() {
            picking.removeAll()
            guard let pair = state.pair else {
                let why: String
                switch state.source {
                case .queue: why = "Put some songs in the queue first."
                case .played: why = "Songs show up here once you have played them a few times."
                case .close: why = "Songs with a score show up here: rate a few, or pick from the most played."
                case .album, .artist: why = "Not enough songs here to compare."
                }
                picking.append(StatusPage(icon: "view-sort-descending-symbolic", title: "Nothing to Compare", description: why))
                return
            }
            let picks = opinions.ledger.picks.filter { $0.result != .skip }.count
            let placed = opinions.ranking.order.count
            picking.append(Label("Which is better?", "title-3").halign(GTK_ALIGN_CENTER))
            picking.append(Box.horizontal(spacing: 24) {
                card(pair.0, wins: .a)
                card(pair.1, wins: .b)
            }.homogeneous())
            picking.append(Box.horizontal(spacing: 12) {
                Button("About the Same") { choose(.tie) }
                Button("Can't Say") { choose(.skip) }
            }.halign(GTK_ALIGN_CENTER))
            picking.append(Label("\(picks) pick\(picks == 1 ? "" : "s") · \(placed) song\(placed == 1 ? "" : "s") placed · from \(state.source.title.lowercased())",
                                 "dim-label", "caption").halign(GTK_ALIGN_CENTER))
        }

        func next() {
            let queue = player.queue
            let first = state.source == .queue ? queue.current.map(Opinions.Item.init(song:)) : nil
            let pool: [Opinions.Item]
            switch state.source {
            case .album, .artist: pool = opinions.pool(state.source, songs: state.songs)
            case .queue: pool = opinions.pool(.queue, songs: Array((queue.upNext + queue.earlier).prefix(500)))
            case .close, .played: pool = opinions.pool(state.source)
            }
            state.pair = opinions.nextPair(from: pool, first: first)
            showPair()
        }

        func showRanking() {
            ranking.removeAll()
            let all = opinions.ranked
            let here: Set<Opinions.Subject>? = state.songs.isEmpty ? nil : Set(state.songs.map { Opinions.Item(song: $0).subject })
            let shown = here.map { subjects in all.filter { subjects.contains($0.item.subject) } } ?? all
            let waiting = here.map { subjects in
                state.songs.map(Opinions.Item.init(song:)).filter {
                    subjects.contains($0.subject) && opinions.ranking.score(of: $0.subject) == nil
                }
            } ?? []
            if shown.isEmpty && waiting.isEmpty {
                ranking.append(StatusPage(icon: "view-sort-descending-symbolic", title: "No Ranking Yet",
                                          description: "Pick between songs to rank them: a song is placed after \(Opinions.Ranking.placedAt) picks."))
                return
            }
            func line(_ item: Opinions.Item, place: Int?) -> Widget {
                let entry = opinions.ranking.entry(item.subject)
                let song = Song(item: item)
                let row = ActionRow(item.title, subtitle: item.artist) { player.hear(song) }
                let artwork = ArtworkView(app, size: .thumb, side: 37, shape: .thumb)
                artwork.show(item.coverArt, fallback: item.album ?? item.title)
                // Each prefix goes in front of the last: the cover, then the place before it.
                row.prefix(artwork.root)
                row.prefix(Label(place.map { "\($0)" } ?? "–", "song-number"))
                // A placed song shows where its picks put it, even one he gave a score himself.
                var text = entry?.score.map(Opinions.text) ?? opinions.score(of: item)?.text ?? ""
                if let entry, entry.games > 0 { text += "  \(OpinionViews.wins(entry.wins)) of \(entry.games)" }
                row.suffix(Label(text, "dim-label", "numeric"))
                row.suffix(MenuButton(icon: "view-more-symbolic", "flat") { Menus.song(env, song) }.valign(GTK_ALIGN_CENTER))
                return row
            }
            if !shown.isEmpty {
                let group = PreferencesGroup(description: "A song is placed after \(Opinions.Ranking.placedAt) picks. Its score here is where its picks put it; one you gave it yourself comes first everywhere else.")
                for (index, row) in shown.prefix(1_000).enumerated() {
                    group.add(line(row.item, place: here == nil ? (row.entry.rank ?? index + 1) : index + 1))
                }
                ranking.append(group)
            }
            if !waiting.isEmpty {
                let group = PreferencesGroup("Not Placed Yet")
                for item in waiting { group.add(line(item, place: nil)) }
                ranking.append(group)
            }
        }

        let pick = ToggleButton("Pick")
        let ranked = ToggleButton("Ranking")
        ranked.group(with: pick)
        pick.isActive = true
        Signal.connect(ranked.widget, "toggled") {
            state.showsRanking = ranked.isActive
            stack.visibleName = ranked.isActive ? "ranking" : "pick"
            undo.isVisible = !ranked.isActive
            sourceRow.isVisible = !ranked.isActive
            if ranked.isActive { showRanking() }
        }
        let switcher = Box.horizontal { pick; ranked }.css("linked").halign(GTK_ALIGN_CENTER)

        let body = Box.vertical(spacing: 18) {
            switcher
            sourceRow
            stack
        }.margin(horizontal: 12, vertical: 12)

        let page = Page.make(title, content: body, clamp: 900) { bar in
            bar.end(undo)
        }
        page.onShown { player.isComparing = true }
        page.onHidden { player.isComparing = false }
        player.isComparing = true

        let alive = body.liveness
        Task { @MainActor in
            switch scope {
            case let .album(album):
                state.songs = (try? await app.client.albumDetail(id: album.id).songs) ?? []
            case let .artist(artist):
                state.songs = (try? await app.client.artistSongs(id: artist.id)) ?? []
            case .all, .queue:
                break
            }
            guard alive.isAlive else { return }
            next()
            // Picks made on another device since the last sync.
            await opinions.sync()
        }
        showPair()
        return page
    }
}
