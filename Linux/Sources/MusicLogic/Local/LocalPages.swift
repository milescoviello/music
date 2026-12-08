import Foundation

/// Every page of the desktop app as a `LocalPage`, from the models the window's pages use:
/// Home's shelves from `HomeModel` and Edit Home's layout, a list from the same calls and
/// caches, an album from `AlbumDetail` with its panels. Named by route (`Route`).
@MainActor
enum LocalPages {
    /// The names of the lists pages showed, for what the player says it plays from.
    static var titles: [String: String] = [:]

    static func page(_ route: Route, app: AppState, ask: JSON) async -> LocalPage {
        switch route.head {
        case "home": return await home(app, refresh: ask["refresh"]?.bool == true)
        case "mixes": return mixes(app)
        case "mix": return mix(app, id: route.part(1) ?? "")
        case "stations": return await stations(app)
        case "library": return await library(app)
        case "albums": return await albums(app, route)
        case "artists": return await artists(app, filter: route.query["filter"])
        case "playlists": return await playlists(app)
        case "genres": return await genres(app)
        case "genre": return await genre(app, name: route.part(1) ?? "")
        case "favourites", "favorites": return await favourites(app)
        case "tracks": return await tracks(app, offset: Int(route.query["offset"] ?? "") ?? 0)
        case "folders": return await folders(app)
        case "folder": return await folder(app, id: route.part(1) ?? "")
        case "facet": return await facet(app, route)
        case "album": return await album(app, id: route.part(1) ?? "")
        case "artist": return await artist(app, id: route.part(1) ?? "", all: route.query["songs"] == "all")
        case "playlist": return await playlist(app, id: route.part(1) ?? "")
        case "search": return await search(app, query: route.query["q"] ?? ask["q"]?.string ?? "")
        case "downloads": return downloads(app, filter: route.query["filter"])
        case "download": return download(app, id: route.part(1) ?? "")
        case "similar", "related": return await similar(app, songID: route.part(1) ?? "")
        default:
            if let page = await LocalMorePages.page(route, app: app, ask: ask) { return page }
            return LocalPage(route: route.text, title: "Not Found", empty: "There is no page called \(route.text).")
        }
    }

    // MARK: - Home

    private static var home = HomeModel()
    private static var homeLoaded: (at: Date, scope: String)?

    static let layoutKey = "home.layout"

    static var layout: HomeLayout {
        HomeLayout.restored(from: UserDefaults.standard.data(forKey: layoutKey))
    }

    static func home(_ app: AppState, refresh: Bool) async -> LocalPage {
        let scope = app.scope.scope
        if refresh || homeLoaded == nil || homeLoaded?.scope != scope.cacheKey
            || Date.now.timeIntervalSince(homeLoaded?.at ?? .distantPast) > 300 {
            await home.load(appState: app, scope: scope)
            homeLoaded = (.now, scope.cacheKey)
            await app.radar.load()
            await app.shows.load()
        }
        app.mixes.load(appState: app, scope: MixScope.current(app))
        let model = home
        var page = LocalPage(route: "home", title: "Home")
        page.actions = [
            LocalAction("Shuffle Library", "station", ["station": LocalRows.json(Station.library)]),
            LocalAction("Refresh", "refreshHome"),
            LocalAction("Edit Home", "open", ["route": "settings/home"]),
        ]
        if app.isServerUnreachable { page.banner = "The server isn't answering: showing saved copies" }
        if let here = onThisDevice(app) { page.sections.append(here) }

        let hubs = layout.visible
        if hubs.contains(.recentPlays) {
            let origins = Array(app.recentPlays.recent.origins.prefix(8))
            if !origins.isEmpty {
                page.sections.append(LocalSection(title: "Jump Back In", style: .shelf, rows: origins.map(LocalRows.origin)))
            }
        }
        for hub in hubs where hub != .recentPlays {
            if let section = shelf(app, hub, model: model) { page.sections.append(section) }
        }
        if page.sections.isEmpty {
            page.empty = model.hasLoaded ? "Couldn't reach the server, or the library is empty." : nil
            page.loading = model.hasLoaded ? nil : true
        }
        return page
    }

    private static func shelf(_ app: AppState, _ hub: HomeHub, model: HomeModel) -> LocalSection? {
        func albums(_ title: String, _ albums: [Album], more: String) -> LocalSection? {
            guard !albums.isEmpty else { return nil }
            return LocalSection(title: title, style: .shelf, rows: albums.map { LocalRows.album($0, app: app) }, more: more)
        }
        switch hub {
        case .madeForYou:
            let mixes = app.mixes
            if mixes.mixes.isEmpty {
                guard mixes.isBuilding else { return nil }
                return LocalSection(title: "Made for You", style: .text, text: "Building today's mixes…")
            }
            return LocalSection(title: "Made for You", style: .shelf, rows: mixes.mixes.map(mixRow), more: "mixes")
        case .recentPlays:
            return nil
        case .stations:
            return LocalSection(title: "Stations", style: .shelf, rows: MixPages.core.map(LocalRows.station), more: "stations")
        case .recentlyPlayed:
            return albums("Recently Played", model.recentlyPlayed, more: "albums?sort=recent")
        case .recentlyAdded:
            return albums("Recently Added", model.recentlyAdded, more: "albums?sort=newest")
        case .newReleases:
            let items = app.radar.items
            guard !items.isEmpty else { return nil }
            return LocalSection(title: "New Releases", style: .list, rows: items.map { item in
                let requested = app.radar.requested.contains(item.id)
                return LocalRow(
                    title: item.title, subtitle: "\(item.artist) · \(item.type.capitalized)",
                    detail: item.upcoming ? "Out \(item.date)" : item.date,
                    do: requested ? nil : LocalAction("Get It", "getRelease", ["id": .string(item.id)]),
                    item: LocalItem(kind: "release", id: item.id, title: item.title, artist: item.artist),
                    marks: requested ? ["requested"] : nil
                )
            })
        case .shows:
            let shows = app.shows.items
            guard !shows.isEmpty else { return nil }
            return LocalSection(title: "Shows Near You", style: .list, rows: shows.map { show in
                LocalRow(title: show.artist, subtitle: "\(show.name) · \(show.venue)",
                         detail: show.date + (show.time.map { " " + String($0.prefix(5)) } ?? ""),
                         item: LocalItem(kind: "show", id: show.id, title: show.name, artist: show.artist))
            })
        case .mostPlayed:
            return albums("Most Played", model.mostPlayed, more: "albums?sort=frequent")
        case .moreInGenre:
            guard let genre = model.moreInGenre else { return nil }
            return albums("More in \(genre.name)", genre.albums, more: Route.genre(genre.name))
        case .bestOfLastYear:
            return albums("Best of \(model.lastYear)", model.bestOfLastYear, more: "albums?sort=frequent")
        case .favourites:
            guard !model.favoriteSongs.isEmpty else { return nil }
            return LocalSection(title: "Favourites", rows: LocalRows.songs(model.favoriteSongs, list: "home/favourites", app: app), more: "favourites")
        case .forgottenFavourites:
            let forgotten = model.forgotten
            let songs = forgotten.remaining(after: app.history, limit: 3)
            guard !songs.isEmpty else { return nil }
            return LocalSection(title: "Forgotten Favourites", rows: LocalRows.songs(songs, list: "home/forgotten", app: app) { song in
                Rediscovery.lastPlayedText(forgotten.lastPlayed[song.id])
            }, more: "favourites")
        case .onThisDay:
            guard !model.onThisDay.isEmpty else { return nil }
            return LocalSection(title: "On This Day", style: .shelf, rows: model.onThisDay.map { entry in
                LocalRows.album(entry.album, app: app, detail: entry.years == 1 ? "1 year ago today" : "\(entry.years) years ago today")
            })
        }
    }

    /// No server: what plays here (`OnThisDeviceShelf`).
    private static func onThisDevice(_ app: AppState) -> LocalSection? {
        guard app.isServerUnreachable else { return nil }
        let folders = app.downloadFolders.folders
        var rows = folders.albums.map(folderRow) + folders.playlists.map(folderRow)
        guard !rows.isEmpty || !folders.songs.isEmpty else { return nil }
        if !folders.songs.isEmpty {
            rows.insert(LocalRow(title: "Shuffle Downloads", subtitle: "\(folders.songs.count) songs",
                                 do: LocalAction("Shuffle Downloads", "shuffleDownloads")), at: 0)
        }
        return LocalSection(title: "On This Device", style: .shelf, rows: rows,
                            footer: "The server can't be reached: these play here", more: "downloads")
    }

    static func folderRow(_ folder: DownloadFolders.Folder) -> LocalRow {
        LocalRow(
            title: folder.name,
            subtitle: folder.artist ?? "\(folder.songs.count) songs",
            detail: folder.waiting.isEmpty ? nil : "\(folder.waiting.count) waiting",
            art: folder.coverArt,
            open: Route("download", folder.id).text,
            item: LocalItem(kind: "download", id: folder.id, title: folder.name, artist: folder.artist, art: folder.coverArt),
            marks: folder.waiting.isEmpty ? ["downloaded"] : ["downloading"]
        )
    }

    // MARK: - Mixes and stations

    static func mixRow(_ mix: DailyMixes.Mix) -> LocalRow {
        LocalRow(title: mix.title, subtitle: "\(mix.songs.count) songs · \(mix.subtitle)", art: mix.covers.first,
                 open: Route("mix", mix.id).text, item: LocalItem(kind: "mix", id: mix.id, title: mix.title, art: mix.covers.first))
    }

    static func mixes(_ app: AppState) -> LocalPage {
        let mixes = app.mixes
        mixes.load(appState: app, scope: MixScope.current(app))
        var page = LocalPage(route: "mixes", title: "Made for You")
        page.sections = [LocalSection(rows: mixes.mixes.map(mixRow))]
        if mixes.canLoadMore {
            page.actions.append(LocalAction("Build More", "moreMixes"))
        }
        if app.scope.isSwitchable {
            let id = UserDefaults.standard.object(forKey: MixScope.key) as? Int ?? -1
            page.actions.append(LocalAction(
                "Mixes From", "mixesFrom", ask: "choice", prompt: "Mixes From",
                choices: [LocalChoice(label: "Both Libraries", value: -1)]
                    + app.scope.folders.map { LocalChoice(label: $0.name, value: .of($0.id)) },
                checked: nil
            ))
            page.subtitle = id == -1 ? "Both Libraries" : app.scope.folders.first { $0.id == id }?.name
        }
        if mixes.mixes.isEmpty {
            page.loading = mixes.isBuilding ? true : nil
            page.empty = mixes.isBuilding ? "Building today's mixes…" : "Play a few things and these build themselves."
        }
        return page
    }

    static func mix(_ app: AppState, id: String) -> LocalPage {
        guard let mix = app.mixes.mix(id: id) else {
            return LocalPage(route: Route("mix", id).text, title: "Mix Not Available", empty: "This mix has been replaced by today's.")
        }
        let key = "mix/\(id)"
        titles[key] = mix.title
        var page = LocalPage(route: Route("mix", id).text, title: mix.title, subtitle: "\(mix.songs.count) songs · \(mix.subtitle)",
                             art: mix.covers.first)
        page.actions = [
            LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
            LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            LocalAction("Download", "downloadList", ["list": .string(key), "group": .string("mix-\(mix.id)"), "name": .string(mix.title)]),
        ]
        if mix.isExhausted != true { page.actions.append(LocalAction("Add More", "extendMix", ["id": .string(id)])) }
        page.sections = [LocalSection(rows: LocalRows.songs(mix.songs, list: key, app: app))]
        return page
    }

    static func stations(_ app: AppState) async -> LocalPage {
        var page = LocalPage(route: "stations", title: "Stations")
        page.sections.append(LocalSection(title: "Stations", rows: MixPages.core.map(LocalRows.station)))
        if app.sonic.isAvailable {
            page.sections.append(LocalSection(title: "Moods", rows: Station.moodTags.map { LocalRows.station(.mood($0)) }))
        }
        let client = app.client
        let scope = app.scope.scope
        let thisYear = Calendar.current.component(.year, from: .now)
        let candidates = Array(stride(from: AutoplayRules.decadeStart(of: thisYear), through: 1920, by: -10))
        var found: Set<Int> = []
        await withTaskGroup(of: (Int, Bool).self) { group in
            for start in candidates {
                group.addTask {
                    let albums = (try? await client.albums(fromYear: start, toYear: start + 9, size: 1, scope: scope)) ?? []
                    return (start, !albums.isEmpty)
                }
            }
            for await (start, present) in group where present { found.insert(start) }
        }
        let decades = candidates.filter(found.contains)
        if !decades.isEmpty {
            page.sections.append(LocalSection(title: "Decades", rows: decades.map { LocalRows.station(.decade($0)) }))
        }
        let genres = (try? await client.genres(scope: scope)) ?? []
        if !genres.isEmpty {
            page.sections.append(LocalSection(title: "Genres", rows: genres.sorted { ($0.songCount ?? 0) > ($1.songCount ?? 0) }
                .prefix(16).map { LocalRows.station(.genre($0.value)) }))
        }
        return page
    }

    // MARK: - Library

    static func library(_ app: AppState) async -> LocalPage {
        var page = LocalPage(route: "library", title: "Library")
        page.sections.append(LocalSection(rows: [
            LocalRow(title: "Playlists", open: "playlists"),
            LocalRow(title: "Artists", open: "artists"),
            LocalRow(title: "Albums", open: "albums?sort=alphabeticalByName"),
            LocalRow(title: "Tracks", open: "tracks"),
            LocalRow(title: "Genres", open: "genres"),
            LocalRow(title: "Folders", open: "folders"),
            LocalRow(title: "Favourites", open: "favourites"),
            LocalRow(title: "Downloads", open: "downloads"),
        ]))
        page.sections.append(LocalSection(title: "More", rows: [
            LocalRow(title: "Stations", open: "stations"),
            LocalRow(title: "Made for You", open: "mixes"),
            LocalRow(title: "Rank Songs", subtitle: "Two songs side by side: pick the better one", open: "rank"),
            LocalRow(title: "Stats", open: "stats"),
            LocalRow(title: "Requests", open: "requests"),
        ] + LibraryFacet.allCases.map { LocalRow(title: $0.title, open: Route("facet", $0.rawValue).text) }))
        let albums = (try? await app.client.albums(type: .newest, size: 12, scope: app.scope.scope)) ?? []
        if !albums.isEmpty {
            page.sections.append(LocalSection(title: "Recently Added", style: .shelf, rows: albums.map { LocalRows.album($0, app: app) },
                                              more: "albums?sort=newest"))
        }
        page.actions = scopeActions(app)
        return page
    }

    /// Which library, on a server with more than one (`ScopeMenu`).
    static func scopeActions(_ app: AppState) -> [LocalAction] {
        guard app.scope.isSwitchable else { return [] }
        return [LocalAction(
            "Library: \(app.scope.scope.shortName)", "scope", ask: "choice", prompt: "Library",
            choices: app.scope.options.map { LocalChoice(label: $0.shortName, value: .string($0.cacheKey)) }
        )]
    }

    static let pageSize = 200

    static func albums(_ app: AppState, _ route: Route) async -> LocalPage {
        let scope = app.scope.scope
        let offset = Int(route.query["offset"] ?? "") ?? 0
        let sort = AlbumSort(rawValue: route.query["sort"] ?? "") ?? .alphabeticalByName
        var page = LocalPage(route: route.text, title: "Albums")
        var albums: [Album] = []
        if route.query["downloaded"] == "1" {
            page.title = "Downloaded Albums"
            albums = app.downloadFolders.folders.albums.map { folder in
                Album(id: folder.key, name: folder.name, artist: folder.artist, coverArt: folder.coverArt, songCount: folder.songs.count)
            }
            if albums.isEmpty { page.empty = "Albums you download appear here, and play with no server at all." }
        } else if let decade = route.query["decade"].flatMap(Int.init) {
            page.title = "\(decade)s"
            albums = (try? await app.client.albums(fromYear: decade, toYear: decade + 9, size: pageSize, offset: offset, scope: scope)) ?? []
        } else {
            page.title = route.query["sort"] == nil ? "Albums" : sort.title
            albums = (try? await app.client.albums(type: sort, size: pageSize, offset: offset, scope: scope)) ?? []
        }
        page.sections = [LocalSection(rows: albums.map { LocalRows.album($0, app: app) })]
        if albums.count == pageSize {
            var next = route
            next.query["offset"] = String(offset + pageSize)
            page.sections[0].more = next.text
        }
        page.actions = AlbumSort.allCases.map { sort in
            var sorted = route
            sorted.query = ["sort": sort.rawValue]
            return LocalAction(sort.title, "open", ["route": .string(sorted.text)], checked: route.query["sort"] == sort.rawValue)
        } + [LocalAction("Downloaded Only", "open", ["route": "albums?downloaded=1"], checked: route.query["downloaded"] == "1")]
            + scopeActions(app)
        if albums.isEmpty, page.empty == nil { page.empty = "No Albums" }
        return page
    }

    static func artists(_ app: AppState, filter: String?) async -> LocalPage {
        let scope = app.scope.scope
        let client = app.client
        let indexes = await app.cached(CacheKey.artistIndex(scope.cacheKey)) { try await client.artists(scope: scope) } ?? []
        var page = LocalPage(route: filter.map { Route("artists", query: ["filter": $0]).text } ?? "artists", title: "Artists")
        let words = filter?.lowercased().trimmingCharacters(in: .whitespaces) ?? ""
        for index in indexes {
            let artists = index.artists.filter { words.isEmpty || $0.name.lowercased().contains(words) }
            guard !artists.isEmpty else { continue }
            page.sections.append(LocalSection(title: index.name, rows: artists.map { LocalRows.artist($0, app: app) }))
        }
        if page.sections.isEmpty { page.empty = words.isEmpty ? "No Artists" : "No Matches" }
        page.actions = [LocalAction("Filter Artists", "filterArtists", ask: "text", prompt: "Filter artists")] + scopeActions(app)
        return page
    }

    static func playlists(_ app: AppState) async -> LocalPage {
        await app.playlistStore.refreshIfStale(after: 30)
        let all = app.playlistStore.playlists
        let arranged = app.playlistArrangement.arranged(all)
        var page = LocalPage(route: "playlists", title: "Playlists")
        if !arranged.pinned.isEmpty {
            page.sections.append(LocalSection(title: "Pinned", rows: arranged.pinned.map { LocalRows.playlist($0, pinned: true) }))
        }
        page.sections.append(LocalSection(title: arranged.pinned.isEmpty ? nil : "Playlists", rows: arranged.rest.map { LocalRows.playlist($0) },
                                          footer: "Playlists are shown from every library."))
        page.actions = [
            LocalAction("New Playlist", "newPlaylist", ask: "text", prompt: "Playlist name"),
            LocalAction("Refresh", "refreshPlaylists"),
        ]
        if all.isEmpty { page.empty = "No Playlists. New Playlist makes one, or add songs from any list." }
        return page
    }

    static func genres(_ app: AppState) async -> LocalPage {
        let scope = app.scope.scope
        let client = app.client
        let genres = await app.cached(CacheKey.genres(scope.cacheKey)) { try await client.genres(scope: scope) } ?? []
        var page = LocalPage(route: "genres", title: "Genres")
        page.sections = [LocalSection(rows: genres.sorted { $0.value.localizedCaseInsensitiveCompare($1.value) == .orderedAscending }.map { genre in
            LocalRow(title: genre.value, subtitle: [genre.albumCount.map { "\($0) albums" }, genre.songCount.map { "\($0) songs" }]
                .compactMap { $0 }.joined(separator: " · "), open: Route.genre(genre.value),
                     item: LocalItem(kind: "genre", id: genre.value, title: genre.value))
        })]
        if genres.isEmpty { page.empty = "No Genres. Your server reads these from the files' tags." }
        page.actions = scopeActions(app)
        return page
    }

    static func genre(_ app: AppState, name: String) async -> LocalPage {
        let scope = app.scope.scope
        let client = app.client
        async let albums = try? client.albums(type: .alphabeticalByName, size: 500, scope: scope, genre: name)
        async let songs = try? client.songsByGenre(name, count: 200, scope: scope)
        let key = "genre/\(name)"
        var page = LocalPage(route: Route.genre(name), title: name, item: LocalItem(kind: "genre", id: name, title: name))
        page.actions = [
            LocalAction("Genre Radio", "station", ["station": LocalRows.json(Station.genre(name))]),
            LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
        ]
        let found = await albums ?? []
        let tracks = await songs ?? []
        if !found.isEmpty { page.sections.append(LocalSection(title: "Albums", style: .shelf, rows: found.map { LocalRows.album($0, app: app) })) }
        if !tracks.isEmpty { page.sections.append(LocalSection(title: "Songs", rows: LocalRows.songs(tracks, list: key, app: app))) }
        if found.isEmpty, tracks.isEmpty { page.empty = "Nothing in \(name)." }
        return page
    }

    static func favourites(_ app: AppState) async -> LocalPage {
        let scope = app.scope.scope
        let client = app.client
        let starred = await app.cached(CacheKey.starred(scope.cacheKey)) { try await client.starred(scope: scope) }
        let songs = (starred?.song ?? []).filter { app.userState.isStarred($0) }
        let albums = (starred?.album ?? []).filter { app.userState.isStarred($0) }
        let artists = (starred?.artist ?? []).filter { app.userState.isStarred($0) }
        var page = LocalPage(route: "favourites", title: "Favourites")
        page.actions = [LocalAction("Shuffle Favourites", "playList", ["list": "favourites", "shuffled": true])]
        if !songs.isEmpty { page.sections.append(LocalSection(title: "Songs", rows: LocalRows.songs(songs, list: "favourites", app: app))) }
        if !albums.isEmpty { page.sections.append(LocalSection(title: "Albums", style: .shelf, rows: albums.map { LocalRows.album($0, app: app) })) }
        if !artists.isEmpty { page.sections.append(LocalSection(title: "Artists", rows: artists.map { LocalRows.artist($0, app: app) })) }
        if page.sections.isEmpty { page.empty = "No Favourites. Starred songs, albums and artists appear here." }
        return page
    }

    static func tracks(_ app: AppState, offset: Int) async -> LocalPage {
        let found = (try? await app.client.search(query: "", artistCount: 0, albumCount: 0, songCount: pageSize,
                                                   songOffset: offset, scope: app.scope.scope))?.song ?? []
        let key = "tracks/\(offset)"
        var page = LocalPage(route: offset == 0 ? "tracks" : "tracks?offset=\(offset)", title: "Tracks")
        page.actions = [LocalAction("Shuffle All Tracks", "station", ["station": LocalRows.json(Station.library)])]
        page.sections = [LocalSection(rows: LocalRows.songs(found, list: key, app: app),
                                      more: found.count == pageSize ? "tracks?offset=\(offset + pageSize)" : nil)]
        if found.isEmpty { page.empty = "No Tracks Listed" }
        return page
    }

    static func folders(_ app: AppState) async -> LocalPage {
        let indexes = (try? await app.client.folderIndexes(scope: app.scope.scope)) ?? []
        var page = LocalPage(route: "folders", title: "Folders")
        for index in indexes where !index.artists.isEmpty {
            page.sections.append(LocalSection(title: index.name, rows: index.artists.map { entry in
                LocalRow(title: entry.name, open: Route("folder", entry.id).text, item: LocalItem(kind: "folder", id: entry.id, title: entry.name))
            }))
        }
        if page.sections.isEmpty { page.empty = "No Folders" }
        return page
    }

    static func folder(_ app: AppState, id: String) async -> LocalPage {
        guard let directory = try? await app.client.musicDirectory(id: id) else {
            return LocalPage(route: Route("folder", id).text, title: "Folder", empty: "It could not be fetched, and there is no saved copy.")
        }
        var page = LocalPage(route: Route("folder", id).text, title: directory.name)
        let children = directory.child ?? []
        let folders = children.filter { $0.isDir == true }
        let songs = children.filter { $0.isDir != true }.map(\.song)
        let key = "folder/\(id)"
        if !folders.isEmpty {
            page.sections.append(LocalSection(rows: folders.map { child in
                LocalRow(title: child.song.title, subtitle: child.song.artist, art: child.song.coverArt, open: Route("folder", child.id).text,
                         item: LocalItem(kind: "folder", id: child.id, title: child.song.title))
            }))
        }
        if !songs.isEmpty {
            page.sections.append(LocalSection(rows: LocalRows.songs(songs, list: key, app: app, numbered: true)))
            page.actions = [
                LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
                LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            ]
        }
        if children.isEmpty { page.empty = "Empty Folder" }
        return page
    }

    static func facet(_ app: AppState, _ route: Route) async -> LocalPage {
        await app.libraryIndex.ensureLoaded(scope: app.scope.scope)
        let index = app.libraryIndex
        guard let facet = LibraryFacet(rawValue: route.part(1) ?? "") else {
            return LocalPage(route: route.text, title: "Library", empty: "No such shelf.")
        }
        var page = LocalPage(route: route.text, title: facet.title)
        func albums(_ albums: [Album]) -> [LocalSection] {
            albums.isEmpty ? [] : [LocalSection(rows: albums.map { LocalRows.album($0, app: app) })]
        }
        func groups(_ groups: [LibraryFacets.Group], empty: String) {
            if let name = route.part(2), let group = groups.first(where: { $0.name == name }) {
                page.title = group.name
                page.sections = albums(group.albums)
            } else {
                page.sections = [LocalSection(rows: groups.map { group in
                    LocalRow(title: group.name, detail: "\(group.albums.count)", open: Route("facet", facet.rawValue, group.name).text)
                })]
                if groups.isEmpty { page.empty = empty }
            }
        }
        switch facet {
        case .compilations: page.sections = albums(index.compilations)
        case .soundtracks: page.sections = albums(index.soundtracks)
        case .live: page.sections = albums(index.live)
        case .singles: page.sections = albums(index.singles)
        case .labels: groups(index.labels, empty: "No record labels tagged")
        case .moods: groups(index.moods, empty: "No moods tagged")
        }
        if page.sections.isEmpty, page.empty == nil { page.empty = "No Albums" }
        return page
    }

    // MARK: - An album, an artist, a playlist

    static func album(_ app: AppState, id: String) async -> LocalPage {
        let client = app.client
        let route = Route.album(id)
        guard let detail = await app.cached(CacheKey.album(id), { try await client.albumDetail(id: id) }) else {
            return LocalPage(route: route, title: "Couldn't Load This Album", empty: "It could not be loaded, and there is no saved copy.")
        }
        let songs = detail.songs
        let key = "album/\(id)"
        titles[key] = detail.name
        let ref = AlbumRef(id: id, name: detail.name, artist: detail.artist, coverArt: detail.coverArt)
        var subtitle: [String] = []
        if let artist = detail.artist { subtitle.append(artist) }
        if let year = detail.year { subtitle.append(String(year)) }
        if let count = detail.songCount { subtitle.append(count == 1 ? "1 song" : "\(count) songs") }
        if let duration = detail.duration { subtitle.append(duration.asLongDuration) }
        var page = LocalPage(route: route, title: detail.name, subtitle: subtitle.joined(separator: " · "), art: detail.coverArt,
                             item: LocalItem(kind: "album", id: id, title: detail.name, artist: detail.artist,
                                             artistID: detail.artistId, albumID: id, art: detail.coverArt))
        let starred = app.userState.isStarred(id: id, serverValue: detail.starred != nil)
        page.actions = [
            LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
            LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            LocalAction("Start Radio", "albumRadio", ["album": .string(id)]),
            LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                        ["kind": "album", "id": .string(id), "on": .bool(!starred)], checked: starred),
        ] + LocalMenus.downloadActions(app, songs: songs, group: id, name: detail.name)
            + [
                LocalAction("Rate and Note", "open", ["route": .string(Route("rate", "album", id).text)]),
                LocalAction("Rank Its Songs", "open", ["route": .string(Route("rank", query: ["album": id]).text)]),
            ]
        if let artistID = detail.artistId, let artist = detail.artist {
            page.actions.append(LocalAction("Go to Artist", "open", ["route": .string(Route.artist(artistID))], prompt: artist))
        }
        let discs = Dictionary(grouping: songs) { $0.discNumber ?? 1 }.sorted { $0.key < $1.key }
        let rows = LocalRows.songs(songs, list: key, app: app, numbered: true, showsAlbum: false,
                                   showsArtist: songs.contains { $0.artist != detail.artist })
        if discs.count > 1 {
            var start = 0
            for (number, disc) in discs {
                page.sections.append(LocalSection(title: "Disc \(number)", rows: Array(rows[start..<start + disc.count])))
                start += disc.count
            }
        } else {
            page.sections.append(LocalSection(rows: rows))
        }

        // The side panels: details, the score, other copies, sonically similar, about.
        var facts: [LocalRow] = []
        if let first = songs.first, let suffix = first.suffix?.uppercased() {
            var format = suffix
            if let depth = first.bitDepth, let rate = first.samplingRate, depth > 0, rate > 0 {
                format += " · \(rate / 1000)\(rate % 1000 == 0 ? "" : ".\(rate % 1000 / 100)") / \(depth)"
            } else if let bitRate = first.bitRate { format += " · \(bitRate) kbps" }
            facts.append(LocalRow(title: "Format", detail: format))
        }
        if let genre = detail.genre { facts.append(LocalRow(title: "Genre", detail: genre, open: Route.genre(genre))) }
        if let labels = detail.recordLabels?.map(\.name), !labels.isEmpty { facts.append(LocalRow(title: "Label", detail: labels.joined(separator: ", "))) }
        if let date = detail.originalReleaseDate?.spelledOut ?? detail.releaseDate?.spelledOut { facts.append(LocalRow(title: "Released", detail: date)) }
        if let plays = detail.playCount { facts.append(LocalRow(title: "Plays", detail: String(plays))) }
        if let score = app.opinions.score(of: Opinions.Item(album: ref), serverStars: detail.userRating ?? 0) {
            facts.append(LocalRow(title: "Your Score", detail: score.text, open: Route("rate", "album", id).text,
                                  marks: [score.basis == .yours ? "yours" : "guess"]))
        } else {
            facts.append(LocalRow(title: "Your Score", detail: "Rate", open: Route("rate", "album", id).text))
        }
        if let note = app.opinions.note(Opinions.Item(album: ref)) { facts.append(LocalRow(title: "Your Note", subtitle: note)) }
        page.sections.append(LocalSection(title: "Details", style: .facts, rows: facts))

        async let info = try? client.albumInfo(id: id)
        async let record = app.sonic.about(album: id, name: detail.name, artist: detail.artist)
        async let similarAlbums = app.sonic.similarAlbumsWithSingles(to: id, limit: 6)
        async let duplicates = AlbumPage.DuplicatesCache.albums(app)
        var more: [Album] = []
        if let artistID = detail.artistId, let artist = try? await client.artistDetail(id: artistID) {
            more = SearchRanking.moreBy(artist.albums, than: Album(id: id, name: detail.name, artist: detail.artist))
        }
        if let pair = await duplicates?.first(where: { $0.copies.contains { $0.albumId == id } }) {
            let others = pair.copies.filter { $0.albumId != id }
            if !others.isEmpty {
                page.sections.append(LocalSection(title: "Other Copies", rows: others.map { copy in
                    LocalRows.album(AlbumRef(id: copy.albumId, name: copy.name, artist: copy.artist))
                }))
            }
        }
        if let similar = await similarAlbums, !similar.isEmpty {
            let singles = similar.compactMap(\.single)
            LocalAPI.remember(singles, as: "\(key)/similar")
            page.sections.append(LocalSection(title: "Sonically Similar", rows: similar.prefix(5).map { item in
                var row = LocalRows.album(item.album, app: app)
                if let single = item.single, let index = singles.firstIndex(of: single) {
                    row.open = nil
                    row.do = LocalAction("Play", "playList", ["list": .string("\(key)/similar"), "index": .of(index), "only": true])
                }
                return row
            }))
        }
        if case .about(let about) = await record {
            page.sections.append(LocalMorePages.about(about, title: "About This Album"))
        } else if let review = await info?.plainNotes, !review.isEmpty {
            page.sections.append(LocalSection(title: "About This Album", style: .text, text: review))
        }
        if !more.isEmpty, let artist = detail.artist {
            page.sections.append(LocalSection(title: "More by \(artist)", style: .shelf, rows: more.map { LocalRows.album($0, app: app) }))
        }
        return page
    }

    static func artist(_ app: AppState, id: String, all: Bool) async -> LocalPage {
        let client = app.client
        let route = Route.artist(id)
        guard let detail = await app.cached(CacheKey.artist(id), { try await client.artistDetail(id: id) }) else {
            return LocalPage(route: route, title: "Artist", empty: "It could not be loaded, and there is no saved copy.")
        }
        let ref = ArtistRef(id: id, name: detail.name, coverArt: detail.coverArt)
        async let chart = try? client.topSongs(artist: detail.name, count: 50)
        async let catalogue: [Song]? = app.cached(CacheKey.artistSongs(id)) { try await client.artistSongs(id: id) }
        async let info = try? client.artistInfo(id: id, similarCount: 15)
        async let similar = app.sonic.similarArtists(to: id)
        async let record = app.sonic.about(artist: id, name: detail.name)
        let albums = detail.album ?? []
        var page = LocalPage(route: route, title: detail.name,
                             subtitle: detail.albumCount.map { $0 == 1 ? "1 album" : "\($0) albums" }, art: detail.coverArt,
                             item: LocalItem(kind: "artist", id: id, title: detail.name, artistID: id, art: detail.coverArt))
        let starred = app.userState.isStarred(id: id, serverValue: detail.starred != nil)
        let songs = await catalogue ?? []
        let key = "artist/\(id)"
        titles[key] = detail.name
        titles["\(key)/top"] = detail.name
        LocalAPI.remember(songs, as: key)
        page.actions = [
            LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
            LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            LocalAction("Start Artist Radio", "artistRadio", ["artist": .string(id), "name": .string(detail.name)]),
            LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                        ["kind": "artist", "id": .string(id), "on": .bool(!starred)], checked: starred),
            LocalAction("Rate and Note", "open", ["route": .string(Route("rate", "artist", id).text)]),
            LocalAction("Rank Their Songs", "open", ["route": .string(Route("rank", query: ["artist": id]).text)]),
        ]
        let top = LibraryFacets.popular(chart: await chart ?? [], catalogue: songs)
        if !top.isEmpty {
            let shown = all ? top : Array(top.prefix(5))
            var section = LocalSection(title: "Top Songs", rows: LocalRows.songs(shown, list: "\(key)/top", app: app))
            if top.count > shown.count { section.more = Route("artist", id, query: ["songs": "all"]).text }
            page.sections.append(section)
        }
        for group in LibraryFacets.byReleaseKind(albums) {
            page.sections.append(LocalSection(title: group.kind.title, style: .shelf, rows: group.albums.map { LocalRows.album($0, app: app) }))
        }
        let found = try? await client.search(query: detail.name, artistCount: 0, albumCount: 0, songCount: 200)
        let appearsOn = LibraryFacets.appearsOn(found?.songs ?? [], artistID: id, excluding: Set(albums.map(\.id)))
        if !appearsOn.isEmpty {
            page.sections.append(LocalSection(title: "Appears On", style: .shelf, rows: appearsOn.map { LocalRows.album($0, app: app) }))
        }
        if let score = app.opinions.score(of: Opinions.Item(artist: ref)) {
            page.sections.append(LocalSection(title: "Your Score", style: .facts, rows: [
                LocalRow(title: "Your Score", detail: score.text, open: Route("rate", "artist", id).text, marks: [score.basis == .yours ? "yours" : "guess"]),
            ]))
        }
        let similarArtists = ((await info)?.similarArtist ?? []).filter { !$0.id.isEmpty }
        if !similarArtists.isEmpty {
            page.sections.append(LocalSection(title: "Similar Artists", rows: similarArtists.map { LocalRows.artist($0, app: app) }))
        }
        let sonic = await similar ?? []
        if !sonic.isEmpty {
            page.sections.append(LocalSection(title: "Sonically Similar", rows: sonic.map { item in
                LocalRows.artist(item, app: app)
            }))
        }
        if case .about(let about) = await record {
            page.sections.append(LocalMorePages.about(about, title: "About"))
        } else if let biography = (await info)?.plainBiography, !biography.isEmpty {
            page.sections.append(LocalSection(title: "About", style: .text, text: biography))
        }
        return page
    }

    static func playlist(_ app: AppState, id: String) async -> LocalPage {
        let route = Route.playlist(id)
        guard let detail = try? await app.client.playlistDetail(id: id) else {
            return LocalPage(route: route, title: "Playlist", empty: "It could not be loaded, and there is no saved copy.")
        }
        let songs = detail.entry ?? []
        let key = "playlist/\(id)"
        titles[key] = detail.name
        var subtitle: [String] = []
        if let comment = detail.comment, !comment.isEmpty { subtitle.append(comment) }
        subtitle.append(songs.count == 1 ? "1 song" : "\(songs.count) songs")
        if let duration = detail.duration, duration > 0 { subtitle.append(duration.asLongDuration) }
        var page = LocalPage(route: route, title: detail.name, subtitle: subtitle.joined(separator: " · "), art: detail.coverArt,
                             item: LocalItem(kind: "playlist", id: id, title: detail.name, art: detail.coverArt))
        let pinned = app.playlistArrangement.pinned.contains(id)
        page.actions = [
            LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
            LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            LocalAction("Start Radio", "listRadio", ["list": .string(key), "name": .string(detail.name)]),
        ] + LocalMenus.downloadActions(app, songs: songs, group: "playlist-\(id)", name: detail.name) + [
            LocalAction(pinned ? "Unpin" : "Pin to Top", "pinPlaylist", ["id": .string(id), "on": .bool(!pinned)]),
            LocalAction("Rename", "renamePlaylist", ["id": .string(id)], ask: "text", prompt: "Name"),
            LocalAction("Description", "describePlaylist", ["id": .string(id)], ask: "text", prompt: "Description"),
            LocalAction("Choose Cover", "playlistCover", ["id": .string(id)], ask: "path", prompt: "Image file"),
            LocalAction("Remove Cover", "playlistCover", ["id": .string(id), "remove": true]),
            LocalAction("Delete Playlist", "deletePlaylist", ["id": .string(id)], ask: "confirm",
                        prompt: "Delete \(detail.name)? The songs stay in your library.", destructive: true),
        ]
        var rows = LocalRows.songs(songs, list: key, app: app)
        for index in rows.indices { rows[index].item?.albumID = songs[index].albumId }
        page.sections = [LocalSection(rows: rows)]
        if songs.isEmpty { page.empty = "This playlist is empty." }
        return page
    }

    // MARK: - Search

    static func search(_ app: AppState, query: String) async -> LocalPage {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        var page = LocalPage(route: trimmed.isEmpty ? "search" : Route("search", query: ["q": trimmed]).text, title: "Search")
        guard !trimmed.isEmpty else {
            let recent = app.recentSearches.terms
            if !recent.isEmpty {
                page.sections.append(LocalSection(title: "Recent", rows: recent.map { text in
                    LocalRow(title: text, open: Route("search", query: ["q": text]).text)
                }, actions: [LocalAction("Clear", "clearRecentSearches")]))
            }
            page.sections.append(LocalSection(title: "Browse", rows: [
                LocalRow(title: "Browse Genres", open: "genres"),
                LocalRow(title: "Browse by Decade", open: "stations"),
            ]))
            return page
        }
        guard let found = await app.search.search(trimmed, scope: app.scope.scope) else {
            page.empty = "Can't Reach the Server. Search needs the server; downloads are in Library."
            return page
        }
        app.recentSearches.record(trimmed)
        if found.isOffline { page.banner = "Offline · showing what is downloaded" }
        if let correction = found.correction { page.subtitle = "Showing results for \(correction)" }
        let results = found.results
        let songs = results.song ?? []
        let albums = results.album ?? []
        let artists = results.artist ?? []
        let key = "search/\(trimmed)"
        if let artist = artists.first, artist.name.lowercased() == found.rankedFor.lowercased() {
            page.sections.append(LocalSection(title: "Top Result", rows: [LocalRows.artist(artist, app: app)]))
        } else if let album = albums.first, album.name.lowercased() == found.rankedFor.lowercased() {
            page.sections.append(LocalSection(title: "Top Result", rows: [LocalRows.album(album, app: app)]))
        }
        if !songs.isEmpty { page.sections.append(LocalSection(title: "Songs", rows: LocalRows.songs(songs, list: key, app: app))) }
        if !artists.isEmpty { page.sections.append(LocalSection(title: "Artists", rows: artists.map { LocalRows.artist($0, app: app) })) }
        if !albums.isEmpty { page.sections.append(LocalSection(title: "Albums", rows: albums.map { LocalRows.album($0, app: app) })) }
        let playlists = app.playlistStore.playlists.filter { $0.name.localizedCaseInsensitiveContains(trimmed) }
        if !playlists.isEmpty { page.sections.append(LocalSection(title: "Playlists", rows: playlists.map { LocalRows.playlist($0) })) }
        if !found.lyrics.isEmpty {
            let lyricSongs = found.lyrics.map(\.song)
            var rows = LocalRows.songs(lyricSongs, list: "\(key)/lyrics", app: app)
            for index in rows.indices { rows[index].subtitle = "“\(found.lyrics[index].line)”" }
            page.sections.append(LocalSection(title: "Lyrics", rows: rows))
        }
        page.sections.append(LocalSection(title: "More", rows: [
            LocalRow(title: "Songs and Albums to Get", subtitle: "Ask for music that isn't in your library",
                     open: Route("get", query: ["q": trimmed]).text),
            LocalRow(title: "Music Videos", subtitle: "YouTube", open: Route("videos", query: ["q": trimmed]).text),
        ]))
        if found.isEmpty { page.empty = "No Results" }
        return page
    }

    // MARK: - Downloads

    static func downloads(_ app: AppState, filter: String?) -> LocalPage {
        let folders = app.downloadFolders.folders
        let words = filter?.lowercased() ?? ""
        func matches(_ folder: DownloadFolders.Folder) -> Bool {
            words.isEmpty || folder.name.lowercased().contains(words) || (folder.artist?.lowercased().contains(words) ?? false)
        }
        var page = LocalPage(route: "downloads", title: "Downloads")
        if app.isServerUnreachable { page.banner = "Offline — playing from this computer" }
        page.actions = [
            LocalAction("Play All", "playDownloads"),
            LocalAction("Shuffle All", "shuffleDownloads"),
            LocalAction("Filter", "filterDownloads", ask: "text", prompt: "Albums, Playlists, Songs"),
            LocalAction("Remove All", "removeAllDownloads", ask: "confirm", prompt: "Remove all downloads? They stay on your server.",
                        destructive: true),
            LocalAction("Requests", "open", ["route": "requests"]),
        ]
        let albums = folders.albums.filter(matches)
        let playlists = folders.playlists.filter(matches)
        let songs = folders.songs.filter { words.isEmpty || $0.title.lowercased().contains(words) || ($0.artist?.lowercased().contains(words) ?? false) }
        if !albums.isEmpty { page.sections.append(LocalSection(title: "Albums", rows: albums.map(folderRow))) }
        if !playlists.isEmpty { page.sections.append(LocalSection(title: "Playlists", rows: playlists.map(folderRow))) }
        if !songs.isEmpty { page.sections.append(LocalSection(title: "Songs", rows: LocalRows.songs(songs, list: "downloads", app: app))) }
        if page.sections.isEmpty {
            page.empty = words.isEmpty ? "No Downloads. Download an album, playlist or song to keep it on this computer." : "No Results"
        }
        return page
    }

    static func download(_ app: AppState, id: String) -> LocalPage {
        let folders = app.downloadFolders.folders
        guard let folder = (folders.albums + folders.playlists).first(where: { $0.id == id }) else {
            return LocalPage(route: Route("download", id).text, title: "Downloads", empty: "This is no longer in your downloads.")
        }
        let key = "download/\(id)"
        var page = LocalPage(route: Route("download", id).text, title: folder.name, subtitle: folder.artist, art: folder.coverArt)
        page.actions = [
            LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
            LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            LocalAction(folder.kind == .album ? "Go to Album" : "Go to Playlist", "open",
                        ["route": .string(folder.kind == .album ? Route.album(folder.key) : Route.playlist(folder.key))]),
            LocalAction(folder.waiting.isEmpty ? "Remove Download" : "Cancel and Remove", "removeDownloadFolder",
                        ["id": .string(id)], ask: "confirm", prompt: "Remove \(folder.name) from this computer?", destructive: true),
        ]
        page.sections = [LocalSection(rows: LocalRows.songs(folder.songs, list: key, app: app))]
        if !folder.waiting.isEmpty {
            page.sections.append(LocalSection(title: "Waiting", rows: folder.waiting.map { song in
                LocalRow(title: song.title, subtitle: song.artist, detail: "Waiting…", item: LocalRows.item(song), marks: ["downloading"])
            }))
        }
        return page
    }

    // MARK: - Similar tracks

    /// Show Similar Tracks and the queue's Related: the same lists (`AppState.similarLists`),
    /// sonically similar, related and the comfort zone, each its own section.
    static func similar(_ app: AppState, songID: String) async -> LocalPage {
        var page = LocalPage(route: Route("similar", songID).text, title: "Similar Tracks")
        guard let song = await LocalAPI.songs([songID], app: app).first else {
            page.empty = "Couldn't find that song."
            return page
        }
        page.subtitle = [song.title, song.artist].compactMap { $0 }.joined(separator: " · ")
        let lists = await app.similarLists(to: song, limit: 50)
        for (index, list) in lists.enumerated() where !list.songs.isEmpty {
            let key = "similar/\(songID)/\(index)"
            titles[key] = "\(list.kind.rawValue) · \(song.title)"
            page.sections.append(LocalSection(title: list.kind.rawValue, rows: LocalRows.songs(list.songs, list: key, app: app),
                                              footer: list.kind.footer(song),
                                              actions: [LocalAction("Play All", "playList", ["list": .string(key), "index": 0])]))
        }
        if page.sections.isEmpty { page.empty = "There isn't another like it. This track is a snowflake." }
        return page
    }
}
