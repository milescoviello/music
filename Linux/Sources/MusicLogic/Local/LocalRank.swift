import Foundation

/// Rank Songs for the terminal: the same pairs from the same pools as the window's
/// `ComparePage`, a pair held until it is picked so asking for the page again shows it
/// again, the picks made here kept for Undo, and either song heard without it counting as
/// a skip.
@MainActor
enum LocalRank {
    private final class State {
        var source: Opinions.Source
        var songs: [Song] = []
        var pair: (Opinions.Item, Opinions.Item)?
        var made: [(id: String, pair: (Opinions.Item, Opinions.Item))] = []
        init(source: Opinions.Source) { self.source = source }
    }

    /// One per scope: "all", "album/<id>", "artist/<id>", "queue".
    private static var states: [String: State] = [:]

    static func wins(_ value: Double) -> String {
        value == value.rounded() ? String(Int(value)) : String(format: "%.1f", value)
    }

    private static func scope(_ route: Route) -> (key: String, sources: [Opinions.Source], first: Opinions.Source) {
        if let album = route.query["album"] { return ("album/\(album)", [.album, .close, .played, .queue], .album) }
        if let artist = route.query["artist"] { return ("artist/\(artist)", [.artist, .close, .played, .queue], .artist) }
        if route.query["queue"] != nil { return ("queue", [.close, .played, .queue], .queue) }
        return ("all", [.close, .played, .queue], .close)
    }

    private static func state(_ app: AppState, _ route: Route) async -> (State, [Opinions.Source], String) {
        let (key, sources, first) = scope(route)
        if let state = states[key] { return (state, sources, key) }
        let state = State(source: first)
        if let album = route.query["album"] {
            state.songs = (try? await app.client.albumDetail(id: album).songs) ?? []
        } else if let artist = route.query["artist"] {
            state.songs = (try? await app.client.artistSongs(id: artist)) ?? []
        }
        states[key] = state
        return (state, sources, key)
    }

    private static func next(_ app: AppState, _ state: State) {
        let opinions = app.opinions
        let queue = app.player.queue
        let first = state.source == .queue ? queue.current.map(Opinions.Item.init(song:)) : nil
        let pool: [Opinions.Item]
        switch state.source {
        case .album, .artist: pool = opinions.pool(state.source, songs: state.songs)
        case .queue: pool = opinions.pool(.queue, songs: Array((queue.upNext + queue.earlier).prefix(500)))
        case .close, .played: pool = opinions.pool(state.source)
        }
        state.pair = opinions.nextPair(from: pool, first: first)
    }

    static func page(_ app: AppState, _ route: Route) async -> LocalPage {
        let (state, sources, key) = await state(app, route)
        let opinions = app.opinions
        if let source = route.query["source"].flatMap(Opinions.Source.init(rawValue:)), source != state.source {
            state.source = source
            state.pair = nil
        }
        app.player.isComparing = true
        var page = LocalPage(route: route.text, title: "Rank Songs")
        if route.query["album"] != nil, let name = state.songs.first?.album { page.title = name }
        if let artist = state.songs.first?.artist, route.query["artist"] != nil { page.title = artist }
        if route.query["queue"] != nil { page.title = "Rank Against the Queue" }
        page.actions = sources.map { source in
            var chosen = route
            chosen.query["source"] = source.rawValue
            chosen.query["tab"] = nil
            return LocalAction("From \(source.title)", "open", ["route": .string(chosen.text)], checked: source == state.source)
        }
        var ranking = route
        ranking.query["tab"] = "ranking"
        var picking = route
        picking.query["tab"] = nil

        if route.query["tab"] == "ranking" {
            page.actions.insert(LocalAction("Pick", "open", ["route": .string(picking.text)]), at: 0)
            let all = opinions.ranked
            let here: Set<Opinions.Subject>? = state.songs.isEmpty ? nil : Set(state.songs.map { Opinions.Item(song: $0).subject })
            let shown = all.filter { here?.contains($0.item.subject) ?? true }
            LocalAPI.remember(shown.map { Song(item: $0.item) }, as: "rank/\(key)/ranking")
            page.sections.append(LocalSection(title: "Ranking", rows: shown.enumerated().map { index, entry in
                LocalRow(title: "\(entry.entry.rank ?? index + 1)  \(entry.item.title)", subtitle: entry.item.artist,
                         detail: "\(entry.entry.score.map(Opinions.text) ?? "") · \(wins(entry.entry.wins)) of \(entry.entry.games)",
                         art: entry.item.coverArt,
                         do: LocalAction("Play", "playList", ["list": .string("rank/\(key)/ranking"), "index": .of(index), "only": true]),
                         item: LocalItem(kind: "song", id: entry.item.id, title: entry.item.title, artist: entry.item.artist, albumID: entry.item.albumID),
                         list: "rank/\(key)/ranking", index: index)
            }, footer: "A song is placed after \(Opinions.Ranking.placedAt) picks. Its score here is where its picks put it; one you gave it yourself comes first everywhere else."))
            let unplaced = (state.songs.isEmpty ? [] : state.songs).filter { opinions.ranking.score(of: Opinions.Item(song: $0).subject) == nil }
            if !unplaced.isEmpty {
                page.sections.append(LocalSection(title: "Not Placed Yet", rows: LocalRows.songs(unplaced, list: "rank/\(key)/unplaced", app: app) { song in
                    let games = opinions.ranking.games(of: Opinions.Item(song: song).subject)
                    return "\(games) of \(Opinions.Ranking.placedAt)"
                }))
            }
            if shown.isEmpty { page.empty = "No Ranking Yet. Songs are placed once they have been picked \(Opinions.Ranking.placedAt) times." }
            return page
        }

        page.actions.insert(LocalAction("Ranking", "open", ["route": .string(ranking.text)]), at: 0)
        if state.pair == nil { next(app, state) }
        guard let pair = state.pair else {
            switch state.source {
            case .queue: page.empty = "Nothing to Compare. Put some songs in the queue first."
            case .close: page.empty = "Nothing to Compare. Songs with a score show up here: rate a few, or pick from the most played."
            case .album, .artist: page.empty = "Nothing to Compare. Not enough songs here to compare."
            case .played: page.empty = "Nothing to Compare. Songs show up here once you have played them a few times."
            }
            return page
        }
        let args: [String: JSON] = ["scope": .string(key)]
        func card(_ item: Opinions.Item, side: String) -> LocalRow {
            let entry = opinions.ranking.entry(item.subject)
            let score = opinions.score(of: item)
            var detail: [String] = []
            if let score { detail.append(score.text) }
            if let entry, entry.games > 0 { detail.append("\(wins(entry.wins)) of \(entry.games)") }
            let playing = app.player.currentSong.map { Opinions.Item(song: $0).subject == item.subject } ?? false
            return LocalRow(title: item.title, subtitle: item.artist, detail: detail.joined(separator: " · "), art: item.coverArt,
                            do: LocalAction("This One", "pick", args.merging(["result": .string(side)]) { $1 }),
                            item: LocalItem(kind: "song", id: item.id, title: item.title, artist: item.artist, albumID: item.albumID, art: item.coverArt),
                            marks: playing ? ["playing"] : nil)
        }
        page.sections.append(LocalSection(title: "Which is better?", style: .shelf, rows: [card(pair.0, side: "a"), card(pair.1, side: "b")],
                                          actions: [
                                              LocalAction("Hear the First", "hear", args.merging(["side": "a"]) { $1 }),
                                              LocalAction("Hear the Second", "hear", args.merging(["side": "b"]) { $1 }),
                                              LocalAction("Thirty Seconds On", "transport", ["what": "skip", "value": 30]),
                                              LocalAction("About the Same", "pick", args.merging(["result": "tie"]) { $1 }),
                                              LocalAction("Can't Say", "pick", args.merging(["result": "skip"]) { $1 }),
                                              LocalAction("Undo the Last Pick", "unpick", args),
                                          ]))
        let picks = opinions.ledger.picks.filter { $0.result != .skip }.count
        page.subtitle = "\(picks) picks · \(opinions.ranking.order.count) songs placed · from \(state.source.title.lowercased())"
        return page
    }

    static func perform(_ name: String, _ ask: JSON, app: AppState) async -> LocalDone? {
        switch name {
        case "pick", "unpick", "hear":
            break
        case "rankDone":
            app.player.isComparing = false
            return .done
        default:
            return nil
        }
        guard let key = ask["scope"]?.string, let state = states[key] else { return .failed("Open Rank Songs again") }
        switch name {
        case "pick":
            guard let pair = state.pair, let result = Opinions.Result(rawValue: ask["result"]?.string ?? "") else {
                return .failed("No pair to pick from")
            }
            let id = app.opinions.pick(pair.0, pair.1, result, from: state.source)
            state.made.append((id, pair))
            next(app, state)
            return .done
        case "unpick":
            guard let last = state.made.popLast() else { return .failed("Nothing to undo") }
            app.opinions.unpick(last.id)
            state.pair = last.pair
            return .said("Undid the last pick")
        default:
            guard let pair = state.pair else { return .failed("No pair") }
            let item = ask["side"]?.string == "b" ? pair.1 : pair.0
            app.player.isComparing = true
            app.player.hear(Song(item: item))
            return .done
        }
    }
}
