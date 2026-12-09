import Foundation

// The stories the 2026 Wrapped added, worked out from the play log the same way on both
// clients (asked for 12-02: "make sure we have all the things it covers"). What needs other
// people's listening -- Audio Twin, the party, top-fan percentages -- has nothing here to
// work from and is left out.

extension Recap {
    /// One of the top five artists as a trading card: how the year was spent with them, and
    /// the one thing that set them apart.
    struct ArtistCard: Sendable, Equatable, Identifiable {
        var id: String
        /// 1–5.
        var rank: Int
        var name: String
        var coverArt: String?
        var minutes: Int
        var plays: Int
        /// Different songs of theirs played.
        var songs: Int
        /// Of all the year's minutes, 0–1.
        var share: Double
        var topSong: String?
        var topSongPlays = 0
        var firstPlayed: Date?
        /// First played this year.
        var isNew = false
        var peakMonth: Int?
        /// The most days in a row they were played.
        var longestRun = 0
        var standout: String

        /// `hasEarlierYears`: whether the log reaches back before the year; in a log that starts
        /// in it, every artist was "new this year".
        static func make(_ top: ArraySlice<Entry>, plays: [Play], recap: Recap, hasEarlierYears: Bool, calendar: Calendar) -> [ArtistCard] {
            top.enumerated().map { place, entry in
                let theirs = plays.filter { Recap.artistKey($0) == entry.id }
                let bySong = Dictionary(grouping: theirs) { Recap.songKey($0) ?? "" }
                let best = bySong.max { a, b in a.value.count != b.value.count ? a.value.count < b.value.count : a.key > b.key }
                let share = Double(entry.minutes) / Double(max(recap.minutes, 1))
                let isNew = hasEarlierYears && (entry.firstPlayed.map { calendar.component(.year, from: $0) == recap.year } ?? false)
                let run = Recap.longestRun(Set(theirs.map { calendar.startOfDay(for: $0.at) }), calendar: calendar)
                let topped = recap.months.filter { $0.artist.lowercased() == entry.id }.map(\.month)

                var card = ArtistCard(
                    id: entry.id, rank: place + 1, name: entry.name, coverArt: entry.coverArt,
                    minutes: entry.minutes, plays: entry.plays, songs: bySong.count, share: share,
                    topSong: best?.value.first?.title, topSongPlays: best?.value.count ?? 0,
                    firstPlayed: entry.firstPlayed, isNew: isNew, peakMonth: entry.peakMonth, longestRun: run, standout: ""
                )
                card.standout = standout(card, topped: topped, calendar: calendar)
                return card
            }
        }

        /// What sets them apart, the first of these that holds.
        private static func standout(_ card: ArtistCard, topped: [Int], calendar: Calendar) -> String {
            let percent = Int((card.share * 100).rounded())
            if card.rank == 1, percent >= 15 {
                return "\(percent)% of everything you played"
            }
            if card.isNew, let first = card.firstPlayed {
                return "New to you this year, since \(first.formatted(.dateTime.month(.wide).day()))"
            }
            if topped.count >= 2 {
                return "Your top artist in \(Recap.list(topped.map { calendar.monthSymbols[$0 - 1] }))"
            }
            if card.longestRun >= 5 {
                return "Played \(card.longestRun) days in a row"
            }
            if let month = topped.first {
                return "Your top artist in \(calendar.monthSymbols[month - 1])"
            }
            if let month = card.peakMonth {
                return "Played most in \(calendar.monthSymbols[month - 1])"
            }
            return "\(card.songs.formatted()) different songs"
        }
    }

    /// How committed the year's listening was, as a relationship: Spotify's Sound Status,
    /// one of six, from how the days were shared between artists, how many were new and how
    /// often a song was skipped.
    struct SoundStatus: Sendable, Equatable {
        enum Kind: String, Sendable, CaseIterable {
            case married, loveTriangle, single, complicated, situationship, steady
        }

        var kind: Kind
        var line: String

        var title: String {
            switch kind {
            case .married: return "Married"
            case .loveTriangle: return "Love Triangle"
            case .single: return "Single"
            case .complicated: return "It's Complicated"
            case .situationship: return "Situationship"
            case .steady: return "Going Steady"
            }
        }

        static func make(_ recap: Recap, plays: [Play], artists: [Entry], hasEarlierYears: Bool, calendar: Calendar) -> SoundStatus? {
            guard let top = artists.first, recap.minutes > 0 else { return nil }
            let total = Double(recap.minutes)
            let topShare = Double(top.minutes) / total
            let started = recap.plays + recap.skips
            let skipRate = started > 0 ? Double(recap.skips) / Double(started) : 0

            // The days whose most played artist was the year's.
            let days = Dictionary(grouping: plays) { calendar.startOfDay(for: $0.at) }
            let loyal = days.values.filter { day in
                let byArtist = Dictionary(grouping: day) { Recap.artistKey($0) ?? "" }
                let best = byArtist.max { a, b in
                    let (x, y) = (a.value.reduce(0) { $0 + $1.duration }, b.value.reduce(0) { $0 + $1.duration })
                    return x != y ? x < y : a.key > b.key
                }
                return best?.key == top.id
            }.count
            let loyalty = Double(loyal) / Double(max(days.count, 1))

            // Two close favourites first: each of them owns half the days, which alone reads as married.
            if artists.count > 1 {
                let second = artists[1]
                if Double(second.minutes) >= Double(top.minutes) * 0.75, Double(top.minutes + second.minutes) / total >= 0.25 {
                    return SoundStatus(kind: .loveTriangle,
                                       line: "\(top.name) and \(second.name) split your time almost evenly: \(top.minutes.formatted()) and \(second.minutes.formatted()) minutes.")
                }
            }
            if loyalty >= 0.3, skipRate < 0.2 {
                return SoundStatus(kind: .married, line: "\(percentText(loyalty)) of your listening days went to \(top.name), and you rarely pressed skip.")
            }
            // New artists only mean something when the log reaches back before the year.
            if hasEarlierYears, topShare < 0.12 {
                let new = artists.filter { first in first.firstPlayed.map { calendar.component(.year, from: $0) == recap.year } ?? false }.count
                if Double(new) / Double(max(artists.count, 1)) >= 0.4 {
                    return SoundStatus(kind: .single,
                                       line: "\(new.formatted()) of your \(artists.count.formatted()) artists were new to you, and none of them got more than \(percentText(topShare)) of your time.")
                }
            }
            if skipRate >= 0.3 {
                return SoundStatus(kind: .complicated, line: "You skipped \(recap.skips.formatted()) songs, \(percentText(skipRate)) of what you started.")
            }
            // The top artist's time packed into two months of a year that ran longer.
            let byMonth = top.monthlyMinutes.enumerated().sorted { $0.element > $1.element }
            let activeMonths = recap.months.count
            if activeMonths >= 4, byMonth.count >= 2, Double(byMonth[0].element + byMonth[1].element) >= Double(top.minutes) * 0.6 {
                let names = [byMonth[0].offset, byMonth[1].offset].sorted().map { calendar.monthSymbols[$0] }
                return SoundStatus(kind: .situationship, line: "\(top.name) took over in \(names[0]) and \(names[1]), then things cooled off.")
            }
            let favourites = artists.prefix(3).map(\.name)
            return SoundStatus(kind: .steady, line: "You kept coming back to \(Recap.list(favourites)).")
        }
    }

    /// How old the music sounds: Spotify's Listening Age, from the release years of what was
    /// played. People hold on to the music of their late teens, so the age is the years since
    /// the middle of what was played, plus eighteen.
    struct ListeningAge: Sendable, Equatable {
        var age: Int
        /// The release year in the middle of the year's listening, by time.
        var era: Int
        var lastYearAge: Int?
        var lastYearEra: Int?

        static let formativeAge = 18

        var eraName: String { Self.name(era) }

        enum Change: Sendable { case younger, older, same }

        var change: Change? {
            guard let lastYearAge else { return nil }
            return age < lastYearAge ? .younger : age > lastYearAge ? .older : .same
        }

        /// The comparison with last year, for after the guess.
        var changeLine: String? {
            guard let change, let lastYearAge, let lastYearEra else { return nil }
            let before = Self.name(lastYearEra)
            switch change {
            case .younger:
                return before == eraName
                    ? "You aged in reverse: \(lastYearAge) last year, still mostly \(eraName)."
                    : "You aged in reverse: your listening moved from \(before) to \(eraName)."
            case .older:
                return before == eraName
                    ? "You grew up a little: \(lastYearAge) last year, still mostly \(eraName)."
                    : "You grew up: your listening went back from \(before) to \(eraName)."
            case .same:
                return "The same age as last year: still mostly \(eraName)."
            }
        }

        static func make(year: Int, plays: [Play], lastYear: [Play], releaseYear: (Play) -> Int?) -> ListeningAge? {
            guard let era = middle(plays, releaseYear: releaseYear) else { return nil }
            var age = ListeningAge(age: Self.age(in: year, era: era), era: era)
            if let before = middle(lastYear, releaseYear: releaseYear) {
                age.lastYearAge = Self.age(in: year - 1, era: before)
                age.lastYearEra = before
            }
            return age
        }

        static func age(in year: Int, era: Int) -> Int {
            min(99, max(13, year - era + formativeAge))
        }

        /// The release year that half the dated listening time falls on either side of; nil
        /// with too little dated to say.
        static func middle(_ plays: [Play], releaseYear: (Play) -> Int?) -> Int? {
            let dated = plays.compactMap { play in releaseYear(play).map { (year: $0, weight: max(play.duration, 1)) } }
            guard dated.count >= 20 else { return nil }
            let total = dated.reduce(0) { $0 + $1.weight }
            var running = 0
            for entry in dated.sorted(by: { $0.year < $1.year }) {
                running += entry.weight
                if running * 2 >= total { return entry.year }
            }
            return dated.last?.year
        }

        /// "the late 90s", "the early 2010s".
        static func name(_ year: Int) -> String {
            let part = year % 10 < 4 ? "early" : year % 10 < 7 ? "mid" : "late"
            let decade = year - year % 10
            let decadeName = decade < 2000 ? String(format: "%02d", decade % 100) + "s" : "\(decade)s"
            return "the \(part) \(decadeName)"
        }
    }

    /// The kind of place the year sounded like, from the top genre and the hour it was
    /// mostly played: Spotify's Listening Place, without its film.
    struct ListeningPlace: Sendable, Equatable {
        var name: String
        var reason: String
        /// An SF Symbol, for the phone.
        var symbol: String

        private struct Family {
            var words: [String]
            var night: (String, String)
            var day: (String, String)
        }

        // Matched in order on the genre's name: the first family with a word in it.
        private static let families: [Family] = [
            Family(words: ["hip hop", "hip-hop", "rap", "trap", "drill", "grime"],
                   night: ("A car parked outside a gas station at 2 AM", "car.fill"),
                   day: ("A crowded bus with one earbud in", "bus.fill")),
            Family(words: ["house", "techno", "electro", "edm", "dance", "trance", "drum", "dubstep", "garage", "hyperpop"],
                   night: ("A warehouse after the doors close", "building.2.fill"),
                   day: ("A rooftop at golden hour", "sun.horizon.fill")),
            Family(words: ["metal", "punk", "hardcore", "grunge", "emo", "rock"],
                   night: ("A basement show with the lights cut", "bolt.fill"),
                   day: ("A garage with the door rolled up", "guitars.fill")),
            Family(words: ["r&b", "rnb", "soul", "funk"],
                   night: ("A hotel bar after midnight", "wineglass.fill"),
                   day: ("A slow Sunday kitchen", "cup.and.saucer.fill")),
            Family(words: ["jazz", "blues", "swing", "bossa"],
                   night: ("A small club on its last set", "music.mic"),
                   day: ("A corner table in a café", "cup.and.saucer.fill")),
            Family(words: ["classical", "orchestra", "soundtrack", "score", "ambient", "new age", "piano"],
                   night: ("A century-old library after closing", "books.vertical.fill"),
                   day: ("A train window through the mountains", "tram.fill")),
            Family(words: ["country", "folk", "americana", "bluegrass", "singer-songwriter", "acoustic"],
                   night: ("A porch under string lights", "lightbulb.fill"),
                   day: ("A long two-lane highway", "road.lanes")),
            Family(words: ["latin", "reggaeton", "salsa", "afro", "dancehall", "reggae", "cumbia", "bachata"],
                   night: ("A street party that won't end", "party.popper.fill"),
                   day: ("A boardwalk by the beach", "beach.umbrella.fill")),
            Family(words: ["lo-fi", "lofi", "chill", "downtempo", "trip hop"],
                   night: ("A desk lamp and a rainy window", "cloud.rain.fill"),
                   day: ("A shower with great acoustics", "shower.fill")),
            Family(words: ["indie", "alternative", "shoegaze", "dream", "bedroom", "post"],
                   night: ("An all-night diner booth", "fork.knife"),
                   day: ("A record store on a rainy afternoon", "opticaldisc.fill")),
            Family(words: ["pop"],
                   night: ("A city at night through a car window", "car.side.fill"),
                   day: ("A drive with the windows down", "sun.max.fill")),
        ]

        static func isNight(_ hour: Int) -> Bool { hour >= 20 || hour < 5 }

        static func make(_ recap: Recap) -> ListeningPlace? {
            guard let genre = recap.topGenres.first?.name, let hour = recap.favouriteHour else { return nil }
            let lowered = genre.lowercased()
            let night = isNight(hour)
            let when = night ? "mostly after dark" : hour < 12 ? "mostly in the morning" : "mostly in the daytime"
            let reason = "Because you played \(genre) most, \(when)."
            if let family = families.first(where: { family in family.words.contains { lowered.contains($0) } }) {
                let (name, symbol) = night ? family.night : family.day
                return ListeningPlace(name: name, reason: reason, symbol: symbol)
            }
            return night
                ? ListeningPlace(name: "An empty city street at 3 AM", reason: reason, symbol: "moon.stars.fill")
                : ListeningPlace(name: "A long walk with nowhere to be", reason: reason, symbol: "figure.walk")
        }
    }

    /// The year as a book title: Spotify's Your Year as a Book, from the Sound Status, the top
    /// genre and when the music played.
    struct YearBook: Sendable, Equatable {
        var title: String
        var subtitle: String

        static func make(_ recap: Recap, calendar: Calendar) -> YearBook? {
            guard let status = recap.soundStatus else { return nil }
            let genre = recap.topGenres.first?.name
            let artist = recap.topArtists.first?.name ?? "the music"
            let title: String
            switch status.kind {
            case .married: title = "Till Death Do Us Play"
            case .loveTriangle:
                title = recap.topArtists.count > 1 ? "\(recap.topArtists[0].name), \(recap.topArtists[1].name) and Me" : "Two Hearts, One Queue"
            case .single: title = "Plenty of Songs in the Sea"
            case .complicated: title = "Skip to the Good Part"
            case .situationship: title = "The Summer of \(artist)"
            case .steady: title = "The Usual, Please"
            }
            var parts: [String] = []
            if let genre {
                let article = "aeiou".contains(genre.lowercased().first ?? "x") ? "an" : "a"
                parts.append("\(article) \(genre) story")
            } else {
                parts.append("a story in songs")
            }
            if let hour = recap.favouriteHour {
                parts.append(ListeningPlace.isNight(hour) ? "written mostly after dark" : hour < 12 ? "written mostly before noon" : "written mostly by daylight")
            }
            return YearBook(title: title, subtitle: parts.joined(separator: ", ").capitalizedFirst)
        }
    }

    /// The years before this one, each by its top artist and song: Spotify's Time Machine.
    struct TimeMachine: Sendable, Equatable {
        struct Look: Sendable, Equatable, Identifiable {
            var year: Int
            var minutes: Int
            var topArtist: String?
            var topArtistCover: String?
            var topSong: String?
            var topSongArtist: String?
            var id: Int { year }
        }

        /// Newest first.
        var years: [Look]
        /// The artist in the most of those years' top fives, when that is more than one.
        var constant: (name: String, years: Int)?
        /// The year with the most minutes.
        var biggest: Look?

        static func == (a: TimeMachine, b: TimeMachine) -> Bool {
            a.years == b.years && a.constant?.name == b.constant?.name && a.constant?.years == b.constant?.years
        }

        static func make(_ earlier: [Play], calendar: Calendar) -> TimeMachine? {
            guard !earlier.isEmpty else { return nil }
            var fives: [String: (name: String, years: Int)] = [:]
            let looks = Dictionary(grouping: earlier) { calendar.component(.year, from: $0.at) }
                .map { year, plays -> Look in
                    let byArtist = Dictionary(grouping: plays) { Recap.artistKey($0) ?? "" }.filter { !$0.key.isEmpty }
                        .map { (key: $0.key, plays: $0.value, seconds: $0.value.reduce(0) { $0 + $1.duration }) }
                        .sorted { $0.seconds != $1.seconds ? $0.seconds > $1.seconds : $0.key < $1.key }
                    for artist in byArtist.prefix(5) {
                        fives[artist.key, default: (artist.plays[0].artist, 0)].years += 1
                    }
                    let song = Dictionary(grouping: plays) { Recap.songKey($0) ?? "" }
                        .max { a, b in a.value.count != b.value.count ? a.value.count < b.value.count : a.key > b.key }?.value
                    return Look(year: year, minutes: plays.reduce(0) { $0 + $1.duration } / 60,
                                topArtist: byArtist.first?.plays[0].artist, topArtistCover: byArtist.first?.plays.last?.coverArt,
                                topSong: song?.first?.title, topSongArtist: song?.first?.artist)
                }
                .sorted { $0.year > $1.year }
            let constant = fives.values.filter { $0.years >= 2 }
                .max { $0.years != $1.years ? $0.years < $1.years : $0.name > $1.name }
            let biggest = looks.max { $0.minutes != $1.minutes ? $0.minutes < $1.minutes : $0.year > $1.year }
            return TimeMachine(years: looks, constant: constant, biggest: biggest)
        }
    }

    // MARK: - With other listeners

    /// A listener on ListenBrainz whose year was close to yours, as the service finds them
    /// (`server/sonic/sonic/twin.py`): never by name, only by the artist they play most.
    struct Listener: Decodable, Sendable, Equatable, Identifiable {
        struct Shared: Decodable, Sendable, Equatable {
            var name: String
            var listens: Int
        }

        /// A song from their year's top songs you have never played: Spotify's gift from the twin.
        struct Gift: Decodable, Sendable, Equatable {
            var title: String
            var artist: String
            var songID: String?
            var coverArt: String?
            var inLibrary: Bool
        }

        var alias: String
        /// 0–1, how alike your two years' artists were.
        var similarity: Double
        var listens: Int
        var artists: Int
        var topArtist: String
        var topShare: Double
        /// Your artists they played too, under your spelling, the most shared first.
        var shared: [Shared]
        var gift: Gift?
        var weekday: String?
        var allTime: Int?

        var id: String { alias }
    }

    /// The Audio Twin and the listeners for the Wrapped Party, for one year.
    struct Company: Decodable, Sendable, Equatable {
        var range: String?
        var twin: Listener?
        var party: [Listener]
    }

    /// Spotify's Wrapped Party, with the closest listeners on ListenBrainz for friends (no one
    /// else listens on this server): the year side by side, an award each, and a quiz.
    struct Party: Sendable, Equatable {
        struct Guest: Sendable, Equatable, Identifiable {
            var name: String
            var listens: Int
            var artists: Int
            var topArtist: String
            var topShare: Double
            var isYou = false
            var id: String { name }
        }

        struct Award: Sendable, Equatable, Identifiable {
            var title: String
            var winner: String
            var why: String
            var id: String { title }
        }

        struct Quiz: Sendable, Equatable {
            var question: String
            var options: [String]
            var answer: Int
            var reveal: String
        }

        var guests: [Guest]
        var awards: [Award]
        var quiz: Quiz?

        static func make(_ recap: Recap, company: Company) -> Party? {
            guard !company.party.isEmpty, let top = recap.topArtists.first, recap.plays > 0 else { return nil }
            let you = Guest(name: "You", listens: recap.plays, artists: recap.artistCount, topArtist: top.name,
                            topShare: Double(top.plays) / Double(recap.plays), isYou: true)
            let guests = [you] + company.party.map {
                Guest(name: $0.alias, listens: $0.listens, artists: $0.artists, topArtist: $0.topArtist, topShare: $0.topShare)
            }
            func best(_ value: (Guest) -> Double) -> Guest {
                guests.max { value($0) != value($1) ? value($0) < value($1) : $0.name > $1.name } ?? you
            }
            let listener = best { Double($0.listens) }
            let widest = best { Double($0.artists) }
            let devoted = best { $0.topShare }
            var awards = [
                Award(title: "Biggest Listener", winner: listener.name, why: "\(listener.listens.formatted()) plays this year"),
                Award(title: "Widest Taste", winner: widest.name, why: "\(widest.artists.formatted()) different artists"),
                Award(title: "Most Devoted", winner: devoted.name,
                      why: "\(Int((devoted.topShare * 100).rounded()))% of \(devoted.isYou ? "your" : "their") year on \(devoted.topArtist)"),
            ]
            if let twin = company.twin, let first = twin.shared.first {
                awards.append(Award(title: "Closest to You", winner: twin.alias,
                                    why: "\(twin.shared.count) of your artists in common, \(first.name) most of all"))
            }
            return Party(guests: guests, awards: awards, quiz: quiz(recap, company: company))
        }

        /// "Who played X the most this year?", for one of your top artists two or more of the
        /// party played too.
        private static func quiz(_ recap: Recap, company: Company) -> Quiz? {
            let candidates = recap.topArtists.enumerated().compactMap { place, artist -> (Int, Recap.Entry, [(String, Int)])? in
                let fans = company.party.compactMap { guest in
                    guest.shared.first { $0.name.lowercased() == artist.name.lowercased() }.map { (guest.alias, $0.listens) }
                }
                return fans.count >= 2 ? (place, artist, fans) : nil
            }
            guard let (_, artist, fans) = candidates.max(by: { a, b in a.2.count != b.2.count ? a.2.count < b.2.count : a.0 > b.0 }) else {
                return nil
            }
            let field = [("You", artist.plays)] + fans.prefix(3)
            guard let winner = field.indices.max(by: { field[$0].1 < field[$1].1 }) else { return nil }
            let reveal = winner == 0
                ? "You did, with \(artist.plays.formatted()) plays."
                : "\(field[winner].0), with \(field[winner].1.formatted()) plays. You: \(artist.plays.formatted())."
            return Quiz(question: "Who played \(artist.name) the most this year?", options: field.map(\.0), answer: winner, reveal: reveal)
        }
    }

    /// ListenBrainz's name for a Wrapped year's span, or nil for a year it no longer counts.
    static func listenBrainzRange(for year: Int, now: Date = .now, calendar: Calendar = .current) -> String? {
        let thisYear = calendar.component(.year, from: now)
        return year == thisYear ? "this_year" : year == thisYear - 1 ? "year" : nil
    }

    /// Where you stand among an artist's ListenBrainz listeners, as a trading card says it:
    /// Spotify's Top Fan percentage, and its Global Fan number when the rank is known.
    struct FanStanding: Sendable, Equatable {
        var headline: String
        var detail: String

        init?(topPercent: Double?, rank: Int?, exact: Bool?, listeners: Int?) {
            guard let topPercent, topPercent > 0 else { return nil }
            let share = topPercent < 1 ? String(format: "%.2f", topPercent)
                : topPercent < 10 ? String(format: "%.1f", topPercent) : String(Int(topPercent.rounded()))
            if exact == true, let rank {
                headline = rank == 1 ? "Their number one listener" : "Top \(share)% of listeners"
                detail = listeners.map { "Global fan #\(rank) of \($0.formatted()) on ListenBrainz" } ?? "Global fan #\(rank) on ListenBrainz"
            } else {
                headline = "Top \(share)% of listeners"
                detail = listeners.map { "Estimated, among \($0.formatted()) listeners on ListenBrainz" } ?? "Estimated, on ListenBrainz"
            }
        }
    }

    // MARK: - Helpers

    /// The most days in a row among `days`.
    static func longestRun(_ days: Set<Date>, calendar: Calendar) -> Int {
        var longest = 0, run = 0
        var previous: Date?
        for day in days.sorted() {
            if let previous, calendar.dateComponents([.day], from: previous, to: day).day == 1 {
                run += 1
            } else {
                run = 1
            }
            longest = max(longest, run)
            previous = day
        }
        return longest
    }

    /// "A", "A and B", "A, B and C".
    static func list(_ names: [String]) -> String {
        switch names.count {
        case 0: return ""
        case 1: return names[0]
        default: return names.dropLast().joined(separator: ", ") + " and " + names[names.count - 1]
        }
    }

    /// "March", from 1–12.
    static func monthName(_ month: Int, calendar: Calendar = .current) -> String {
        calendar.monthSymbols[max(0, min(11, month - 1))]
    }
}

private func percentText(_ share: Double) -> String {
    "\(Int((share * 100).rounded()))%"
}

private extension String {
    var capitalizedFirst: String {
        prefix(1).uppercased() + dropFirst()
    }
}
