import Foundation

/// What one listening page is about: an artist, an album or a song, named as the charts count it.
///
/// Carried by a route, so it holds only what a page needs to find the plays and to draw its
/// header before they are counted: the names and the ids a chart row or a library page has.
struct ListeningSubject: Hashable, Sendable {
    enum Kind: String, Hashable, Sendable {
        case artist, album, song

        var title: String {
            switch self {
            case .artist: return "Artist"
            case .album: return "Album"
            case .song: return "Song"
            }
        }

        /// "of 235 artists", for a rank.
        var plural: String {
            switch self {
            case .artist: return "artists"
            case .album: return "albums"
            case .song: return "songs"
            }
        }
    }

    let kind: Kind
    /// The artist's, album's or song's name.
    let title: String
    /// The artist, for an album or a song.
    var artist: String?
    var songID: String?
    var albumID: String?
    var artistID: String?
    var coverArt: String?

    static func artist(_ name: String, id: String?, coverArt: String? = nil) -> ListeningSubject {
        ListeningSubject(kind: .artist, title: name, artistID: id, coverArt: coverArt)
    }

    static func album(_ name: String, artist: String?, id: String?, artistID: String?, coverArt: String?) -> ListeningSubject {
        ListeningSubject(kind: .album, title: name, artist: artist, albumID: id, artistID: artistID, coverArt: coverArt)
    }

    static func song(_ title: String, artist: String, id: String?, albumID: String? = nil, artistID: String? = nil, coverArt: String? = nil) -> ListeningSubject {
        ListeningSubject(kind: .song, title: title, artist: artist, songID: id, albumID: albumID, artistID: artistID, coverArt: coverArt)
    }

    /// Whether a play is of this. An artist by its id or its name, since the plays from before
    /// ids were recorded have only the name; an album by its id, or by its name and artist, so a
    /// copy in the other library folder counts too; a song by its title and artist, as the
    /// charts count songs.
    func matches(_ play: ChartPlay) -> Bool {
        switch kind {
        case .artist:
            if let artistID, play.artistID == artistID { return true }
            return SearchRanking.normalised(play.artist) == normalisedTitle
        case .album:
            if let albumID, play.albumID == albumID { return true }
            guard play.album != Charts.unknownAlbum, SearchRanking.normalised(play.album) == normalisedTitle else { return false }
            if let artistID, play.artistID == artistID { return true }
            return SearchRanking.normalised(play.artist) == normalisedArtist
        case .song:
            return SearchRanking.normalised(play.title) == normalisedTitle
                && SearchRanking.normalised(play.artist) == normalisedArtist
        }
    }

    private var normalisedTitle: String { SearchRanking.normalised(title) }
    private var normalisedArtist: String { SearchRanking.normalised(artist ?? "") }
}

/// Plays in one month, for the bars on a listening page.
struct MonthPlays: Sendable, Equatable {
    let month: Date
    let plays: Int
}

/// The statistics past the all-time figures: one artist, album or song on its own, the years
/// side by side, what is rising and falling, on repeat and new, a single day, the decades the
/// music is from, and how much of the library has been heard.
///
/// Plain Foundation, over `ChartPlay`, so the phone and the desktop show the same numbers and
/// the logic tests run them with invented plays.
enum ListeningInsights {
    // MARK: - One artist, album or song

    struct Focus: Sendable {
        var plays = 0
        var seconds = 0
        var first: Date?
        /// The song it began with: the first play's title.
        var firstSong: String?
        var last: Date?
        /// Separate days it was played on.
        var days = 0
        /// Among all of its kind, all time, by plays: 1 is the most played. Nil when never played.
        var rank: Int?
        /// How many artists, albums or songs have been played at all.
        var ofKind = 0
        /// Its share of every play.
        var share = 0.0
        /// From the month of its first play to this one, empty months included.
        var byMonth: [MonthPlays] = []
        /// The day it was played most, and how many times.
        var biggestDay: (date: Date, plays: Int)?
        /// For an artist or an album: its songs, most played first.
        var topSongs: [ChartRow] = []
        /// For an artist: its albums, most played first.
        var topAlbums: [ChartRow] = []
        /// The album of the latest play, for a song's way to its album: a chart row names none.
        var album: String?
        var albumID: String?
    }

    static func focus(_ subject: ListeningSubject, in plays: [ChartPlay], now: Date = .now, calendar: Calendar = .current) -> Focus {
        var out = Focus()
        let mine = plays.filter(subject.matches)
        guard !mine.isEmpty, !plays.isEmpty else { return out }

        let ordered = mine.sorted { $0.at < $1.at }
        out.plays = ordered.count
        out.seconds = ordered.reduce(0) { $0 + max($1.duration, 0) }
        out.first = ordered.first?.at
        out.firstSong = ordered.first?.title
        out.last = ordered.last?.at
        if let latest = ordered.last, latest.album != Charts.unknownAlbum {
            out.album = latest.album
            out.albumID = latest.albumID
        }
        out.share = Double(ordered.count) / Double(plays.count)

        var perDay: [Date: Int] = [:]
        for play in ordered { perDay[calendar.startOfDay(for: play.at), default: 0] += 1 }
        out.days = perDay.count
        if let top = perDay.max(by: { $0.value != $1.value ? $0.value < $1.value : $0.key > $1.key }) {
            out.biggestDay = (date: top.key, plays: top.value)
        }

        // The rank: one more than the number of others played more often. Counted under the
        // charts' keys, so it agrees with the All Time chart.
        let key: (ChartPlay) -> String
        switch subject.kind {
        case .artist: key = Charts.artistKey
        case .album: key = Charts.albumKey
        case .song: key = Charts.trackKey
        }
        var counts: [String: Int] = [:]
        for play in plays {
            let name = key(play)
            if !name.isEmpty { counts[name, default: 0] += 1 }
        }
        let own = Set(ordered.map(key))
        out.ofKind = counts.count
        out.rank = 1 + counts.filter { !own.contains($0.key) && $0.value > out.plays }.count

        out.byMonth = months(ordered, now: now, calendar: calendar)

        let all = ChartPeriod(span: .all, start: .distantPast, end: .distantFuture)
        if subject.kind != .song {
            out.topSongs = Charts.topTracks(ordered, in: all, limit: 10)
        }
        if subject.kind == .artist {
            out.topAlbums = Charts.topAlbums(ordered, in: all, limit: 10)
        }
        return out
    }

    /// Plays per month from the first play's month to `now`'s, oldest first.
    static func months(_ plays: [ChartPlay], now: Date = .now, calendar: Calendar = .current) -> [MonthPlays] {
        func month(of date: Date) -> Date {
            calendar.date(from: calendar.dateComponents([.year, .month], from: date)) ?? date
        }
        guard let first = plays.map(\.at).min() else { return [] }
        var buckets: [Date: Int] = [:]
        for play in plays { buckets[month(of: play.at), default: 0] += 1 }
        var out: [MonthPlays] = []
        var cursor = month(of: min(first, now))
        let last = month(of: max(now, first))
        while cursor <= last {
            out.append(MonthPlays(month: cursor, plays: buckets[cursor] ?? 0))
            guard let next = calendar.date(byAdding: .month, value: 1, to: cursor) else { break }
            cursor = next
        }
        return out
    }

    // MARK: - Then and now

    /// One year, with its top artists and songs, for the years side by side.
    struct Era: Identifiable, Sendable {
        let year: Int
        let plays: Int
        let seconds: Int
        let artists: [ChartRow]
        let songs: [ChartRow]

        var id: Int { year }
    }

    /// Every year with plays in it, oldest first, each with its top `top` artists and songs.
    static func eras(_ plays: [ChartPlay], top: Int = 5, calendar: Calendar = .current) -> [Era] {
        var byYear: [Int: [ChartPlay]] = [:]
        for play in plays { byYear[calendar.component(.year, from: play.at), default: []].append(play) }
        let all = ChartPeriod(span: .all, start: .distantPast, end: .distantFuture)
        return byYear.keys.sorted().map { year in
            let these = byYear[year] ?? []
            return Era(
                year: year, plays: these.count, seconds: these.reduce(0) { $0 + max($1.duration, 0) },
                artists: Charts.topArtists(these, in: all, limit: top),
                songs: Charts.topTracks(these, in: all, limit: top)
            )
        }
    }

    // MARK: - On the rise, cooling off

    /// An artist played more, or less, lately than in the stretch before.
    struct Mover: Identifiable, Sendable {
        let artist: ChartRow
        /// Plays in the latest stretch, and in the one before it.
        let recent: Int
        let before: Int

        var change: Int { recent - before }
        var id: String { artist.id }
    }

    /// The last `days` days against the `days` before them, by artist. Rising: played more now,
    /// at least `minimum` times, the biggest gain first. Cooling: played less now, after at least
    /// `minimum` plays before, the biggest drop first.
    static func movers(
        _ plays: [ChartPlay], now: Date = .now, days: Int = 30, minimum: Int = 5, limit: Int = 5
    ) -> (rising: [Mover], cooling: [Mover]) {
        let span = TimeInterval(days) * 86_400
        let middle = now.addingTimeInterval(-span)
        let start = middle.addingTimeInterval(-span)
        var tally: [String: (recent: Int, before: Int, latest: ChartPlay)] = [:]
        for play in plays where play.at >= start && play.at <= now {
            let name = Charts.artistKey(play)
            var entry = tally[name] ?? (recent: 0, before: 0, latest: play)
            if play.at >= middle { entry.recent += 1 } else { entry.before += 1 }
            if play.at > entry.latest.at { entry.latest = play }
            tally[name] = entry
        }
        let movers = tally.map { name, entry in
            Mover(
                artist: ChartRow(id: name, title: entry.latest.artist, subtitle: nil, plays: entry.recent,
                                 artistID: entry.latest.artistID, coverArt: entry.latest.coverArt),
                recent: entry.recent, before: entry.before
            )
        }
        let rising = movers
            .filter { $0.recent > $0.before && $0.recent >= minimum }
            .sorted { $0.change != $1.change ? $0.change > $1.change : ($0.recent, $0.artist.title) > ($1.recent, $1.artist.title) }
        let cooling = movers
            .filter { $0.before > $0.recent && $0.before >= minimum }
            .sorted { $0.change != $1.change ? $0.change < $1.change : ($0.before, $0.artist.title) > ($1.before, $1.artist.title) }
        return (Array(rising.prefix(limit)), Array(cooling.prefix(limit)))
    }

    // MARK: - On repeat

    /// The songs played most in the last `days` days, played at least `minimum` times.
    static func onRepeat(_ plays: [ChartPlay], now: Date = .now, days: Int = 14, minimum: Int = 2, limit: Int = 10) -> [ChartRow] {
        let period = ChartPeriod(span: .week, start: now.addingTimeInterval(-TimeInterval(days) * 86_400), end: now.addingTimeInterval(1))
        return Charts.topTracks(plays, in: period, limit: limit).filter { $0.plays >= minimum }
    }

    // MARK: - New to you

    /// An artist heard for the first time lately.
    struct Discovery: Identifiable, Sendable {
        let artist: String
        var artistID: String?
        var coverArt: String?
        let firstHeard: Date
        /// The song it began with.
        let firstSong: String
        /// Every play of it since.
        let plays: Int

        var id: String { SearchRanking.normalised(artist) }
    }

    /// Artists whose first play in the whole log came in the last `days` days, the most played
    /// first, then the newest. By name, so an artist the log has under two ids is not new twice.
    /// `count` is how many there are in all; the list stops at `limit`.
    static func newArtists(_ plays: [ChartPlay], now: Date = .now, days: Int = 30, limit: Int = 15) -> (artists: [Discovery], count: Int) {
        let since = now.addingTimeInterval(-TimeInterval(days) * 86_400)
        var first: [String: ChartPlay] = [:]
        var counts: [String: Int] = [:]
        var latest: [String: ChartPlay] = [:]
        for play in plays {
            let name = SearchRanking.normalised(play.artist)
            guard !name.isEmpty else { continue }
            counts[name, default: 0] += 1
            if first[name].map({ play.at < $0.at }) ?? true { first[name] = play }
            if latest[name].map({ play.at > $0.at }) ?? true { latest[name] = play }
        }
        let found = first
            .filter { $0.value.at >= since && $0.value.at <= now }
            .map { name, play in
                Discovery(artist: play.artist, artistID: latest[name]?.artistID ?? play.artistID,
                          coverArt: latest[name]?.coverArt ?? play.coverArt,
                          firstHeard: play.at, firstSong: play.title, plays: counts[name] ?? 1)
            }
            .sorted { $0.plays != $1.plays ? $0.plays > $1.plays : $0.firstHeard > $1.firstHeard }
        return (Array(found.prefix(limit)), found.count)
    }

    // MARK: - One day

    struct Day: Sendable {
        let date: Date
        /// The day's plays, in the order they were played.
        let plays: [ChartPlay]
        let seconds: Int
        let artists: [ChartRow]
    }

    static func day(_ date: Date, in plays: [ChartPlay], calendar: Calendar = .current) -> Day {
        let start = calendar.startOfDay(for: date)
        let end = calendar.date(byAdding: .day, value: 1, to: start) ?? start.addingTimeInterval(86_400)
        let these = plays.filter { $0.at >= start && $0.at < end }.sorted { $0.at < $1.at }
        let period = ChartPeriod(span: .week, start: start, end: end)
        return Day(
            date: start, plays: these, seconds: these.reduce(0) { $0 + max($1.duration, 0) },
            artists: Charts.topArtists(these, in: period, limit: 5)
        )
    }

    // MARK: - Release decades

    struct Decade: Identifiable, Sendable, Equatable {
        /// The decade's first year: 1990 for the 1990s.
        let start: Int
        let plays: Int
        let seconds: Int

        var id: Int { start }
        var title: String { "\(start)s" }
    }

    /// Plays by the decade the music came out in, oldest first, from the library's albums: an
    /// album's original release year where the tags have one, else its year. `unknown` counts
    /// the plays whose album the library does not have, or has with no year.
    static func decades(_ plays: [ChartPlay], albums: [Album]) -> (decades: [Decade], unknown: Int) {
        let years = AlbumYears(albums)
        var tally: [Int: (plays: Int, seconds: Int)] = [:]
        var unknown = 0
        for play in plays {
            guard let year = years.year(of: play) else {
                unknown += 1
                continue
            }
            let start = year - year % 10
            var entry = tally[start] ?? (plays: 0, seconds: 0)
            entry.plays += 1
            entry.seconds += max(play.duration, 0)
            tally[start] = entry
        }
        let decades = tally.keys.sorted().map { Decade(start: $0, plays: tally[$0]!.plays, seconds: tally[$0]!.seconds) }
        return (decades, unknown)
    }

    /// The library's albums by id, and by name and artist for a copy in the other library
    /// folder, whose id the one-of-each album list does not hold. Also the Listening Age's.
    struct AlbumYears: Sendable {
        var byID: [String: Int] = [:]
        var byName: [String: Int] = [:]

        init(_ albums: [Album]) {
            for album in albums {
                guard let year = album.originalReleaseDate?.year ?? album.year, year > 0 else { continue }
                byID[album.id] = year
                byName[Self.key(album.name, album.artist ?? "")] = year
                if let artistID = album.artistId { byName[Self.key(album.name, artistID: artistID)] = year }
            }
        }

        func year(of play: ChartPlay) -> Int? {
            year(albumID: play.albumID, album: play.album, artist: play.artist, artistID: play.artistID)
        }

        func year(albumID: String?, album: String, artist: String, artistID: String?) -> Int? {
            if let albumID, let year = byID[albumID] { return year }
            guard album != Charts.unknownAlbum else { return nil }
            if let artistID, let year = byName[Self.key(album, artistID: artistID)] { return year }
            return byName[Self.key(album, artist)]
        }

        static func key(_ album: String, _ artist: String) -> String {
            "\(SearchRanking.normalised(album))\u{1F}\(SearchRanking.normalised(artist))"
        }

        static func key(_ album: String, artistID: String) -> String {
            "\(SearchRanking.normalised(album))\u{1F}id:\(artistID)"
        }
    }

    // MARK: - Library explored

    struct Explored: Sendable {
        var songsHeard = 0
        var songs = 0
        var albumsHeard = 0
        var albums = 0
        var artistsHeard = 0
        var artists = 0
        /// Albums never played, by the artists played most: the favourite artists first, each
        /// one's newest albums first.
        var unplayed: [Album] = []

        var songShare: Double { songs > 0 ? min(1, Double(songsHeard) / Double(songs)) : 0 }
        var albumShare: Double { albums > 0 ? min(1, Double(albumsHeard) / Double(albums)) : 0 }
        var artistShare: Double { artists > 0 ? min(1, Double(artistsHeard) / Double(artists)) : 0 }
    }

    /// How much of the library has been played: songs, albums and album artists, over the
    /// one-of-each album list, so a record held in both folders counts once. Then the albums
    /// by the `favourites` most played artists that have never been played, compilations left out.
    static func explored(_ plays: [ChartPlay], albums: [Album], favourites: Int = 10, limit: Int = 20) -> Explored {
        var out = Explored()
        guard !albums.isEmpty else { return out }

        // What has been played: songs by title and artist, albums by id and by name with each
        // artist they were played under (id and name), artists by name.
        var songs = Set<String>()
        var albumIDs = Set<String>()
        var albumArtists: [String: Set<String>] = [:]
        var artistPlays: [String: Int] = [:]
        var artistIDs: [String: Set<String>] = [:]
        for play in plays {
            songs.insert(Charts.trackKey(play))
            if let id = play.albumID { albumIDs.insert(id) }
            if play.album != Charts.unknownAlbum {
                var names = albumArtists[SearchRanking.normalised(play.album)] ?? []
                names.insert(SearchRanking.normalised(play.artist))
                if let id = play.artistID { names.insert("id:\(id)") }
                albumArtists[SearchRanking.normalised(play.album)] = names
            }
            let artist = SearchRanking.normalised(play.artist)
            artistPlays[artist, default: 0] += 1
            if let id = play.artistID { artistIDs[artist, default: []].insert(id) }
        }

        func played(_ album: Album) -> Bool {
            if albumIDs.contains(album.id) { return true }
            guard let names = albumArtists[SearchRanking.normalised(album.name)] else { return false }
            if let id = album.artistId, names.contains("id:\(id)") { return true }
            return names.contains(SearchRanking.normalised(album.artist ?? ""))
        }

        var libraryArtists = Set<String>()
        for album in albums {
            out.songs += album.songCount ?? 0
            if played(album) { out.albumsHeard += 1 }
            libraryArtists.insert(SearchRanking.normalised(album.artist ?? ""))
        }
        libraryArtists.remove("")
        out.albums = albums.count
        out.artists = libraryArtists.count
        out.artistsHeard = libraryArtists.filter { (artistPlays[$0] ?? 0) > 0 }.count
        out.songsHeard = min(songs.count, out.songs)

        // The favourite artists, most played first, and the albums of theirs never played.
        let favourite = artistPlays
            .sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }
            .prefix(favourites)
            .map(\.key)
        var picked: [Album] = []
        var seen = Set<String>()
        for artist in favourite {
            let ids = artistIDs[artist] ?? []
            let theirs = albums
                .filter { album in
                    album.isCompilation != true
                        && (SearchRanking.normalised(album.artist ?? "") == artist || album.artistId.map { ids.contains($0) } == true)
                        && !played(album)
                }
                .sorted { ($0.originalReleaseDate?.year ?? $0.year ?? 0) > ($1.originalReleaseDate?.year ?? $1.year ?? 0) }
            for album in theirs where seen.insert(album.id).inserted {
                picked.append(album)
            }
        }
        out.unplayed = Array(picked.prefix(limit))
        return out
    }
}
