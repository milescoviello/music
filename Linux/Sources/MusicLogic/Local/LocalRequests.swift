import Foundation

/// Get Music, Requests, one request, Soulseek, and a song's music video: the grab service
/// and the video service, as the window's request and video screens use them.
@MainActor
enum LocalRequestPages {
    static func page(_ route: Route, app: AppState) async -> LocalPage? {
        switch route.head {
        case "get": return await get(app, route)
        case "requests": return await requests(app)
        case "request": return await request(app, id: route.part(1) ?? "")
        case "soulseek": return await soulseek(app)
        case "videos": return await videos(app, route)
        default: return nil
        }
    }

    /// What to ask for, kept so an action can name it by id.
    private static var items: [String: AddMusicItem] = [:]

    static func askActions(_ app: AppState, _ item: AddMusicItem) -> [LocalAction] {
        items[item.id] = item
        let id: JSON = .string(item.id)
        var actions = [LocalAction("Get It", "grabAsk", ["item": id])]
        if item.asksForLibrary {
            actions = SonicClient.Library.allCases.map { library in
                LocalAction("Get It into \(library == .music ? "Music" : "My Music")", "grabAsk", ["item": id, "library": .string(library.rawValue)])
            }
        }
        actions.append(LocalAction("Choose the Copy…", "grabAsk", ["item": id, "choose": true]))
        if case .song = item { actions.append(LocalAction("Also Get Its Album", "grabAsk", ["item": id, "albumToo": true])) }
        return actions
    }

    static func get(_ app: AppState, _ route: Route) async -> LocalPage {
        var page = LocalPage(route: route.text, title: "Get Music")
        await app.grab.refreshAvailability()
        guard app.grab.isAvailable else {
            page.empty = "Soulseek Needs the Server. The request service isn't answering."
            return page
        }
        if let id = route.query["album"] ?? route.query["lossless"], let song = await LocalAPI.songs([id], app: app).first {
            let item: AddMusicItem = route.query["album"] != nil ? .fullAlbum(song) : .lossless(song)
            page.title = route.query["album"] != nil ? "Get the Full Album" : "Get It Lossless"
            page.subtitle = "\(item.title) · \(item.artist)"
            page.art = song.coverArt
            page.actions = askActions(app, item)
            page.sections = [LocalSection(style: .text, text: route.query["album"] != nil
                ? "The album this song is on, lossless, from Soulseek through your server."
                : "Lossless only, best first: whole, free to send now, and quick.")]
            return page
        }
        let query = route.query["q"] ?? ""
        page.actions = [LocalAction("Search", "open", ["route": "get"], ask: "text", prompt: "Songs and albums to get")]
        guard !query.isEmpty else {
            page.empty = "Search for a song or an album that isn't in your library."
            return page
        }
        page.subtitle = query
        guard let found = try? await SonicClient(configuration: app.sonic.configuration).catalogSearch(query) else {
            page.empty = "The search didn't go through. Try again in a moment."
            return page
        }
        if !found.songs.isEmpty {
            page.sections.append(LocalSection(title: "Songs", rows: found.songs.map { song in
                let item = AddMusicItem.song(artist: song.artist, title: song.title, album: song.album, albumID: song.albumId,
                                             seconds: song.seconds, videoID: song.videoId, cover: song.cover)
                return LocalRow(title: song.title, subtitle: [song.artist, song.album].compactMap { $0 }.joined(separator: " · "),
                                detail: song.have ? "In your library" : LocalRows.duration(song.seconds),
                                do: song.have ? nil : askActions(app, item).first,
                                item: LocalItem(kind: "grab", id: item.id, title: song.title, artist: song.artist),
                                marks: song.have ? ["have"] : nil)
            }))
        }
        if !found.albums.isEmpty {
            page.sections.append(LocalSection(title: "Albums", rows: found.albums.map { album in
                let item = AddMusicItem.album(artist: album.artist, title: album.title, year: album.year, albumID: album.albumId, cover: album.cover)
                return LocalRow(title: album.title, subtitle: [album.artist, album.year, album.type.capitalized].compactMap { $0 }.joined(separator: " · "),
                                detail: album.have ? "In your library" : nil,
                                do: album.have ? nil : askActions(app, item).first,
                                item: LocalItem(kind: "grab", id: item.id, title: album.title, artist: album.artist),
                                marks: album.have ? ["have"] : nil)
            }))
        }
        if page.sections.isEmpty { page.empty = "No Results" }
        return page
    }

    static func requestRow(_ request: SonicClient.GrabRequest) -> LocalRow {
        var detail = request.detail
        if let progress = request.progress, progress.total > 0 { detail += " · \(Int(progress.fraction * 100))%" }
        return LocalRow(title: request.title ?? "Untitled", subtitle: [request.artist, request.kind?.capitalized].compactMap { $0 }.joined(separator: " · "),
                        detail: detail, open: Route("request", request.id).text,
                        item: LocalItem(kind: "request", id: request.id, title: request.title, artist: request.artist))
    }

    static func requests(_ app: AppState) async -> LocalPage {
        await app.grab.refresh()
        var page = LocalPage(route: "requests", title: "Requests")
        page.actions = [
            LocalAction("Get Music", "open", ["route": "get"], ask: "text", prompt: "Songs and albums to get"),
            LocalAction("Soulseek", "open", ["route": "soulseek"]),
        ]
        guard app.grab.isAvailable else {
            page.empty = "The request service isn't answering."
            return page
        }
        page.sections = [LocalSection(rows: app.grab.requests.map(requestRow))]
        if app.grab.requests.isEmpty { page.empty = "Nothing Asked For. Get Music finds songs and albums that aren't in your library." }
        return page
    }

    static func request(_ app: AppState, id: String) async -> LocalPage {
        guard let request = await app.grab.details(id) else {
            return LocalPage(route: Route("request", id).text, title: "Request", empty: "The request service isn't answering.")
        }
        var page = LocalPage(route: Route("request", id).text, title: request.title ?? "Request",
                             subtitle: [request.artist, request.detail].compactMap { $0 }.joined(separator: " · "))
        page.actions = [
            LocalAction("Try Again", "grabRetry", ["request": .string(id)]),
            LocalAction("Cancel Request", "grabCancel", ["request": .string(id)], ask: "confirm", prompt: "Cancel this request?", destructive: true),
        ]
        for target in request.targets {
            var rows: [LocalRow] = [LocalRow(title: target.title, subtitle: target.artist, detail: target.detail)]
            if request.choose || target.choice == nil {
                rows += target.copies.map { copy in
                    LocalRow(title: copy.folder, subtitle: "\(copy.peer) · \(copy.tracks) tracks · \(copy.formats.joined(separator: ", "))",
                             detail: [copy.free == true ? "Free to send now" : copy.queue.map { "Queue \($0)" }, ByteCountFormatter.string(fromByteCount: copy.bytes, countStyle: .file)]
                                .compactMap { $0 }.joined(separator: " · "),
                             do: LocalAction("Pick a Copy", "grabChoose", ["request": .string(id), "target": .string(target.key), "copy": .of(copy.index)]),
                             marks: target.choice == copy.index ? ["selected"] : nil)
                }
            }
            page.sections.append(LocalSection(title: target.kind.capitalized, rows: rows))
        }
        return page
    }

    static func soulseek(_ app: AppState) async -> LocalPage {
        await app.grab.refreshMonitor()
        var page = LocalPage(route: "soulseek", title: "Soulseek")
        guard let monitor = app.grab.monitor else {
            page.empty = "Can’t Reach the Server."
            return page
        }
        let status = monitor.slskd
        page.sections.append(LocalSection(style: .facts, rows: [
            LocalRow(title: "Status", detail: status.reachable ? (status.connected == true ? "Connected" : status.state ?? "Not connected") : "Can't be reached"),
            LocalRow(title: "Jobs running", detail: "\(monitor.running)"),
            LocalRow(title: "Downloading", detail: "\(monitor.downloads.downloading) · \(monitor.downloads.queued) queued"),
        ] + (status.shares.map { [LocalRow(title: "Sharing", detail: "\($0.files ?? 0) files in \($0.folders ?? 0) folders" + ($0.scanning ? ", scanning" : ""))] } ?? [])
          + (status.uploads.map { [LocalRow(title: "Uploads", detail: "\($0.sending) sending · \($0.waiting) waiting")] } ?? [])))
        if !monitor.downloads.folders.isEmpty {
            page.sections.append(LocalSection(title: "Downloads", rows: monitor.downloads.folders.map { folder in
                LocalRow(title: folder.folder, subtitle: folder.user, detail: "\(folder.files) files · \(ByteCountFormatter.string(fromByteCount: folder.bytes, countStyle: .file))",
                         open: folder.job.map { Route("request", $0).text })
            }, footer: "Under way first, then the last week's, newest first."))
        } else {
            page.sections.append(LocalSection(title: "Downloads", style: .text, text: "Nothing downloaded this week."))
        }
        if !monitor.imports.isEmpty {
            page.sections.append(LocalSection(title: "Imports", rows: monitor.imports.map { item in
                LocalLyricsLikeRow.importRow(item)
            }))
        }
        return page
    }

    static func videos(_ app: AppState, _ route: Route) async -> LocalPage {
        var page = LocalPage(route: route.text, title: "Music Videos")
        guard app.video.isAvailable else {
            page.empty = "YouTube Needs the Sonic Service."
            return page
        }
        var song: Song?
        if let id = route.query["song"] { song = await LocalAPI.songs([id], app: app).first }
        let query = route.query["q"] ?? song.map { "\($0.artist ?? "") \($0.title)" } ?? ""
        page.subtitle = song.map { "For \($0.title)" } ?? query
        page.actions = [LocalAction("Search YouTube", "open", ["route": .string(Route("videos", query: song.map { ["song": $0.id] } ?? [:]).text)],
                                    ask: "text", prompt: "Search YouTube or paste a link")]
        if let song {
            page.actions.append(LocalAction("Use the Automatic Pick", "videoAutomatic", ["song": .string(song.id)]))
        }
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty, let found = await app.video.search(query) else {
            page.empty = query.isEmpty ? "Search YouTube or paste a link." : "The search didn't go through. Try again in a moment."
            return page
        }
        page.sections = [LocalSection(rows: found.map { video in
            LocalRow(title: video.title, subtitle: video.channel + (video.verified == true ? " ✓" : ""),
                     detail: video.duration.map { LocalRows.duration(Int($0)) ?? "" },
                     do: song.map { LocalAction("Use This Video", "videoChoose", ["song": .string($0.id), "video": LocalRows.json(video)]) })
        })]
        if found.isEmpty { page.empty = "No videos found. Try other words, or paste a YouTube link." }
        return page
    }

    static func perform(_ name: String, _ ask: JSON, app: AppState) async -> LocalDone? {
        switch name {
        case "grabAsk":
            guard let id = ask["item"]?.string, let item = items[id] else { return .failed("Open Get Music again") }
            let library = ask["library"]?.string.flatMap(SonicClient.Library.init(rawValue:)) ?? .music
            do {
                let made = try await app.grab.ask(item.ask(library: library, choose: ask["choose"]?.bool ?? false,
                                                           albumToo: ask["albumToo"]?.bool ?? false))
                return LocalDone(ok: true, message: "Asked for \(item.title)", open: Route("request", made.id).text)
            } catch {
                return .failed((error as? SonicClient.GrabError)?.message ?? "Couldn't ask for it")
            }
        case "grabChoose", "grabRetry", "grabCancel":
            guard let id = ask["request"]?.string, let request = await app.grab.details(id) else { return .failed("No such request") }
            do {
                switch name {
                case "grabChoose":
                    _ = try await app.grab.choose(request, target: ask["target"]?.string ?? "", copy: ask["copy"]?.int ?? 0)
                    return .said("Getting that copy")
                case "grabRetry":
                    try await app.grab.retry(request)
                    return .said("Trying again")
                default:
                    try await app.grab.cancel(request)
                    return LocalDone(ok: true, message: "Cancelled", open: "requests")
                }
            } catch {
                return .failed((error as? SonicClient.GrabError)?.message ?? "The request service isn't answering")
            }
        case "videoChoose":
            guard let id = ask["song"]?.string, let song = await LocalAPI.songs([id], app: app).first,
                  let video = LocalRows.decode(VideoClient.Video.self, from: ask["video"]) else { return .failed("No such video") }
            return await app.video.choose(video, for: song) ? .said("Your choice is kept for this song on every device.") : .failed("Couldn't save the video choice.")
        case "videoAutomatic":
            guard let id = ask["song"]?.string, let song = await LocalAPI.songs([id], app: app).first else { return .failed("No song") }
            return await app.video.useAutomatic(for: song) ? .said("Back to the automatic pick") : .failed("Couldn't save the video choice.")
        default:
            return nil
        }
    }
}

/// An import's row, by what it says of itself.
@MainActor
enum LocalLyricsLikeRow {
    static func importRow(_ item: SonicClient.SlskdImport) -> LocalRow {
        LocalRow(title: item.title ?? "Import", subtitle: [item.artist, item.kind.capitalized].compactMap { $0 }.joined(separator: " · "),
                 detail: item.detail, open: Route("request", item.job).text)
    }
}
