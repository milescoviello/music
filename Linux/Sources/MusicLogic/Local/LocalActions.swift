import Foundation

/// What a page's button or a menu's entry does, by its `do`: the same calls the window's
/// buttons and menus make.
@MainActor
enum LocalActions {
    static func perform(_ ask: JSON, app: AppState) async -> LocalDone {
        let name = ask["do"]?.string ?? ""
        let player = app.player
        func songs() async -> [Song] {
            if let list = ask["list"]?.string, let remembered = LocalAPI.remembered(list) { return remembered }
            return await LocalAPI.songs(ask["songs"]?.strings ?? [], app: app)
        }
        func text() -> String? {
            let value = ask["text"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines)
            return value?.isEmpty == false ? value : nil
        }
        switch name {
        case "none":
            return .done
        case "open":
            return LocalDone(ok: true, open: ask["route"]?.string ?? "home")
        case "window":
            LocalAPI.openWindow?(ask["route"]?.string)
            return .said("Opened the window")

        // MARK: Playing
        case "playList":
            guard let list = ask["list"]?.string, let all = LocalAPI.remembered(list), !all.isEmpty else {
                return .failed("That list is gone: open the page again")
            }
            let index = min(max(0, ask["index"]?.int ?? 0), all.count - 1)
            let shuffled = ask["shuffled"]?.bool ?? false
            let only = ask["only"]?.bool ?? false
            let source = ask["source"]?.string ?? sourceName(list)
            if only {
                player.play(songs: [all[index]], startingAt: 0, source: source)
            } else {
                player.play(songs: all, startingAt: shuffled ? 0 : index, source: source, shuffled: shuffled)
            }
            return .done
        case "playSongs":
            let found = await songs()
            guard !found.isEmpty else { return .failed("No songs to play") }
            player.play(songs: found, startingAt: min(ask["index"]?.int ?? 0, found.count - 1),
                        source: ask["source"]?.string ?? "Terminal", shuffled: ask["shuffled"]?.bool ?? false)
            return .done
        case "playNext":
            let found = await songs()
            guard !found.isEmpty else { return .failed("No songs") }
            player.playNext(found)
            return .said(found.count == 1 ? "Playing next" : "\(found.count) songs playing next")
        case "addToUpNext":
            let found = await songs()
            guard !found.isEmpty else { return .failed("No songs") }
            player.addToUpNext(found)
            return .said("Added to Up Next")
        case "append":
            let found = await songs()
            guard !found.isEmpty else { return .failed("No songs") }
            player.append(found)
            return .said(found.count == 1 ? "Added to the queue" : "\(found.count) songs added to the queue")
        case "playAlbum", "albumTo":
            guard let id = ask["album"]?.string, let detail = try? await app.client.albumDetail(id: id), !detail.songs.isEmpty else {
                return .failed("Couldn't load the album")
            }
            LocalAPI.remember(detail.songs, as: "album/\(id)")
            return place(detail.songs, ask: ask, source: detail.name, app: app)
        case "playPlaylist", "playlistTo":
            guard let id = ask["playlist"]?.string, let detail = try? await app.client.playlistDetail(id: id),
                  let entries = detail.entry, !entries.isEmpty else { return .failed("Couldn't load the playlist") }
            LocalAPI.remember(entries, as: "playlist/\(id)")
            return place(entries, ask: ask, source: detail.name, app: app)
        case "station":
            guard let station = LocalRows.decode(Station.self, from: ask["station"]) else { return .failed("No such station") }
            app.stations.play(station)
            return .said("Starting \(station.title)")
        case "radio":
            guard let id = ask["song"]?.string, let song = await LocalAPI.songs([id], app: app).first else { return .failed("No song") }
            Menus.startRadio(app, from: song)
            return .said("Starting \(song.title) Radio")
        case "artistRadio":
            guard let id = ask["artist"]?.string else { return .failed("No artist") }
            let artistName: String
            if let given = ask["name"]?.string { artistName = given }
            else { artistName = (try? await app.client.artistDetail(id: id))?.name ?? "Artist" }
            let ref = ArtistRef(id: id, name: artistName)
            let mix = await app.radio.artistMix(ref, scope: app.scope.scope)
            app.startRadio(named: "\(artistName) Radio", songs: mix, station: .artistMix(ids: [id], names: [artistName]))
            return .said("Starting \(artistName) Radio")
        case "albumRadio":
            guard let id = ask["album"]?.string, let detail = try? await app.client.albumDetail(id: id) else {
                return .failed("Couldn't load the album")
            }
            AlbumPage.startRadio(app, album: AlbumRef(id: id, name: detail.name, artist: detail.artist, coverArt: detail.coverArt),
                                 songs: detail.songs)
            return .said("Starting \(detail.name) Radio")
        case "listRadio":
            let found = await songs()
            guard !found.isEmpty else { return .failed("No songs") }
            let title = "\(ask["name"]?.string ?? "Playlist") Radio"
            guard let seed = found.randomElement() else { return .failed("No songs") }
            let mix = await app.radio.mix(seed: seed, scope: app.scope.scope)
            app.startRadio(named: title, songs: mix, station: .radio(seedIDs: found.prefix(5).map(\.id), title: title))
            return .said("Starting \(title)")

        // MARK: The queue
        case "queueJump":
            guard let index = ask["index"]?.int, player.queue.order.indices.contains(index) else { return .failed("Not in the queue") }
            player.jump(toOrderIndex: index)
            return .done
        case "queueMove":
            guard let from = ask["from"]?.int, let to = ask["to"]?.int, player.queue.order.indices.contains(from), to >= 0 else {
                return .failed("Not in the queue")
            }
            player.moveInQueue(from: from, to: min(to, player.queue.order.count))
            return .done
        case "queueToEnd":
            guard let from = ask["from"]?.int, player.queue.order.indices.contains(from) else { return .failed("Not in the queue") }
            player.moveToEnd(fromOrderIndex: from)
            return .done
        case "queueRemove":
            guard let index = ask["index"]?.int, player.queue.order.indices.contains(index) else { return .failed("Not in the queue") }
            player.removeFromQueue(orderIndex: index)
            return .done

        // MARK: Favourites
        case "favourite":
            guard let id = ask["id"]?.string else { return .failed("Nothing to favourite") }
            let kind: SubsonicClient.StarKind
            switch ask["kind"]?.string {
            case "album": kind = .album
            case "artist": kind = .artist
            default: kind = .song
            }
            let starred = app.userState.isStarred(id: id, serverValue: !(ask["on"]?.bool ?? true))
            let wanted = ask["on"]?.bool ?? !starred
            if wanted != starred { app.userState.toggleStar(id: id, kind: kind, currentlyStarred: starred) }
            return .said(wanted ? "Favourite" : "Removed from Favourites")

        // MARK: Downloads
        case "download":
            let found = await songs()
            app.downloads.download(found)
            return .said(found.count == 1 ? "Downloading" : "Downloading \(found.count) songs")
        case "downloadSongs", "downloadList":
            let found = await songs()
            guard !found.isEmpty else { return .failed("No songs") }
            app.downloads.download(found, groupID: ask["group"]?.string, groupName: ask["name"]?.string)
            return .said("Downloading \(found.count) songs")
        case "downloadAlbum":
            guard let id = ask["album"]?.string, let detail = try? await app.client.albumDetail(id: id) else { return .failed("Couldn't load the album") }
            app.downloads.download(detail.songs, groupID: id, groupName: detail.name)
            return .said("Downloading \(detail.name)")
        case "downloadPlaylist":
            guard let id = ask["playlist"]?.string, let detail = try? await app.client.playlistDetail(id: id) else {
                return .failed("Couldn't load the playlist")
            }
            app.downloads.download(detail.entry ?? [], groupID: "playlist-\(id)", groupName: detail.name)
            return .said("Downloading \(detail.name)")
        case "removeDownload":
            app.downloads.remove(ask["songs"]?.strings ?? [])
            return .said("Removed the download")
        case "removeDownloadGroup":
            guard let group = ask["group"]?.string else { return .failed("No download") }
            app.downloads.removeGroup(group)
            return .said("Removed the download")
        case "removeDownloadFolder":
            guard let id = ask["id"]?.string,
                  let folder = (app.downloadFolders.folders.albums + app.downloadFolders.folders.playlists).first(where: { $0.id == id }) else {
                return .failed("No such download")
            }
            app.downloads.removeFolder(key: folder.key, otherwise: (folder.songs + folder.waiting).map(\.id))
            return .said("Removed \(folder.name)")
        case "removeAllDownloads":
            app.downloads.removeAll()
            return .said("Removed every download")
        case "playDownloads", "shuffleDownloads":
            let all = app.downloadFolders.folders.songs
            guard !all.isEmpty else { return .failed("Nothing downloaded") }
            player.play(songs: all, startingAt: 0, source: "Downloads", shuffled: name == "shuffleDownloads")
            return .done

        // MARK: Playlists
        case "addToPlaylist":
            let found = await songs()
            guard let id = ask["value"]?.string ?? ask["playlist"]?.string,
                  let playlist = app.playlistStore.playlists.first(where: { $0.id == id }) else { return .failed("No such playlist") }
            await app.playlistStore.add(found, to: playlist)
            return .said("Added to \(playlist.name)")
        case "newPlaylist":
            guard let name = text() else { return .failed("A playlist needs a name") }
            let found = await songs()
            guard let made = await app.playlistStore.create(name: name, songs: found) else { return .failed("Couldn't make the playlist") }
            return LocalDone(ok: true, message: "Made \(made.name)", open: Route.playlist(made.id))
        case "renamePlaylist", "describePlaylist":
            guard let id = ask["id"]?.string, let playlist = app.playlistStore.playlists.first(where: { $0.id == id }) else {
                return .failed("No such playlist")
            }
            if name == "renamePlaylist" {
                guard let newName = text() else { return .failed("A playlist needs a name") }
                await app.playlistStore.rename(playlist, to: newName, comment: playlist.comment)
            } else {
                await app.playlistStore.rename(playlist, to: playlist.name, comment: text())
            }
            return .said("Saved")
        case "deletePlaylist":
            guard let id = ask["id"]?.string, let playlist = app.playlistStore.playlists.first(where: { $0.id == id }) else {
                return .failed("No such playlist")
            }
            await app.playlistStore.delete(playlist)
            return LocalDone(ok: true, message: "Deleted \(playlist.name)", open: "playlists")
        case "pinPlaylist":
            guard let id = ask["id"]?.string, let playlist = app.playlistStore.playlists.first(where: { $0.id == id }) else {
                return .failed("No such playlist")
            }
            if (ask["on"]?.bool ?? true) != app.playlistArrangement.isPinned(playlist) { app.playlistArrangement.togglePin(playlist) }
            return .done
        case "playlistCover":
            guard let id = ask["id"]?.string else { return .failed("No such playlist") }
            if ask["remove"]?.bool == true {
                app.playlistArtwork.removeImage(for: id)
                return .said("Removed the cover")
            }
            guard let path = text(), let data = FileManager.default.contents(atPath: (path as NSString).expandingTildeInPath) else {
                return .failed("Couldn't read that file")
            }
            guard Texture(data: data) != nil else { return .failed("That isn't an image") }
            app.playlistArtwork.setImage(data: data, for: id)
            return .said("Cover set")
        case "removeFromPlaylist":
            guard let id = ask["playlist"]?.string, let index = ask["index"]?.int,
                  let all = LocalAPI.remembered("playlist/\(id)"), all.indices.contains(index) else { return .failed("Open the playlist again") }
            return await app.playlistStore.remove(all[index], shownAt: index, from: id) ? .said("Removed") : .failed("Couldn't remove it")
        case "movePlaylistSong":
            guard let id = ask["playlist"]?.string, let from = ask["from"]?.int, var to = ask["to"]?.int,
                  let all = LocalAPI.remembered("playlist/\(id)"), all.indices.contains(from) else { return .failed("Open the playlist again") }
            if to < 0 || to >= all.count { to = all.count - 1 }
            guard to != from else { return .done }
            // As the window's drag: before the song now at the place it goes to, or at the end.
            let anchorIndex = to > from ? to + 1 : to
            let anchor = all.indices.contains(anchorIndex) ? all[anchorIndex] : nil
            await app.playlistStore.move(all[from], shownAt: from, before: anchor, shownAt: anchorIndex, in: id)
            return .done
        case "refreshPlaylists":
            await app.playlistStore.load()
            return .done

        // MARK: Home and the library
        case "refreshHome":
            return LocalDone(ok: true, open: "home?refresh=1")
        case "moreMixes":
            app.mixes.loadMore(appState: app, scope: MixScope.current(app))
            return .said("Building more…")
        case "extendMix":
            guard let id = ask["id"]?.string else { return .failed("No mix") }
            app.mixes.extend(mixID: id, appState: app, scope: MixScope.current(app))
            return .said("Adding more…")
        case "mixesFrom":
            UserDefaults.standard.set(ask["value"]?.int ?? -1, forKey: MixScope.key)
            app.mixes.load(appState: app, scope: MixScope.current(app))
            return .done
        case "scope":
            guard let key = ask["value"]?.string, let option = app.scope.options.first(where: { $0.cacheKey == key }) else {
                return .failed("No such library")
            }
            app.scope.scope = option
            return .said("Library: \(option.shortName)")
        case "filterArtists":
            return LocalDone(ok: true, open: text().map { Route("artists", query: ["filter": $0]).text } ?? "artists")
        case "filterDownloads":
            return LocalDone(ok: true, open: text().map { Route("downloads", query: ["filter": $0]).text } ?? "downloads")
        case "clearRecentSearches":
            app.recentSearches.clear()
            return .done
        case "getRelease":
            guard let id = ask["id"]?.string, let item = app.radar.items.first(where: { $0.id == id }) else { return .failed("No such release") }
            return await app.radar.request(item) ? .said("Requested \(item.title)") : .failed("Couldn't ask for it")

        default:
            return await LocalMoreActions.perform(name, ask, app: app)
        }
    }

    /// Play, Play Next, Up Next or the end of the queue, as `ask["where"]` says.
    private static func place(_ songs: [Song], ask: JSON, source: String, app: AppState) -> LocalDone {
        switch ask["where"]?.string {
        case "next": app.player.playNext(songs); return .said("Playing next")
        case "upNext": app.player.addToUpNext(songs); return .said("Added to Up Next")
        case "end": app.player.append(songs); return .said("Added to the queue")
        default:
            app.player.play(songs: songs, startingAt: 0, source: source, shuffled: ask["shuffled"]?.bool ?? false)
            return .done
        }
    }

    /// What the player says it is playing from, for a list a page showed.
    private static func sourceName(_ list: String) -> String {
        let parts = list.split(separator: "/", maxSplits: 1).map(String.init)
        switch parts.first {
        case "album", "playlist", "artist", "mix", "download":
            return LocalPages.titles[list] ?? parts.first!.capitalized
        case "favourites": return "Favourites"
        case "search": return "Search"
        case "downloads": return "Downloads"
        case "tracks": return "Tracks"
        default: return LocalPages.titles[list] ?? "Library"
        }
    }
}
