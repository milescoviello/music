import Foundation

/// The play log in figures, all time: how much, how often, how wide and how faithful.
///
/// One pass over the whole log (up to 150,000 plays), so it is worked out off the main
/// thread and kept until the log changes. Plain Foundation: the desktop app shares it.
struct ListeningNumbers: Sendable, Equatable {
    struct Day: Sendable, Equatable {
        var date: Date
        var seconds: Int
    }

    /// Days from the first play to today, both counted.
    var days = 0
    /// Of those, days with at least one play.
    var daysListened = 0
    var longestStreak = 0
    /// The day with the most listening.
    var biggestDay: Day?
    /// 1 = Sunday ... 7 = Saturday (Calendar's numbering), and its share of the plays.
    var favouriteWeekday: Int?
    var weekdayShare = 0.0
    var songs = 0
    var artists = 0
    var albums = 0
    var topArtist: String?
    var topArtistShare = 0.0
    /// The ten most played artists' share of the plays.
    var topTenShare = 0.0
    /// Plays from 10 PM to 5 AM.
    var nightShare = 0.0
    /// Plays of songs played ten times or more.
    var repeatShare = 0.0
    /// Artists first heard this calendar year: worth showing only when the log began before it.
    var newArtistsThisYear = 0
    var first: Date?
    var plays = 0
    var seconds = 0

    var minutesPerDay: Int { days > 0 ? seconds / 60 / days : 0 }
    var listenedShare: Double { days > 0 ? Double(daysListened) / Double(days) : 0 }

    static func of(_ log: [ListeningHistory.Play], now: Date = .now, calendar: Calendar = .current) -> ListeningNumbers {
        var out = ListeningNumbers()
        guard !log.isEmpty else { return out }
        out.plays = log.count

        var perDay: [Date: Int] = [:]
        var weekdays = [Int](repeating: 0, count: 8)
        var night = 0
        var perSong: [String: Int] = [:]
        var perArtist: [String: Int] = [:]
        var artistNames: [String: String] = [:]
        var firstHeard: [String: Date] = [:]
        var albums = Set<String>()
        var first = log[0].at

        for play in log {
            let seconds = max(play.duration, 0)
            out.seconds += seconds
            first = min(first, play.at)
            perDay[calendar.startOfDay(for: play.at), default: 0] += seconds
            let parts = calendar.dateComponents([.weekday, .hour], from: play.at)
            if let weekday = parts.weekday { weekdays[weekday] += 1 }
            if let hour = parts.hour, hour >= 22 || hour < 5 { night += 1 }
            let artist = play.artist.lowercased()
            let song = play.songID.isEmpty ? "\(artist)\u{1F}\(play.title.lowercased())" : play.songID
            perSong[song, default: 0] += 1
            perArtist[artist, default: 0] += 1
            if artistNames[artist] == nil { artistNames[artist] = play.artist }
            if let known = firstHeard[artist] { if play.at < known { firstHeard[artist] = play.at } } else { firstHeard[artist] = play.at }
            albums.insert("\(artist)\u{1F}\(play.album.lowercased())")
        }

        out.first = first
        let today = calendar.startOfDay(for: now)
        let start = calendar.startOfDay(for: first)
        out.days = (calendar.dateComponents([.day], from: start, to: today).day ?? 0) + 1
        out.daysListened = perDay.count
        if let biggest = perDay.max(by: { $0.value < $1.value }) {
            out.biggestDay = Day(date: biggest.key, seconds: biggest.value)
        }

        var longest = 0, run = 0
        var previous: Date?
        for day in perDay.keys.sorted() {
            if let previous, calendar.date(byAdding: .day, value: 1, to: previous) == day { run += 1 } else { run = 1 }
            longest = max(longest, run)
            previous = day
        }
        out.longestStreak = longest

        let total = Double(log.count)
        if let top = weekdays.indices.dropFirst().max(by: { weekdays[$0] < weekdays[$1] }) {
            out.favouriteWeekday = top
            out.weekdayShare = Double(weekdays[top]) / total
        }
        out.nightShare = Double(night) / total
        out.songs = perSong.count
        out.artists = perArtist.count
        out.albums = albums.count
        out.repeatShare = Double(perSong.values.filter { $0 >= 10 }.reduce(0, +)) / total

        let ranked = perArtist.sorted { $0.value > $1.value }
        if let top = ranked.first {
            out.topArtist = artistNames[top.key]
            out.topArtistShare = Double(top.value) / total
        }
        out.topTenShare = Double(ranked.prefix(10).reduce(0) { $0 + $1.value }) / total

        let year = calendar.component(.year, from: now)
        out.newArtistsThisYear = firstHeard.values.filter { calendar.component(.year, from: $0) == year }.count
        return out
    }
}
