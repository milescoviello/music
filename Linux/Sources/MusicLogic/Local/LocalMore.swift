import Foundation

/// The pages beyond the library: now playing, the queue, devices, a score and a note, Rank
/// Songs and Your Scores. History and stats, lyrics, requests and settings have files of
/// their own.
@MainActor
enum LocalMorePages {
    static func page(_ route: Route, app: AppState, ask: JSON) async -> LocalPage? {
        switch route.head {
        case "now": return now(app)
        case "queue": return queue(app)
        case "devices": return devices(app)
        case "rate": return await rate(app, kind: route.part(1) ?? "song", id: route.part(2) ?? "")
        case "rank": return await LocalRank.page(app, route)
        case "scores": return scores(app)
        case "about": return await aboutSong(app, id: route.part(1) ?? "")
        case "adventure": return await adventure(app, from: route.part(1) ?? "", query: route.query["q"])
        default:
            if let page = await LocalHistoryPages.page(route, app: app) { return page }
            if let page = await LocalRequestPages.page(route, app: app) { return page }
            if let page = await LocalSettingsPages.page(route, app: app) { return page }
            if let page = await LocalLyrics.page(route, app: app) { return page }
            return nil
        }
    }

    /// A Sonic `SongAbout` as a section: what it is about, and where that came from.
    static func about(_ about: SongAbout, title: String) -> LocalSection {
        var parts: [String] = []
        if let summary = about.summary?.text, !summary.isEmpty { parts.append(summary) }
        for section in about.sections { parts.append("\(section.heading) (\(section.source))\n\(section.text)") }
        let sources = about.links.map(\.name)
        return LocalSection(title: title, style: .text, text: parts.joined(separator: "\n\n"),
                            footer: sources.isEmpty ? nil : "Sources: " + sources.joined(separator: ", "))
    }

    // MARK: - Now playing

    static func now(_ app: AppState) -> LocalPage {
        let player = app.player
        guard let song = player.currentSong else {
            return LocalPage(route: "now", title: "Now Playing", empty: "Nothing playing. Pick something from Home, Library or Search.")
        }
        var page = LocalPage(route: "now", title: song.title, subtitle: [song.artist, song.album].compactMap { $0 }.joined(separator: " · "),
                             art: song.coverArt, item: LocalRows.item(song))
        let queue = player.queue
        var facts: [LocalRow] = []
        if !queue.sourceDescription.isEmpty { facts.append(LocalRow(title: "Playing From", detail: queue.sourceDescription)) }
        facts.append(LocalRow(title: "Quality", detail: NowPlaying.quality(app, song)))
        if let score = app.opinions.score(of: song) {
            facts.append(LocalRow(title: "Score", detail: score.text, open: Route("rate", "song", song.id).text,
                                  marks: [score.basis == .yours ? "yours" : score.basis == .picks ? "picks" : "guess"]))
        }
        var status: [String] = []
        if app.downloads.isDownloaded(song.id) { status.append("Downloaded") }
        if let count = song.playCount, count > 0 { status.append("\(count) \(count == 1 ? "play" : "plays")") }
        if queue.order.count > 1 { status.append("\(queue.position + 1) of \(queue.order.count)") }
        if let dj = app.guestDJ.dj { status.append("Guest DJ: \(dj.name)") }
        if player.speed != 1 { status.append(String(format: "%.1f×", player.speed)) }
        if let timer = app.sleepTimer.label { status.append("Sleep: \(timer)") }
        if !status.isEmpty { facts.append(LocalRow(title: "Status", detail: status.joined(separator: " · "))) }
        page.sections.append(LocalSection(style: .facts, rows: facts))

        let starred = app.userState.isStarred(song)
        page.actions = [
            LocalAction(player.isPlaying ? "Pause" : "Play", "transport", ["what": "toggle"]),
            LocalAction("Previous", "transport", ["what": "previous"]),
            LocalAction("Next", "transport", ["what": "next"]),
            LocalAction("Start Over", "transport", ["what": "startOver"]),
            LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                        ["kind": "song", "id": .string(song.id), "on": .bool(!starred)], checked: starred),
            LocalAction(queue.isShuffled ? "Shuffle Off" : "Shuffle On", "transport", ["what": "shuffle"], checked: queue.isShuffled),
            LocalAction("Repeat: \(repeatName(queue.repeatMode))", "transport", ["what": "repeat"], checked: queue.repeatMode != .off),
            LocalAction(player.speed == 1 ? "Playback Speed" : String(format: "Playback Speed — %.1f×", player.speed), "speed",
                        ask: "choice", prompt: "Playback Speed",
                        choices: stride(from: 5, through: 20, by: 1).map { LocalChoice(label: String(format: "%.1f×", Double($0) / 10), value: .number(Double($0) / 10)) }),
            LocalAction(app.sleepTimer.label.map { "Sleep Timer — \($0)" } ?? "Sleep Timer", "sleep", ask: "choice", prompt: "Sleep Timer",
                        choices: sleepChoices(app)),
            LocalAction(app.guestDJ.dj.map { "Guest DJ — \($0.name)" } ?? "Guest DJ", "guestDJ", ask: "choice", prompt: "Guest DJ",
                        choices: [LocalChoice(label: "Off", value: "off")] + GuestDJ.allCases.map { LocalChoice(label: $0.name, value: .string($0.rawValue)) }),
            LocalAction("Rate and Note…", "open", ["route": .string(Route("rate", "song", song.id).text)]),
            LocalAction("About This Song", "open", ["route": .string(Route("about", song.id).text)]),
            LocalAction("Lyrics", "open", ["route": "lyrics"]),
            LocalAction("Show Similar Tracks", "open", ["route": .string(Route("similar", song.id).text)]),
            LocalAction("Sonic Adventure…", "open", ["route": .string(Route("adventure", song.id).text)]),
            LocalAction("Rank Against the Queue", "open", ["route": "rank?queue=1"]),
            LocalAction("Start Radio", "radio", ["song": .string(song.id)]),
        ] + LocalMenus.navigation(song) + [
            LocalAction("Save Play Queue as Playlist…", "saveQueue", ["text": .string(queue.sourceDescription)], ask: "text", prompt: "Playlist name"),
            LocalAction("Clear Play Queue", "clearQueue", ask: "confirm", prompt: "Clear the play queue? The track playing keeps playing.",
                        destructive: true),
        ]
        if app.video.isAvailable {
            page.actions.append(LocalAction("Watch in the Window", "window", ["route": "video"]))
            page.actions.append(LocalAction("Change Video…", "open", ["route": .string(Route("videos", query: ["song": song.id]).text)]))
        }
        page.actions.append(LocalAction("Spectrum", "open", ["route": "spectrum"]))
        return page
    }

    static func repeatName(_ mode: RepeatMode) -> String {
        switch mode {
        case .off: return "Off"
        case .all: return "All"
        case .one: return "One"
        }
    }

    static func sleepChoices(_ app: AppState) -> [LocalChoice] {
        var choices: [LocalChoice] = []
        if app.sleepTimer.isArmed { choices.append(LocalChoice(label: "Turn Off", value: "off")) }
        for minutes in SleepTimer.minuteOptions {
            choices.append(LocalChoice(label: minutes == 60 ? "1 Hour" : "\(minutes) Minutes", value: .of(minutes)))
        }
        choices.append(LocalChoice(label: "End of Track", value: "track"))
        if app.player.currentSong?.albumId != nil { choices.append(LocalChoice(label: "End of Album", value: "album")) }
        return choices
    }

    // MARK: - The queue

    static let queueLimit = 200

    static func queue(_ app: AppState) -> LocalPage {
        let player = app.player
        let queue = player.queue
        var page = LocalPage(route: "queue", title: "Queue", subtitle: queue.sourceDescription.isEmpty ? nil : "Playing from \(queue.sourceDescription)")
        func row(_ orderIndex: Int, marks extra: [String] = []) -> LocalRow {
            let song = queue.tracks[queue.order[orderIndex]]
            var row = LocalRows.songs([song], list: "queue/one", app: app)[0]
            row.list = "queue"
            row.index = orderIndex
            row.do = LocalAction("Play Now", "queueJump", ["index": .of(orderIndex)])
            if app.guestDJ.isPick(song) { row.marks = (row.marks ?? []) + ["dj"] }
            if !extra.isEmpty { row.marks = (row.marks ?? []) + extra }
            return row
        }
        let end = min(queue.position, queue.order.count)
        let earlier = max(0, end - queueLimit)..<max(0, end)
        if !earlier.isEmpty {
            page.sections.append(LocalSection(title: "Back To", rows: earlier.reversed().map { row($0) }))
        }
        if queue.order.indices.contains(queue.position) {
            page.sections.append(LocalSection(title: "Now Playing", rows: [row(queue.position, marks: ["playing"])]))
        }
        let start = queue.position + 1
        let upcoming = start < queue.order.count ? start..<min(queue.order.count, start + queueLimit) : 0..<0
        page.sections.append(LocalSection(title: "Up Next", rows: upcoming.map { row($0) },
                                          footer: upcoming.isEmpty ? "Nothing queued" : nil))
        let autoplay = app.autoplay
        if autoplay.isActive, !autoplay.options.isEmpty {
            var rows = autoplay.options.map { option in
                LocalRow(title: option.title, subtitle: option.subtitle, art: option.coverArt,
                         do: LocalAction("Choose", "autoplayChoose", ["choice": .of(option.choice.rawValue)]),
                         marks: autoplay.selected == option.choice ? ["selected"] : nil)
            }
            if !autoplay.upcoming.isEmpty {
                LocalAPI.remember(autoplay.upcoming, as: "autoplay")
                rows += autoplay.upcoming.enumerated().map { index, song in
                    var row = LocalRows.songs([song], list: "autoplay/one", app: app)[0]
                    row.do = LocalAction("Play from Here", "autoplayPlay", ["index": .of(index)])
                    row.marks = (row.marks ?? []) + ["autoplay"]
                    return row
                }
            }
            page.sections.append(LocalSection(title: "Autoplay", rows: rows))
        }
        page.actions = [
            LocalAction("Clear Play Queue", "clearQueue", ask: "confirm", prompt: "Clear the play queue? The track playing keeps playing.",
                        destructive: true),
            LocalAction("Save Play Queue as Playlist…", "saveQueue", ["text": .string(queue.sourceDescription)], ask: "text", prompt: "Playlist name"),
            LocalAction("Related", "open", ["route": .string(player.currentSong.map { Route("related", $0.id).text } ?? "related")]),
        ]
        if queue.isEmpty { page.empty = "Nothing queued" }
        return page
    }

    // MARK: - Devices

    static func devices(_ app: AppState) -> LocalPage {
        var page = LocalPage(route: "devices", title: "Play On")
        guard let players = PlayOn.players else {
            page.empty = "Play On isn't available here."
            return page
        }
        players.startBrowsing()
        let session = players.session
        var rows: [LocalRow] = [LocalRow(
            title: "This Computer", detail: session == nil ? "Playing here now" : nil,
            do: session == nil ? nil : LocalAction("Play Here", "playHere", ask: app.player.hasQueue ? "choice" : nil, prompt: "Play Here",
                                                   choices: [LocalChoice(label: "Move What's Playing Here", value: true),
                                                             LocalChoice(label: "Play Here Separately", value: false)]),
            item: LocalItem(kind: "device", id: "here", title: "This Computer"), marks: session == nil ? ["playing"] : nil
        )]
        for computer in players.computers {
            let isCurrent = session?.computer.id == computer.id
            var detail: String?
            if isCurrent, let session {
                switch session.status {
                case .connecting: detail = "Connecting…"
                case .connected: detail = players.playsFromAnotherServer ? "Signed in to a different server" : "Playing here now"
                case .reconnecting: detail = "Reconnecting…"
                case .unreachable: detail = "Can't be reached"
                }
            } else if computer.isPaired {
                let nearby = players.nearby.contains(computer.id)
                detail = nearby ? "Paired" : "Paired, not seen on this network"
            } else {
                detail = players.nearby.contains(computer.id) ? "On this network: choose it to connect" : "Choose it to connect"
            }
            let moving = app.player.hasQueue && session == nil
            rows.append(LocalRow(
                title: computer.name, detail: detail,
                do: isCurrent ? nil : LocalAction("Play on \(computer.name)", "playOn", ["device": .string(computer.id)],
                                                  ask: moving ? "choice" : nil, prompt: "Play on \(computer.name)",
                                                  choices: [LocalChoice(label: "Move What's Playing", value: true),
                                                            LocalChoice(label: "Just Control It", value: false)]),
                item: LocalItem(kind: "device", id: computer.id, title: computer.name), marks: isCurrent ? ["playing"] : nil
            ))
        }
        page.sections.append(LocalSection(rows: rows, footer: players.problem))
        page.actions = [
            LocalAction("Add by Address…", "addComputer", ask: "text", prompt: "Its address is in Settings → Remote Control on that computer."),
            LocalAction("Remote Control Settings", "open", ["route": "settings/remote"]),
        ]
        if let pairing = players.pairing {
            page.banner = "Type the code \(pairing.name) is showing"
            page.actions.insert(LocalAction("Enter the Code", "pairCode", ask: "text", prompt: "The code \(pairing.name) shows"), at: 0)
        }
        return page
    }

    // MARK: - A score and a note

    static func opinionItem(_ app: AppState, kind: String, id: String) async -> Opinions.Item? {
        switch kind {
        case "album":
            guard let detail = try? await app.client.albumDetail(id: id) else { return nil }
            return Opinions.Item(album: AlbumRef(id: id, name: detail.name, artist: detail.artist, coverArt: detail.coverArt))
        case "artist":
            guard let detail = try? await app.client.artistDetail(id: id) else { return nil }
            return Opinions.Item(artist: ArtistRef(id: id, name: detail.name, coverArt: detail.coverArt))
        default:
            guard let song = await LocalAPI.songs([id], app: app).first else { return nil }
            return Opinions.Item(song: song)
        }
    }

    static func rate(_ app: AppState, kind: String, id: String) async -> LocalPage {
        let route = Route("rate", kind, id).text
        guard let item = await opinionItem(app, kind: kind, id: id) else {
            return LocalPage(route: route, title: "Rate", empty: "Couldn't find that.")
        }
        let opinions = app.opinions
        let score = opinions.score(of: item)
        let given = opinions.given(item)
        let entry = opinions.entry(item)
        var page = LocalPage(route: route, title: kind == "album" ? "Rate the Album" : kind == "artist" ? "Rate the Artist" : "Rate the Song",
                             subtitle: [item.title, item.artist].compactMap { $0 }.joined(separator: " · "), art: item.coverArt)
        let basis = OpinionViews.basis(score, entry: entry, placed: opinions.ranking.order.count)
        page.sections.append(LocalSection(style: .form, rows: [
            LocalRow(title: "Your Score", subtitle: basis,
                     setting: LocalSetting(type: "number", key: "score", value: .of(given ?? score?.value), min: 0, max: 10, step: 0.1)),
            LocalRow(title: "Your Note",
                     setting: LocalSetting(type: "text", key: "note", value: .of(opinions.note(item)))),
        ]))
        let args: [String: JSON] = ["kind": .string(kind), "id": .string(id)]
        page.actions = [
            LocalAction("Set Score", "setScore", args, ask: "number", prompt: "Score, 0 to 10 in tenths"),
            LocalAction("Write a Note", "setNote", args.merging(["text": .of(opinions.note(item))]) { $1 }, ask: "text", prompt: "Your Note"),
        ]
        if let given, let picks = entry?.score, abs(given - picks) >= 1 {
            page.actions.append(LocalAction("Your picks put it at \(Opinions.text(picks)): use that", "setScore",
                                            args.merging(["value": .number(picks)]) { $1 }))
        }
        if given != nil {
            page.actions.append(LocalAction("Take Back Your Score", "setScore", args.merging(["value": .null]) { $1 }, destructive: true))
        }
        return page
    }

    static func scores(_ app: AppState) -> LocalPage {
        let summary = app.opinions.summary()
        var page = LocalPage(route: "scores", title: "Your Scores")
        page.actions = [LocalAction("Rank Songs", "open", ["route": "rank"])]
        let scored = summary.yours + summary.fromPicks + summary.guessed
        page.sections.append(LocalSection(style: .facts, rows: [
            LocalRow(title: "Songs with a score", detail: "\(scored)"),
            LocalRow(title: "Yours · From picks · Guessed", detail: "\(summary.yours) · \(summary.fromPicks) · \(summary.guessed)"),
            LocalRow(title: "Average", detail: summary.average.map(Opinions.text) ?? "—"),
            LocalRow(title: "Picks", detail: "\(summary.picks), \(summary.lastWeek) this week"),
            LocalRow(title: "Songs placed", detail: "\(summary.placed)"),
            LocalRow(title: "Notes", detail: "\(summary.notes)"),
        ], footer: "Scores run from 0 to 10 in tenths. A song's is yours if you gave it one; else where your picks put it, once it has \(Opinions.Ranking.placedAt); else a guess from what you have played and skipped this past month or two, its old stars and any picks it has."))
        let most = max(1, summary.spread.max() ?? 1)
        page.sections.append(LocalSection(title: "The Spread", style: .bars, rows: summary.spread.enumerated().map { index, count in
            LocalRow(title: "\(index)", detail: "\(count)", value: Double(count) / Double(most))
        }))
        if !summary.top.isEmpty {
            LocalAPI.remember(summary.top.map { Song(item: $0.item) }, as: "scores/top")
            page.sections.append(LocalSection(title: "Top by Your Picks", rows: summary.top.enumerated().map { index, ranked in
                LocalRow(title: "\(ranked.rank)  \(ranked.item.title)", subtitle: ranked.item.artist,
                         detail: "\(Opinions.text(ranked.score)) · \(LocalRank.wins(ranked.wins)) of \(ranked.games)", art: ranked.item.coverArt,
                         do: LocalAction("Play", "playList", ["list": "scores/top", "index": .of(index)]),
                         item: LocalItem(kind: "song", id: ranked.item.id, title: ranked.item.title, artist: ranked.item.artist),
                         list: "scores/top", index: index)
            }, more: "rank?tab=ranking"))
        }
        if !summary.disagreements.isEmpty {
            page.sections.append(LocalSection(title: "Your Score and Your Picks Disagree", rows: summary.disagreements.map { item in
                LocalRow(title: item.item.title, subtitle: item.item.artist,
                         detail: "yours \(Opinions.text(item.yours)) · picks \(Opinions.text(item.picks))",
                         open: Route("rate", "song", item.item.id).text)
            }, footer: "A point or more apart."))
        }
        if !summary.albums.isEmpty {
            page.sections.append(LocalSection(title: "Best-Scored Albums", rows: summary.albums.prefix(10).map { group in
                LocalRow(title: group.title, subtitle: group.artist, detail: "\(Opinions.text(group.average)) · \(group.songs) songs",
                         open: group.id.map(Route.album))
            }))
        }
        if !summary.artists.isEmpty {
            page.sections.append(LocalSection(title: "Best-Scored Artists", rows: summary.artists.prefix(10).map { group in
                LocalRow(title: group.title, detail: "\(Opinions.text(group.average)) · \(group.songs) songs", open: group.id.map(Route.artist))
            }, footer: "By the average of their songs' scores, three songs or more."))
        }
        return page
    }

    // MARK: - About a song, a Sonic Adventure

    static func aboutSong(_ app: AppState, id: String) async -> LocalPage {
        let route = Route("about", id).text
        guard let song = await LocalAPI.songs([id], app: app).first else {
            return LocalPage(route: route, title: "About This Song", empty: "The server doesn't know this song.")
        }
        var page = LocalPage(route: route, title: "About This Song", subtitle: [song.title, song.artist].compactMap { $0 }.joined(separator: " · "),
                             art: song.coverArt, item: LocalRows.item(song))
        switch await app.sonic.about(song) {
        case let .about(found):
            page.sections.append(Self.about(found, title: "What it's about"))
            if !found.notes.isEmpty {
                page.sections.append(LocalSection(title: "Notes on the lyrics", rows: found.notes.map { note in
                    LocalRow(title: "“\(note.fragment)”", subtitle: note.text)
                }))
            }
            if let flagged = app.sonic.flag(on: found, kind: .song) {
                page.banner = "Flagged for a fix" + (flagged.note.isEmpty ? "" : ": \(flagged.note)")
                page.actions.append(LocalAction("Unflag", "flagAbout", ["song": .string(id), "on": false]))
            } else {
                page.actions.append(LocalAction("Flag for a Fix", "flagAbout", ["song": .string(id), "on": true], ask: "text",
                                                prompt: "What's wrong? (optional)"))
            }
            if found.unavailable { page.empty = "Neither Genius nor Wikipedia has a page for it." }
        case .unknown:
            page.empty = "Nothing written about this song yet."
        case .unreachable:
            page.empty = "Couldn't reach the music server. Try again."
        }
        return page
    }

    static func adventure(_ app: AppState, from id: String, query: String?) async -> LocalPage {
        let route = Route("adventure", id, query: query.map { ["q": $0] } ?? [:]).text
        guard let start = await LocalAPI.songs([id], app: app).first else {
            return LocalPage(route: route, title: "Sonic Adventure", empty: "Couldn't find that song.")
        }
        var page = LocalPage(route: route, title: "Sonic Adventure", subtitle: "From \(start.title)", art: start.coverArt)
        page.actions = [LocalAction("Where to?", "open", ["route": .string(route)], ask: "text", prompt: "A song to end at")]
        guard let query, !query.isEmpty else {
            page.empty = "Where to? Search for the song to end at."
            return page
        }
        let found = (try? await app.client.search(query: query, artistCount: 0, albumCount: 0, songCount: 20, scope: app.scope.scope))?.song ?? []
        page.sections = [LocalSection(title: "Where to?", rows: found.filter { $0.id != id }.map { song in
            LocalRow(title: song.title, subtitle: song.artist, art: song.coverArt,
                     do: LocalAction("Go", "adventure", ["from": .string(id), "to": .string(song.id)]), item: LocalRows.item(song))
        })]
        if page.sections[0].rows.isEmpty { page.empty = "No Results" }
        return page
    }
}

@MainActor
enum LocalMoreActions {
    static func perform(_ name: String, _ ask: JSON, app: AppState) async -> LocalDone {
        let player = app.player
        switch name {
        case "transport":
            switch ask["what"]?.string {
            case "toggle": player.togglePlayPause()
            case "next": player.next()
            case "previous": player.previous()
            case "startOver": player.startOver()
            case "shuffle": player.toggleShuffle()
            case "repeat": player.cycleRepeat()
            case "seek": player.seek(to: ask["value"]?.double ?? 0)
            case "skip": player.skip(by: ask["value"]?.double ?? 10)
            case "volume": OutputVolume.shared.level = min(1, max(0, ask["value"]?.double ?? OutputVolume.shared.level))
            default: return .failed("No such control")
            }
            return .done
        case "speed":
            guard let value = ask["value"]?.double, (0.5...2).contains(value) else { return .failed("0.5x to 2x") }
            player.setSpeed(Float(value))
            return .said(String(format: "Playback Speed %.1f×", value))
        case "sleep":
            let timer = app.sleepTimer
            switch ask["value"]?.string {
            case "off": timer.cancel(); return .said("Sleep Timer off")
            case "track": timer.armEndOfTrack()
            case "album":
                guard let album = player.currentSong?.albumId else { return .failed("Not playing an album") }
                timer.armEndOfAlbum(albumID: album)
            default:
                guard let minutes = ask["value"]?.int, minutes > 0 else { return .failed("How long?") }
                timer.arm(minutes: minutes)
            }
            return .said("Sleep Timer — \(timer.label ?? "on")")
        case "guestDJ":
            let value = ask["value"]?.string ?? "off"
            app.guestDJ.setDJ(GuestDJ(rawValue: value))
            return .said(app.guestDJ.dj.map { "Guest DJ — \($0.name)" } ?? "Guest DJ off")
        case "clearQueue":
            player.clearQueue()
            return .said("Cleared the queue")
        case "saveQueue":
            let queue = player.queue
            let songs = queue.order.compactMap { queue.tracks.indices.contains($0) ? queue.tracks[$0] : nil }
            let name = ask["text"]?.string?.trimmingCharacters(in: .whitespaces) ?? ""
            guard !name.isEmpty else { return .failed("A playlist needs a name") }
            guard let made = await app.playlistStore.create(name: name, songs: songs) else { return .failed("Couldn't make the playlist") }
            return LocalDone(ok: true, message: "Saved as \(made.name)", open: Route.playlist(made.id))
        case "autoplayChoose":
            guard let raw = ask["choice"]?.int, let choice = AutoplayChoice(rawValue: raw) else { return .failed("No such choice") }
            app.autoplay.select(choice)
            return .done
        case "autoplayPlay":
            app.autoplay.play(fromUpcoming: ask["index"]?.int ?? 0)
            return .done
        case "adventure":
            guard let from = ask["from"]?.string, let to = ask["to"]?.string,
                  let start = await LocalAPI.songs([from], app: app).first, let end = await LocalAPI.songs([to], app: app).first else {
                return .failed("Couldn't find those songs")
            }
            await app.stations.playAdventure(from: start, to: end)
            return .said("A Sonic Adventure to \(end.title)")
        case "flagAbout":
            guard let id = ask["song"]?.string, let song = await LocalAPI.songs([id], app: app).first else { return .failed("No song") }
            let on = ask["on"]?.bool ?? true
            guard case let .about(about) = await app.sonic.about(song) else { return .failed("Couldn't reach the music server") }
            let done = await app.sonic.flagAbout(about, kind: .song, title: song.title, artist: song.artist,
                                                 note: ask["text"]?.string ?? "", clear: !on)
            return done ? .said(on ? "Flagged for a fix" : "Unflagged") : .failed("Couldn't reach the music server")

        // Devices
        case "playOn":
            guard let players = PlayOn.players, let id = ask["device"]?.string,
                  let computer = players.computers.first(where: { $0.id == id }) else { return .failed("No such device") }
            await players.select(computer, moving: ask["value"]?.bool ?? false)
            return .said("Playing on \(computer.name)")
        case "playHere":
            guard let players = PlayOn.players else { return .failed("Play On isn't available") }
            await players.playHere(moving: ask["value"]?.bool ?? true)
            return .said("Playing here")
        case "addComputer":
            guard let players = PlayOn.players, let address = ask["text"]?.string, !address.isEmpty else { return .failed("An address, please") }
            await players.add(address: address)
            return players.problem.map { .failed($0) } ?? .said("Added")
        case "pairCode":
            guard let players = PlayOn.players, let code = ask["text"]?.string else { return .failed("The code, please") }
            await players.finishPairing(code: code.filter(\.isNumber))
            return players.problem.map { .failed($0) } ?? .said("Paired")
        case "forgetComputer":
            guard let players = PlayOn.players, let id = ask["device"]?.string,
                  let computer = players.computers.first(where: { $0.id == id }) else { return .failed("No such device") }
            await players.forget(computer)
            return .said("Forgot \(computer.name)")

        // Scores and notes
        case "setScore":
            guard let kind = ask["kind"]?.string, let id = ask["id"]?.string,
                  let item = await LocalMorePages.opinionItem(app, kind: kind, id: id) else { return .failed("Couldn't find that") }
            if let value = ask["value"], value.isNull {
                app.opinions.setScore(nil, for: item)
                return .said("Took back the score")
            }
            guard let value = ask["value"]?.double ?? ask["text"]?.double, (0...10).contains(value) else { return .failed("A score from 0 to 10") }
            app.opinions.setScore(value, for: item)
            return .said("Scored \(Opinions.text(value))")
        case "setNote":
            guard let kind = ask["kind"]?.string, let id = ask["id"]?.string,
                  let item = await LocalMorePages.opinionItem(app, kind: kind, id: id) else { return .failed("Couldn't find that") }
            app.opinions.setNote(ask["text"]?.string ?? ask["value"]?.string ?? "", for: item)
            return .said("Saved the note")

        default:
            if let done = await LocalRank.perform(name, ask, app: app) { return done }
            if let done = await LocalHistoryPages.perform(name, ask, app: app) { return done }
            if let done = await LocalRequestPages.perform(name, ask, app: app) { return done }
            if let done = await LocalSettingsPages.perform(name, ask, app: app) { return done }
            if let done = await LocalLyrics.perform(name, ask, app: app) { return done }
            return .failed("No such action: \(name)")
        }
    }
}
