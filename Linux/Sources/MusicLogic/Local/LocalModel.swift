import Foundation

/// A page of the desktop app as data: a title, buttons, and sections of rows. What the
/// terminal draws, and what `mcli ... --json` prints.
struct LocalPage: Encodable {
    var route: String
    var title: String
    var subtitle: String?
    var art: String?
    /// The page's own buttons (Play, Shuffle, Start Radio, Favourite...).
    var actions: [LocalAction] = []
    var sections: [LocalSection] = []
    /// What the page says when it has nothing to show.
    var empty: String?
    /// A line over the page: offline, a saved copy, building...
    var banner: String?
    /// More is on its way: ask again on the next `changed` event.
    var loading: Bool?
    /// The page's item, for its menu (`m` on the page itself).
    var item: LocalItem?
}

struct LocalSection: Encodable {
    enum Style: String, Encodable {
        /// Rows one under another.
        case list
        /// A row of cards: albums, mixes, tiles.
        case shelf
        /// A paragraph.
        case text
        /// Rows with a share each (`LocalRow.value`): charts, the spread of scores.
        case bars
        /// Label and value pairs.
        case facts
        /// Settings: each row a `LocalSetting`.
        case form
        /// Lyrics: each row a line, with `time` when they are synced.
        case lyrics
    }

    var title: String?
    var style: Style = .list
    var rows: [LocalRow] = []
    var text: String?
    var footer: String?
    /// See All: a route.
    var more: String?
    var actions: [LocalAction]?
}

struct LocalRow: Encodable {
    var title: String
    var subtitle: String?
    /// The right-hand side: a duration, a count, a score.
    var detail: String?
    var art: String?
    /// Enter opens this route...
    var open: String?
    /// ...or does this.
    var `do`: LocalAction?
    /// What the row is, for its menu.
    var item: LocalItem?
    /// The list the row is in (`LocalAPI.remember`) and its place there.
    var list: String?
    var index: Int?
    /// "favourite", "downloaded", "downloading", "playing", "autoplay", "yours", "guess"...
    var marks: [String]?
    /// For bars: 0...1.
    var value: Double?
    var setting: LocalSetting?
    /// A lyric line's start, in seconds.
    var time: Double?
    /// Lines under it: a lyric's romanization, its translation, a note.
    var lines: [String]?
}

/// What a row or a page is about.
struct LocalItem: Codable, Equatable {
    /// song, album, artist, playlist, genre, mix, station, download, device, request.
    var kind: String
    var id: String
    var title: String?
    var artist: String?
    var artistID: String?
    var albumID: String?
    var art: String?
}

/// Something to do: what a button or a menu entry says and what it sends back to
/// `/v1/local/do`, the whole object as given.
struct LocalAction: Encodable {
    var label: String
    var name: String
    var args: [String: JSON] = [:]
    /// Asked for first: "text" (a name, a note), "confirm" (a yes), "path" (a file),
    /// "number" (a score), "choice" (one of `choices`).
    var ask: String?
    var prompt: String?
    var choices: [LocalChoice]?
    var destructive: Bool?
    var checked: Bool?

    init(_ label: String, _ name: String, _ args: [String: JSON] = [:], ask: String? = nil, prompt: String? = nil,
         choices: [LocalChoice]? = nil, destructive: Bool? = nil, checked: Bool? = nil) {
        self.label = label
        self.name = name
        self.args = args
        self.ask = ask
        self.prompt = prompt
        self.choices = choices
        self.destructive = destructive
        self.checked = checked
    }

    private struct Key: CodingKey {
        var stringValue: String
        var intValue: Int? { nil }
        init(_ string: String) { stringValue = string }
        init?(stringValue: String) { self.stringValue = stringValue }
        init?(intValue: Int) { nil }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: Key.self)
        try container.encode(label, forKey: Key("label"))
        try container.encode(name, forKey: Key("do"))
        for (key, value) in args where !["label", "do"].contains(key) {
            try container.encode(value, forKey: Key(key))
        }
        try container.encodeIfPresent(ask, forKey: Key("ask"))
        try container.encodeIfPresent(prompt, forKey: Key("prompt"))
        try container.encodeIfPresent(choices, forKey: Key("choices"))
        try container.encodeIfPresent(destructive, forKey: Key("destructive"))
        try container.encodeIfPresent(checked, forKey: Key("checked"))
    }
}

struct LocalChoice: Encodable {
    var label: String
    var value: JSON
}

/// A setting's row: what it is and where it stands.
struct LocalSetting: Encodable {
    /// toggle, choice, number, text, secret, button, info.
    var type: String
    var key: String
    var value: JSON
    var choices: [LocalChoice]?
    var min: Double?
    var max: Double?
    var step: Double?
    var unit: String?
}

/// What an action came to.
struct LocalDone: Encodable {
    var ok: Bool
    var message: String?
    /// A page to open now (Go to Album, a new playlist).
    var open: String?
    /// Something made (a key, a code) to show once.
    var value: String?

    static let done = LocalDone(ok: true)
    static func failed(_ message: String) -> LocalDone { LocalDone(ok: false, message: message) }
    static func said(_ message: String) -> LocalDone { LocalDone(ok: true, message: message) }
}

/// A page's address: "album/<id>", "albums?sort=newest", "search?q=words". Each part is
/// percent-encoded, so a genre named "Rock/Pop" is one part.
struct Route: Equatable {
    var parts: [String]
    var query: [String: String]

    init(_ text: String) {
        let pieces = text.split(separator: "?", maxSplits: 1).map(String.init)
        parts = (pieces.first ?? "").split(separator: "/").map { String($0).removingPercentEncoding ?? String($0) }
        var query: [String: String] = [:]
        if pieces.count > 1 {
            for pair in pieces[1].split(separator: "&") {
                let kv = pair.split(separator: "=", maxSplits: 1).map { String($0).removingPercentEncoding ?? String($0) }
                query[kv[0]] = kv.count > 1 ? kv[1] : ""
            }
        }
        self.query = query
        if parts.isEmpty { parts = ["home"] }
    }

    init(_ parts: String..., query: [String: String] = [:]) {
        self.parts = parts
        self.query = query
    }

    var head: String { parts.first ?? "home" }
    func part(_ index: Int) -> String? { index < parts.count ? parts[index] : nil }

    var text: String {
        let path = parts.map { $0.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(.init(charactersIn: "-_.~"))) ?? $0 }
            .joined(separator: "/")
        guard !query.isEmpty else { return path }
        let pairs = query.sorted { $0.key < $1.key }.map { key, value in
            "\(key)=\(value.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(.init(charactersIn: "-_.~"))) ?? value)"
        }
        return path + "?" + pairs.joined(separator: "&")
    }

    static func album(_ id: String) -> String { Route("album", id).text }
    static func artist(_ id: String) -> String { Route("artist", id).text }
    static func playlist(_ id: String) -> String { Route("playlist", id).text }
    static func genre(_ name: String) -> String { Route("genre", name).text }
}

// MARK: - Rows from the app's models

@MainActor
enum LocalRows {
    static func duration(_ seconds: Int?) -> String? {
        guard let seconds, seconds > 0 else { return nil }
        return seconds >= 3600
            ? String(format: "%d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60)
            : String(format: "%d:%02d", seconds / 60, seconds % 60)
    }

    static func item(_ song: Song) -> LocalItem {
        LocalItem(kind: "song", id: song.id, title: song.title, artist: song.artist, artistID: song.artistId,
                  albumID: song.albumId, art: song.coverArt)
    }

    /// Songs, each playing the list from itself, `list` remembered for it.
    static func songs(_ songs: [Song], list key: String, app: AppState, numbered: Bool = false,
                      showsAlbum: Bool = true, showsArtist: Bool = true, detail: ((Song) -> String?)? = nil) -> [LocalRow] {
        LocalAPI.remember(songs, as: key)
        let playing = app.player.currentSong?.id
        return songs.enumerated().map { index, song in
            var marks: [String] = []
            if app.userState.isStarred(id: song.id, serverValue: song.starred != nil) { marks.append("favourite") }
            if app.downloads.isDownloaded(song.id) { marks.append("downloaded") }
            if song.id == playing { marks.append("playing") }
            var subtitle: [String] = []
            if showsArtist, let artist = song.artist { subtitle.append(artist) }
            if showsAlbum, let album = song.album { subtitle.append(album) }
            let title = numbered ? "\(song.track.map(String.init) ?? "·")  \(song.title)" : song.title
            return LocalRow(
                title: title,
                subtitle: subtitle.isEmpty ? nil : subtitle.joined(separator: " · "),
                detail: detail?(song) ?? duration(song.duration),
                art: song.coverArt,
                do: LocalAction("Play", "playList", ["list": .string(key), "index": .of(index)]),
                item: item(song),
                list: key,
                index: index,
                marks: marks.isEmpty ? nil : marks
            )
        }
    }

    static func album(_ album: Album, app: AppState, detail: String? = nil) -> LocalRow {
        var subtitle: [String] = []
        if let artist = album.artist { subtitle.append(artist) }
        if let year = album.year, year > 0 { subtitle.append(String(year)) }
        var marks: [String] = []
        if app.userState.isStarred(id: album.id, serverValue: album.starred != nil) { marks.append("favourite") }
        return LocalRow(
            title: album.name,
            subtitle: subtitle.isEmpty ? nil : subtitle.joined(separator: " · "),
            detail: detail,
            art: album.coverArt,
            open: Route.album(album.id),
            item: LocalItem(kind: "album", id: album.id, title: album.name, artist: album.artist,
                            artistID: album.artistId, albumID: album.id, art: album.coverArt),
            marks: marks.isEmpty ? nil : marks
        )
    }

    static func album(_ ref: AlbumRef) -> LocalRow {
        LocalRow(title: ref.name, subtitle: ref.artist, art: ref.coverArt, open: Route.album(ref.id),
                 item: LocalItem(kind: "album", id: ref.id, title: ref.name, artist: ref.artist, albumID: ref.id, art: ref.coverArt))
    }

    static func artist(_ artist: Artist, app: AppState, detail: String? = nil) -> LocalRow {
        let starred = app.userState.isStarred(id: artist.id, serverValue: artist.starred != nil)
        return LocalRow(
            title: artist.name,
            subtitle: artist.albumCount.map { $0 == 1 ? "1 album" : "\($0) albums" },
            detail: detail,
            art: artist.coverArt,
            open: Route.artist(artist.id),
            item: LocalItem(kind: "artist", id: artist.id, title: artist.name, artistID: artist.id, art: artist.coverArt),
            marks: starred ? ["favourite"] : nil
        )
    }

    static func artist(_ ref: ArtistRef, subtitle: String? = nil) -> LocalRow {
        LocalRow(title: ref.name, subtitle: subtitle, art: ref.coverArt, open: Route.artist(ref.id),
                 item: LocalItem(kind: "artist", id: ref.id, title: ref.name, artistID: ref.id, art: ref.coverArt))
    }

    static func playlist(_ playlist: Playlist, pinned: Bool = false) -> LocalRow {
        var subtitle: [String] = []
        if let count = playlist.songCount { subtitle.append(count == 1 ? "1 song" : "\(count) songs") }
        if let duration = playlist.duration, duration > 0 { subtitle.append(duration.asLongDuration) }
        return LocalRow(
            title: playlist.name,
            subtitle: subtitle.isEmpty ? nil : subtitle.joined(separator: " · "),
            art: playlist.coverArt,
            open: Route.playlist(playlist.id),
            item: LocalItem(kind: "playlist", id: playlist.id, title: playlist.name, art: playlist.coverArt),
            marks: pinned ? ["pinned"] : nil
        )
    }

    static func station(_ station: Station) -> LocalRow {
        LocalRow(title: station.title, subtitle: station.subtitle,
                 do: LocalAction("Play", "station", ["station": json(station)]),
                 item: LocalItem(kind: "station", id: station.id, title: station.title))
    }

    static func origin(_ origin: PlayOrigin) -> LocalRow {
        switch origin {
        case let .album(id, name, artist, cover):
            return LocalRow(title: name, subtitle: artist ?? "Album", art: cover, open: Route.album(id),
                            item: LocalItem(kind: "album", id: id, title: name, artist: artist, albumID: id, art: cover))
        case let .playlist(id, name, cover):
            return LocalRow(title: name, subtitle: "Playlist", art: cover, open: Route.playlist(id),
                            item: LocalItem(kind: "playlist", id: id, title: name, art: cover))
        case let .artist(id, name, cover):
            return LocalRow(title: name, subtitle: "Artist", art: cover, open: Route.artist(id),
                            item: LocalItem(kind: "artist", id: id, title: name, artistID: id, art: cover))
        case let .station(station, cover):
            var row = self.station(station)
            row.art = cover
            row.subtitle = "Station"
            return row
        }
    }

    /// Any Codable model as JSON, to go in an action and come back.
    static func json<Value: Encodable>(_ value: Value) -> JSON {
        guard let data = try? JSONEncoder().encode(value),
              let decoded = try? JSONDecoder().decode(JSON.self, from: data) else { return .null }
        return decoded
    }

    static func decode<Value: Decodable>(_ type: Value.Type, from json: JSON?) -> Value? {
        guard let json, let data = try? JSONEncoder().encode(json) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }
}
