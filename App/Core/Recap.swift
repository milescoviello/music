import Foundation

/// A year in music, from the play log: what Spotify calls Wrapped. Everything here is
/// counted from plays the apps recorded themselves, on every device that shares its
/// taste, so it starts when the log does and says so.
struct Recap: Sendable {
    struct Play: Sendable {
        var songID: String?
        var title: String
        var artist: String
        var album: String
        var albumID: String?
        var coverArt: String?
        var genre: String?
        /// Seconds.
        var duration: Int
        var at: Date
        var artistID: String?
    }

    struct Entry: Sendable, Identifiable, Equatable {
        var id: String
        /// For a song, the copy played last, to play it again.
        var songID: String?
        var name: String
        var detail: String?
        var coverArt: String?
        var albumID: String?
        var plays: Int
        var minutes: Int
        /// Plays and minutes in each month of the year, January first: the receipt's breakdown.
        var monthlyPlays: [Int] = []
        var monthlyMinutes: [Int] = []
        /// The first play of it anywhere in the log, this year or before.
        var firstPlayed: Date?

        /// 1–12, the month it was played most; nil when it never was.
        var peakMonth: Int? {
            let byMinutes = monthlyMinutes.reduce(0, +) > 0 ? monthlyMinutes : monthlyPlays
            guard let best = byMinutes.max(), best > 0, let index = byMinutes.firstIndex(of: best) else { return nil }
            return index + 1
        }
    }

    struct Month: Sendable, Equatable {
        var month: Int
        var artist: String
        var minutes: Int
    }

    var year: Int
    /// The first play of the year in the log: before it, nothing was recorded.
    var since: Date?
    var plays: Int
    var minutes: Int
    var songCount: Int
    var artistCount: Int
    var albumCount: Int
    var topSongs: [Entry]
    var topArtists: [Entry]
    var topAlbums: [Entry]
    var topGenres: [Entry]
    var biggestDay: (date: Date, minutes: Int)?
    var longestStreak: Int
    /// 0–23, the hour most listened in.
    var favouriteHour: Int?
    var months: [Month]

    // What the 2026 Wrapped added (asked for 12-02: "make sure we have all the things it
    // covers"), worked out in `RecapStories.swift`.
    /// The year's first song, from the first play: Spotify's Intro Track.
    var introTrack: Entry?
    /// Each genre's most played song, by the genre's id, for a sample of its sound.
    var genreSongs: [String: Entry] = [:]
    /// Early skips by hand this year (`SkipLog`), beside the plays.
    var skips = 0
    var artistCards: [ArtistCard] = []
    var soundStatus: SoundStatus?
    var listeningAge: ListeningAge?
    var place: ListeningPlace?
    var book: YearBook?
    var timeMachine: TimeMachine?
    /// The year's hundred top artists with their plays, for the listeners like you (`Company`).
    var artistPlays: [(name: String, plays: Int)] = []

    var isEmpty: Bool { plays == 0 }

    /// `skips`: when each early skip was, every year. `releaseYear`: a play's album's year,
    /// from the library's album list, for the Listening Age; without it there is none.
    static func make(_ all: [Play], year: Int, calendar: Calendar = .current, limit: Int = 20,
                     skips skipDates: [Date] = [], releaseYear: ((Play) -> Int?)? = nil) -> Recap {
        let plays = all.filter { calendar.component(.year, from: $0.at) == year }.sorted { $0.at < $1.at }
        func minutes(_ group: [Play]) -> Int { group.reduce(0) { $0 + $1.duration } / 60 }

        // When each song, artist and album was first played, over the whole log.
        var firstSong: [String: Date] = [:], firstArtist: [String: Date] = [:], firstAlbum: [String: Date] = [:]
        func earliest(_ key: String?, _ date: Date, in table: inout [String: Date]) {
            guard let key else { return }
            if let known = table[key], known <= date { return }
            table[key] = date
        }
        for play in all {
            earliest(songKey(play), play.at, in: &firstSong)
            earliest(artistKey(play), play.at, in: &firstArtist)
            earliest(albumKey(play), play.at, in: &firstAlbum)
        }
        func monthly(_ group: [Play]) -> (plays: [Int], minutes: [Int]) {
            var counts = [Int](repeating: 0, count: 12), seconds = [Int](repeating: 0, count: 12)
            for play in group {
                let month = calendar.component(.month, from: play.at) - 1
                counts[month] += 1
                seconds[month] += play.duration
            }
            return (counts, seconds.map { $0 / 60 })
        }

        func rank(byMinutes: Bool = false, _ key: (Play) -> String?, _ make: (String, [Play]) -> Entry) -> [Entry] {
            Dictionary(grouping: plays.compactMap { play in key(play).map { ($0, play) } }, by: \.0)
                .map { make($0.key, $0.value.map(\.1)) }
                .sorted { a, b in
                    let (first, second) = byMinutes ? (a.minutes, b.minutes) : (a.plays, b.plays)
                    let (third, fourth) = byMinutes ? (a.plays, b.plays) : (a.minutes, b.minutes)
                    return first != second ? first > second : (third != fourth ? third > fourth : a.name < b.name)
                }
        }

        // Copies of a song or an album in the two libraries count as one.
        let songs = rank(songKey) { key, group in
            let months = monthly(group)
            return Entry(id: key, songID: group.last?.songID, name: group[0].title, detail: group[0].artist, coverArt: group.last?.coverArt,
                         albumID: group.last?.albumID, plays: group.count, minutes: minutes(group),
                         monthlyPlays: months.plays, monthlyMinutes: months.minutes, firstPlayed: firstSong[key])
        }
        // Artists by time listened, as they are shown: by plays, a band of short songs
        // outranked one with fewer, longer ones while showing fewer minutes.
        let artists = rank(byMinutes: true, artistKey) { key, group in
            let months = monthly(group)
            return Entry(id: key, name: group[0].artist, detail: nil, coverArt: group.last?.coverArt,
                         albumID: nil, plays: group.count, minutes: minutes(group),
                         monthlyPlays: months.plays, monthlyMinutes: months.minutes, firstPlayed: firstArtist[key])
        }
        // A play with no known album names none, so it is no album here either.
        let albums = rank(albumKey) { key, group in
            let months = monthly(group)
            return Entry(id: key, name: group[0].album, detail: group[0].artist, coverArt: group.last?.coverArt,
                         albumID: group.last?.albumID, plays: group.count, minutes: minutes(group),
                         monthlyPlays: months.plays, monthlyMinutes: months.minutes, firstPlayed: firstAlbum[key])
        }
        // Genres by time too, as they are shown with their minutes.
        let genres = rank(byMinutes: true, { $0.genre.flatMap { $0.isEmpty ? nil : $0 } }) { key, group in
            Entry(id: key, name: key, detail: nil, coverArt: nil, albumID: nil, plays: group.count, minutes: minutes(group))
        }

        let byDay = Dictionary(grouping: plays) { calendar.startOfDay(for: $0.at) }
        let biggest = byDay.map { (date: $0.key, minutes: minutes($0.value)) }
            .max { $0.minutes != $1.minutes ? $0.minutes < $1.minutes : $0.date > $1.date }

        let longest = longestRun(Set(byDay.keys), calendar: calendar)

        let byHour = Dictionary(grouping: plays) { calendar.component(.hour, from: $0.at) }
        let hour = byHour.max { $0.value.count != $1.value.count ? $0.value.count < $1.value.count : $0.key > $1.key }?.key

        let months = Dictionary(grouping: plays) { calendar.component(.month, from: $0.at) }
            .compactMap { month, group -> Month? in
                let top = Dictionary(grouping: group, by: \.artist).max { minutes($0.value) < minutes($1.value) }
                return top.map { Month(month: month, artist: $0.key, minutes: minutes($0.value)) }
            }
            .sorted { $0.month < $1.month }

        var recap = Recap(
            year: year, since: plays.first?.at, plays: plays.count, minutes: minutes(plays),
            songCount: songs.count, artistCount: artists.count, albumCount: albums.count,
            topSongs: Array(songs.prefix(limit)), topArtists: Array(artists.prefix(limit)),
            topAlbums: Array(albums.prefix(limit)), topGenres: Array(genres.prefix(5)),
            biggestDay: biggest, longestStreak: longest, favouriteHour: hour, months: months
        )
        guard !plays.isEmpty else { return recap }

        let entries = Dictionary(uniqueKeysWithValues: songs.map { ($0.id, $0) })
        recap.introTrack = songKey(plays[0]).flatMap { entries[$0] }
        for genre in recap.topGenres {
            let top = plays.filter { $0.genre == genre.id }.compactMap(songKey)
            let best = Dictionary(grouping: top) { $0 }.max { a, b in a.value.count != b.value.count ? a.value.count < b.value.count : a.key > b.key }
            if let best, let entry = entries[best.key] { recap.genreSongs[genre.id] = entry }
        }
        recap.skips = skipDates.filter { calendar.component(.year, from: $0) == year }.count
        let earlier = all.filter { calendar.component(.year, from: $0.at) < year }
        recap.artistCards = ArtistCard.make(artists.prefix(5), plays: plays, recap: recap, hasEarlierYears: !earlier.isEmpty, calendar: calendar)
        recap.soundStatus = SoundStatus.make(recap, plays: plays, artists: artists, hasEarlierYears: !earlier.isEmpty, calendar: calendar)
        if let releaseYear {
            recap.listeningAge = ListeningAge.make(year: year, plays: plays,
                                                   lastYear: all.filter { calendar.component(.year, from: $0.at) == year - 1 },
                                                   releaseYear: releaseYear)
        }
        recap.artistPlays = artists.sorted { $0.plays > $1.plays }.prefix(100).map { (name: $0.name, plays: $0.plays) }
        recap.place = ListeningPlace.make(recap)
        recap.book = YearBook.make(recap, calendar: calendar)
        recap.timeMachine = TimeMachine.make(earlier, calendar: calendar)
        return recap
    }

    /// How plays are told apart as one song, artist or album, here and in the stories.
    static func songKey(_ play: Play) -> String? { "\(play.artist.lowercased())|\(play.title.lowercased())" }
    static func artistKey(_ play: Play) -> String? { play.artist.isEmpty ? nil : play.artist.lowercased() }
    static func albumKey(_ play: Play) -> String? {
        play.album == Charts.unknownAlbum ? nil : "\(play.artist.lowercased())|\(play.album.lowercased())"
    }

    /// The years there is a Wrapped of, newest first: this one whatever was played, and every
    /// other year with a play in the log (asked for 12-01: other years too).
    static func years(_ all: [ListeningYear], thisYear: Int) -> [ListeningYear] {
        all.filter { $0.plays > 0 || $0.year == thisYear }.sorted { $0.year > $1.year }
    }

    /// "9 PM", for the favourite hour.
    static func hourName(_ hour: Int) -> String {
        let suffix = hour < 12 ? "AM" : "PM"
        let twelve = hour % 12 == 0 ? 12 : hour % 12
        return "\(twelve) \(suffix)"
    }
}
