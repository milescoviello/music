import Foundation

/// The menus the window gives a song, an album, an artist, a playlist and a queue row
/// (`Menus`, `QueuePane`), as sections of actions.
@MainActor
enum LocalMenus {
    static func menu(for ask: JSON, app: AppState) async -> [[LocalAction]] {
        guard let item = LocalRows.decode(LocalItem.self, from: ask["item"]) else { return [] }
        let list = ask["list"]?.string
        let index = ask["index"]?.int
        switch item.kind {
        case "song":
            guard let song = await song(item, list: list, index: index, app: app) else { return [] }
            if list == "queue", let index { return queue(app, song, index: index) }
            return self.song(app, song, list: list, index: index)
        case "album":
            return album(app, item)
        case "artist":
            return artist(app, item)
        case "playlist":
            return playlist(app, item)
        case "genre":
            return [[LocalAction("Genre Radio", "station", ["station": LocalRows.json(Station.genre(item.id))])]]
        case "mix":
            let key = "mix/\(item.id)"
            if let mix = app.mixes.mix(id: item.id) { LocalAPI.remember(mix.songs, as: key) }
            return [[
                LocalAction("Play", "playList", ["list": .string(key), "index": 0]),
                LocalAction("Shuffle", "playList", ["list": .string(key), "shuffled": true]),
            ]]
        case "download":
            return [[LocalAction("Remove Download", "removeDownloadFolder", ["id": .string(item.id)], ask: "confirm",
                                 prompt: "Remove \(item.title ?? "it") from this computer?", destructive: true)]]
        default:
            return []
        }
    }

    static func song(_ item: LocalItem, list: String?, index: Int?, app: AppState) async -> Song? {
        if let list, let index, let songs = LocalAPI.remembered(list), songs.indices.contains(index), songs[index].id == item.id {
            return songs[index]
        }
        let queue = app.player.queue
        if list == "queue", let index, queue.order.indices.contains(index) { return queue.tracks[queue.order[index]] }
        return await LocalAPI.songs([item.id], app: app).first
    }

    static func ids(_ songs: [Song]) -> JSON { .of(songs.map(\.id)) }

    static func queueActions(_ app: AppState, _ songs: [Song]) -> [LocalAction] {
        var items = [LocalAction("Play Next", "playNext", ["songs": ids(songs)])]
        if app.player.canAddToUpNext { items.append(LocalAction("Add to Up Next", "addToUpNext", ["songs": ids(songs)])) }
        items.append(LocalAction("Add to Queue", "append", ["songs": ids(songs)]))
        return items
    }

    static func playlistActions(_ app: AppState, _ songs: [Song], suggested: String) -> [LocalAction] {
        let playlists = app.playlistArrangement.forPicker(app.playlistStore.playlists.filter { $0.readonly != true })
        return [
            LocalAction("Add to Playlist…", "addToPlaylist", ["songs": ids(songs)], ask: "choice", prompt: "Add to Playlist",
                        choices: playlists.map { LocalChoice(label: $0.name, value: .string($0.id)) }),
            LocalAction("New Playlist…", "newPlaylist", ["songs": ids(songs), "text": .string(suggested)], ask: "text", prompt: "Playlist name"),
        ]
    }

    /// The song menu (`Menus.song`), for a song anywhere but the queue.
    static func song(_ app: AppState, _ song: Song, list: String?, index: Int?) -> [[LocalAction]] {
        var sections: [[LocalAction]] = []
        if let count = song.playCount, count > 0 {
            sections.append([LocalAction("\(count) \(count == 1 ? "play" : "plays")", "none")])
        }
        var play: [LocalAction] = []
        if let list, let index { play.append(LocalAction("Play", "playList", ["list": .string(list), "index": .of(index)])) }
        else { play.append(LocalAction("Play", "playSongs", ["songs": ids([song])])) }
        sections.append(play + queueActions(app, [song]))

        var more = [
            LocalAction("Start Radio", "radio", ["song": .string(song.id)]),
            LocalAction("Sonic Adventure…", "open", ["route": .string(Route("adventure", song.id).text)]),
            LocalAction("Show Similar Tracks", "open", ["route": .string(Route("similar", song.id).text)]),
        ] + playlistActions(app, [song], suggested: song.album ?? song.title)
        if app.grab.isAvailable {
            if song.isOnItsOwn {
                more.append(LocalAction("Get the Full Album…", "open", ["route": .string(Route("get", query: ["album": song.id]).text)]))
            }
            if song.isLossy {
                more.append(LocalAction("Get It Lossless…", "open", ["route": .string(Route("get", query: ["lossless": song.id]).text)]))
            }
        }
        sections.append(more)

        let downloads = app.downloads
        if downloads.isDownloaded(song.id) {
            sections.append([LocalAction("Remove Download", "removeDownload", ["songs": ids([song])], destructive: true)])
        } else if downloads.isArriving(song.id) {
            sections.append([LocalAction("Cancel Download", "removeDownload", ["songs": ids([song])])])
        } else {
            sections.append([LocalAction("Download", "download", ["songs": ids([song])])])
        }

        let starred = app.userState.isStarred(song)
        sections.append([
            LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                        ["kind": "song", "id": .string(song.id), "on": .bool(!starred)], checked: starred),
            LocalAction("Rate and Note…", "open", ["route": .string(Route("rate", "song", song.id).text)]),
            LocalAction("About This Song", "open", ["route": .string(Route("about", song.id).text)]),
        ])
        sections.append(navigation(song))
        if let list, list.hasPrefix("playlist/"), let index {
            let id = String(list.dropFirst("playlist/".count))
            sections.append([
                LocalAction("Move to Top", "movePlaylistSong", ["playlist": .string(id), "from": .of(index), "to": 0]),
                LocalAction("Move Up", "movePlaylistSong", ["playlist": .string(id), "from": .of(index), "to": .of(max(0, index - 1))]),
                LocalAction("Move Down", "movePlaylistSong", ["playlist": .string(id), "from": .of(index), "to": .of(index + 1)]),
                LocalAction("Move to Bottom", "movePlaylistSong", ["playlist": .string(id), "from": .of(index), "to": -1]),
                LocalAction("Remove from Playlist", "removeFromPlaylist", ["playlist": .string(id), "index": .of(index), "song": .string(song.id)],
                            destructive: true),
            ])
        }
        return sections.filter { !$0.isEmpty }
    }

    static func navigation(_ song: Song) -> [LocalAction] {
        var items: [LocalAction] = []
        if let albumID = song.albumId, song.album != nil {
            items.append(LocalAction("Go to Album", "open", ["route": .string(Route.album(albumID))]))
        }
        if let artistID = song.artistId, song.artist != nil {
            items.append(LocalAction("Go to Artist", "open", ["route": .string(Route.artist(artistID))]))
        }
        return items
    }

    /// A queue row's menu (`QueuePane`): it moves the song already there, never adds it again.
    static func queue(_ app: AppState, _ song: Song, index: Int) -> [[LocalAction]] {
        let queue = app.player.queue
        let current = queue.position
        let count = queue.order.count
        // Destinations as the queue counts them: before the row is lifted out (`PlaybackQueue.move`).
        var moves: [LocalAction] = []
        if index > current + 1 {
            moves.append(LocalAction("Move to Next", "queueMove", ["from": .of(index), "to": .of(current + 1)]))
            moves.append(LocalAction("Move Up", "queueMove", ["from": .of(index), "to": .of(index - 1)]))
        }
        if index > current, index + 1 < count {
            moves.append(LocalAction("Move Down", "queueMove", ["from": .of(index), "to": .of(index + 2)]))
            moves.append(LocalAction("Move to End", "queueToEnd", ["from": .of(index)]))
        }
        var sections: [[LocalAction]] = [[
            LocalAction("Play Now", "queueJump", ["index": .of(index)]),
        ], moves]
        if index != current { sections[0].append(LocalAction("Remove from Queue", "queueRemove", ["index": .of(index)], destructive: true)) }
        let starred = app.userState.isStarred(song)
        sections.append([
            LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                        ["kind": "song", "id": .string(song.id), "on": .bool(!starred)], checked: starred),
            LocalAction("Rate and Note…", "open", ["route": .string(Route("rate", "song", song.id).text)]),
            LocalAction("Start Radio", "radio", ["song": .string(song.id)]),
        ] + playlistActions(app, [song], suggested: song.album ?? song.title))
        sections.append(navigation(song))
        return sections.filter { !$0.isEmpty }
    }

    /// An album's menu (`Menus.album`): the album fetched first, as a card has no tracks.
    static func album(_ app: AppState, _ item: LocalItem) -> [[LocalAction]] {
        let downloads = app.downloads
        let starred = app.userState.isStarred(id: item.id, serverValue: false)
        var sections: [[LocalAction]] = [
            [
                LocalAction("Play", "playAlbum", ["album": .string(item.id)]),
                LocalAction("Shuffle", "playAlbum", ["album": .string(item.id), "shuffled": true]),
                LocalAction("Start Radio", "albumRadio", ["album": .string(item.id)]),
            ],
            [
                LocalAction("Play Next", "albumTo", ["album": .string(item.id), "where": "next"]),
                LocalAction("Add to Queue", "albumTo", ["album": .string(item.id), "where": "end"]),
            ],
            [downloads.hasDownload(group: item.id)
                ? LocalAction("Remove Download", "removeDownloadGroup", ["group": .string(item.id)], destructive: true)
                : LocalAction("Download", "downloadAlbum", ["album": .string(item.id)])],
            [
                LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                            ["kind": "album", "id": .string(item.id), "on": .bool(!starred)], checked: starred),
                LocalAction("Rate and Note…", "open", ["route": .string(Route("rate", "album", item.id).text)]),
                LocalAction("Rank Its Songs", "open", ["route": .string(Route("rank", query: ["album": item.id]).text)]),
            ],
        ]
        if app.player.canAddToUpNext {
            sections[1].insert(LocalAction("Add to Up Next", "albumTo", ["album": .string(item.id), "where": "upNext"]), at: 1)
        }
        if let artistID = item.artistID {
            sections[3].append(LocalAction("Go to Artist", "open", ["route": .string(Route.artist(artistID))]))
        }
        return sections
    }

    static func artist(_ app: AppState, _ item: LocalItem) -> [[LocalAction]] {
        let starred = app.userState.isStarred(id: item.id, serverValue: false)
        return [
            [LocalAction("Start Artist Radio", "artistRadio", ["artist": .string(item.id), "name": .of(item.title)])],
            [
                LocalAction(starred ? "Remove Favourite" : "Favourite", "favourite",
                            ["kind": "artist", "id": .string(item.id), "on": .bool(!starred)], checked: starred),
                LocalAction("Rate and Note…", "open", ["route": .string(Route("rate", "artist", item.id).text)]),
                LocalAction("Rank Their Songs", "open", ["route": .string(Route("rank", query: ["artist": item.id]).text)]),
            ],
        ]
    }

    static func playlist(_ app: AppState, _ item: LocalItem) -> [[LocalAction]] {
        let pinned = app.playlistArrangement.pinned.contains(item.id)
        return [
            [
                LocalAction("Play", "playPlaylist", ["playlist": .string(item.id)]),
                LocalAction("Shuffle", "playPlaylist", ["playlist": .string(item.id), "shuffled": true]),
                LocalAction("Play Next", "playlistTo", ["playlist": .string(item.id), "where": "next"]),
                LocalAction("Add to Queue", "playlistTo", ["playlist": .string(item.id), "where": "end"]),
            ],
            [
                app.downloads.hasDownload(group: "playlist-\(item.id)")
                    ? LocalAction("Remove Download", "removeDownloadGroup", ["group": .string("playlist-\(item.id)")], destructive: true)
                    : LocalAction("Download", "downloadPlaylist", ["playlist": .string(item.id)]),
                LocalAction(pinned ? "Unpin" : "Pin to Top", "pinPlaylist", ["id": .string(item.id), "on": .bool(!pinned)]),
                LocalAction("Rename", "renamePlaylist", ["id": .string(item.id)], ask: "text", prompt: "Name"),
                LocalAction("Delete Playlist", "deletePlaylist", ["id": .string(item.id)], ask: "confirm",
                            prompt: "Delete \(item.title ?? "this playlist")? The songs stay in your library.", destructive: true),
            ],
        ]
    }

    /// Download, or what to do with one under way or done (`CollectionDownloadButton`).
    static func downloadActions(_ app: AppState, songs: [Song], group: String, name: String) -> [LocalAction] {
        guard !songs.isEmpty else { return [] }
        switch app.downloads.collectionState(of: songs, groupID: group) {
        case .none:
            return [LocalAction("Download", "downloadSongs", ["songs": ids(songs), "group": .string(group), "name": .string(name)])]
        case .working:
            return [LocalAction("Cancel Download", "removeDownloadGroup", ["group": .string(group)])]
        case .complete:
            return [LocalAction("Remove Download", "removeDownloadGroup", ["group": .string(group)], destructive: true)]
        }
    }
}
