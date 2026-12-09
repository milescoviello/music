import Foundation
import Observation

/// His scores, picks and notes (`Opinions`), kept on this device and shared with the others
/// through the sonic service, the way the plays are (`TasteSync`).
///
/// Every opinion is an event, saved here at once and sent when the server answers, so one
/// made offline is not lost; the others' come in by a sequence number. A score also sets the
/// stars it rounds to in Navidrome (`UserStateStore`), for everything else that reads them.
/// What already had stars is read from the server too, and with the plays and skips of the
/// last months says where each song starts before picks (`Opinions.Ranking`).
///
/// Small, so read at launch and written whole a few seconds after a change.
@MainActor
@Observable
final class OpinionStore {
    private(set) var ledger = Opinions.Ledger()
    private(set) var ranking = Opinions.Ranking.empty
    /// Old stars, by what they are on, with what that looks like.
    private(set) var stars: [Opinions.Subject: (stars: Int, item: Opinions.Item)] = [:]
    /// Moves on every change, for a page to redraw by.
    private(set) var generation = 0
    private(set) var isLoaded = false

    /// The score and note sheet, asked for from a menu (which cannot present one itself) and
    /// shown by the screen on top: `playlistPicker(host:)` on the phone.
    struct Editing: Identifiable, Equatable {
        let id = UUID()
        var item: Opinions.Item
        var host: String
    }

    var editing: Editing?

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var events: [Opinions.Event] = []
    @ObservationIgnored private var unsent: Set<String> = []
    @ObservationIgnored private var seq = 0
    @ObservationIgnored private var rated: [SonicClient.RatedItem] = []
    @ObservationIgnored private var ratedAt: Date?
    @ObservationIgnored private var isSyncing = false
    /// Something new to send came while a sync was under way.
    @ObservationIgnored private var syncsAgain = false
    /// Plays and skips lately, by song, and what each song heard lately looks like.
    @ObservationIgnored private var listening: [Opinions.Subject: Opinions.Listening] = [:]
    @ObservationIgnored private var heard: [Opinions.Subject: Opinions.Item] = [:]
    @ObservationIgnored private var listenedAt: Date?
    @ObservationIgnored private var listenedFrom = (plays: -1, skips: -1)
    @ObservationIgnored private var saveTask: Task<Void, Never>?
    @ObservationIgnored private var syncTask: Task<Void, Never>?
    @ObservationIgnored private let url = Paths.root.appendingPathComponent("opinions.json")

    private struct Saved: Codable {
        var events: [Opinions.Event]
        var unsent: [String]
        var seq: Int
        var rated: [SonicClient.RatedItem]
        var ratedAt: Date?
    }

    init() {
        let url = url
        Task { [weak self] in
            let saved = await Task.detached(priority: .utility) { () -> Saved? in
                guard let data = try? Data(contentsOf: url) else { return nil }
                return try? JSONDecoder().decode(Saved.self, from: data)
            }.value
            guard let self else { return }
            if let saved {
                let madeMeanwhile = events
                events = saved.events + madeMeanwhile.filter { event in !saved.events.contains { $0.id == event.id } }
                unsent.formUnion(saved.unsent)
                seq = saved.seq
                rated = saved.rated
                ratedAt = saved.ratedAt
            }
            isLoaded = true
            rebuild()
            // The launch's own sync came before this and found nothing loaded to merge into.
            syncSoon()
        }
    }

    func attach(_ appState: AppState) {
        self.appState = appState
    }

    // MARK: - Reading

    /// A song's score: the listener's, else picks', else a guess.
    func score(of song: Song) -> Opinions.Score? {
        let item = Opinions.Item(song: song)
        return score(of: item, serverStars: song.userRating ?? 0)
    }

    func score(of item: Opinions.Item, serverStars: Int = 0) -> Opinions.Score? {
        let subject = item.subject
        let listed = stars[subject]?.stars ?? 0
        // A rating set here wins over a list read before it.
        let old = appState?.userState.rating(id: item.id, serverValue: max(listed, serverStars)) ?? max(listed, serverStars)
        return Opinions.score(of: subject, ledger: ledger, ranking: ranking, stars: old)
    }

    func given(_ item: Opinions.Item) -> Double? {
        ledger.scores[item.subject]?.value
    }

    func note(_ item: Opinions.Item) -> String? {
        ledger.notes[item.subject]?.text
    }

    func entry(_ item: Opinions.Item) -> Opinions.Ranking.Entry? {
        ranking.entry(item.subject)
    }

    func summary() -> Opinions.Summary {
        Opinions.summary(ledger: ledger, ranking: ranking, stars: stars, heard: heard)
    }

    /// Everything placed by picks, best first, with what it looks like.
    var ranked: [(item: Opinions.Item, entry: Opinions.Ranking.Entry)] {
        ranking.order.compactMap { subject in
            guard let item = ledger.items[subject], let entry = ranking.entry(subject) else { return nil }
            return (item, entry)
        }
    }

    // MARK: - Saying

    /// A score from 0 to 10, to the tenth; nil takes it back. The stars it rounds to go to
    /// Navidrome, on both copies of a song.
    func setScore(_ value: Double?, for item: Opinions.Item) {
        record(.score(value, for: item))
        let stars = value.map(Opinions.stars(for:)) ?? 0
        guard let userState = appState?.userState else { return }
        switch item.about {
        case .song: userState.setRating(Song(item: item), to: stars, current: -1)
        case .album, .artist: userState.setRating(id: item.id, to: stars, current: -1)
        }
        let line = value.map { "scored \(Opinions.text($0)) (\(stars) stars)" } ?? "score taken back"
        Task { await Diagnostics.shared.record("opinions", "\(item.about.rawValue) \(item.id): \(line)") }
    }

    /// Empty takes the note back.
    func setNote(_ text: String, for item: Opinions.Item) {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard text != (note(item) ?? "") else { return }
        record(.note(text, for: item))
        Task { await Diagnostics.shared.record("opinions", "\(item.about.rawValue) \(item.id): note \(text.isEmpty ? "taken back" : "of \(text.count) characters")") }
    }

    /// Returns the pick's id, to take it back with.
    @discardableResult
    func pick(_ a: Opinions.Item, _ b: Opinions.Item, _ result: Opinions.Result, from source: Opinions.Source) -> String {
        let event = Opinions.Event.pick(a, b, result, from: source)
        record(event)
        return event.id
    }

    func unpick(_ id: String) {
        record(.unpick(id))
    }

    private func record(_ event: Opinions.Event) {
        events.append(event)
        unsent.insert(event.id)
        rebuild()
        switch event.kind {
        case .score, .note:
            // His own word: on disk at once and sent at once. After two seconds' wait for the
            // save and three for the send, a score given just before the app was swiped
            // away was gone.
            saveNow()
            Task { await sync() }
        case .pick, .unpick:
            scheduleSave()
            syncSoon()
        }
    }

    // MARK: - His own word, kept

    /// Every score they have given, the latest of each song, album and artist, newest first.
    func givenScores() -> [Opinions.Given] {
        ledger.scores.values.sorted { $0.at > $1.at }
    }

    /// Every note they have left, newest first.
    func givenNotes() -> [Opinions.Note] {
        ledger.notes.values.sorted { $0.at > $1.at }
    }

    /// Everything they have said of this, oldest first: every score or note, those changed and
    /// taken back too. The log keeps them all, so a change never loses what it replaced.
    func said(_ kind: Opinions.Event.Kind, about subject: Opinions.Subject) -> [Opinions.Event] {
        events.filter { $0.kind == kind && $0.item?.subject == subject }.sorted { $0.at < $1.at }
    }

    /// His scores and notes as a file to keep: one line each, with the date given.
    func exportText() -> String {
        let formatter = ISO8601DateFormatter()
        var subjects = Set(ledger.scores.keys)
        subjects.formUnion(ledger.notes.keys)
        let rows = subjects.compactMap { subject -> (Date, String)? in
            let given = ledger.scores[subject]
            let note = ledger.notes[subject]
            guard let item = given?.item ?? note?.item else { return nil }
            let at = max(given?.at ?? .distantPast, note?.at ?? .distantPast)
            func field(_ text: String?) -> String {
                let text = text ?? ""
                return text.contains(",") || text.contains("\"") || text.contains("\n")
                    ? "\"\(text.replacingOccurrences(of: "\"", with: "\"\""))\"" : text
            }
            let line = [item.about.rawValue, field(item.title), field(item.artist), field(item.album),
                        given.map { Opinions.text($0.value) } ?? "", field(note?.text), formatter.string(from: at)]
                .joined(separator: ",")
            return (at, line)
        }
        return (["kind,title,artist,album,score,note,date"] + rows.sorted { $0.0 > $1.0 }.map(\.1)).joined(separator: "\n") + "\n"
    }

    // MARK: - Pairs

    /// The songs a pair can come from. Albums' and artists' songs, and the queue's, are the
    /// caller's to give.
    func pool(_ source: Opinions.Source, songs: [Song] = []) -> [Opinions.Item] {
        switch source {
        case .close:
            var items = Array(ledger.items.values.filter { $0.about == .song })
            items += stars.values.map(\.item).filter { $0.about == .song }
            items += heard.values
            return items
        case .played:
            return mostPlayed(limit: 300)
        case .album, .artist, .queue:
            return songs.map(Opinions.Item.init(song:))
        }
    }

    func nextPair(from pool: [Opinions.Item], first: Opinions.Item? = nil) -> (Opinions.Item, Opinions.Item)? {
        var scores: [Opinions.Subject: Double] = [:]
        for item in pool {
            if let score = score(of: item) { scores[item.subject] = score.value }
        }
        var generator = SystemRandomNumberGenerator()
        return Opinions.pair(from: pool, first: first, ranking: ranking, scores: scores, picks: ledger.picks,
                             using: &generator)
    }

    /// The recordings played most, by the play log here.
    private func mostPlayed(limit: Int) -> [Opinions.Item] {
        guard let plays = appState?.history.plays else { return [] }
        var counts: [String: (count: Int, play: ListeningHistory.Play)] = [:]
        for play in plays where !play.songID.isEmpty {
            let key = MixEngine.identity(title: play.title, artist: play.artist)
            counts[key] = ((counts[key]?.count ?? 0) + 1, counts[key]?.play ?? play)
        }
        return counts.values.sorted { $0.count > $1.count }.prefix(limit).map { entry in
            let play = entry.play
            return Opinions.Item(about: .song, id: play.songID, title: play.title, artist: play.artist,
                                 album: play.album, albumID: play.albumID, artistID: play.artistID,
                                 coverArt: play.coverArt, duration: play.duration > 0 ? play.duration : nil)
        }
    }

    // MARK: - Sharing

    /// A couple of seconds after a change: a run of picks goes up together.
    func syncSoon() {
        syncTask?.cancel()
        syncTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard !Task.isCancelled else { return }
            // A task of its own, so the next pick cancels only this wait, never the requests
            // of a sync already under way: they were cancelled mid-send, a pick at a time.
            Task { await self?.sync() }
        }
    }

    /// Sends what was said here, reads what was said elsewhere, and, every half hour at most
    /// (`readRated` for now), what has stars.
    func sync(readRated: Bool = false) async {
        await readListening()
        guard let appState, isLoaded, appState.reachability.network != .offline,
              appState.credentials != nil else { return }
        guard !isSyncing else {
            syncsAgain = true
            return
        }
        isSyncing = true
        defer {
            isSyncing = false
            if syncsAgain {
                syncsAgain = false
                syncSoon()
            }
        }
        let client = SonicClient(configuration: appState.sonic.configuration)
        let device = appState.taste.device

        let outgoing = events.filter { unsent.contains($0.id) }
        if !outgoing.isEmpty {
            do {
                for start in stride(from: 0, to: outgoing.count, by: 1_000) {
                    try await client.pushOpinions(device: device,
                                                  events: Array(outgoing[start..<min(start + 1_000, outgoing.count)]))
                }
                unsent.subtract(outgoing.map(\.id))
                scheduleSave()
            } catch {
                await Diagnostics.shared.record("opinions", "could not send \(outgoing.count): \(Diagnostics.describe(error))")
            }
        }

        var incoming: [Opinions.Event] = []
        do {
            while true {
                let page = try await client.pullOpinions(device: device, since: seq)
                incoming += page.events
                let advanced = page.seq > seq
                seq = page.seq
                if page.events.isEmpty || !advanced { break }
            }
        } catch {
            await Diagnostics.shared.record("opinions", "could not read the other devices': \(Diagnostics.describe(error))")
        }
        let known = Set(events.map(\.id))
        let fresh = incoming.filter { !known.contains($0.id) }

        var readStars = false
        if readRated || ratedAt.map({ Date.now.timeIntervalSince($0) > 1_800 }) ?? true {
            do {
                rated = try await client.ratedItems(user: appState.credentials?.username ?? "")
                ratedAt = .now
                readStars = true
            } catch {
                await Diagnostics.shared.record("opinions", "could not read what has stars: \(Diagnostics.describe(error))")
            }
        }
        if !fresh.isEmpty {
            events += fresh
            await Diagnostics.shared.record("opinions", "took in \(fresh.count) from other devices")
        }
        if !fresh.isEmpty || readStars {
            rebuild()
        }
        scheduleSave()
    }

    // MARK: - Keeping

    private func rebuild() {
        ledger = Opinions.Ledger(events)
        var listed: [Opinions.Subject: (stars: Int, item: Opinions.Item)] = [:]
        for entry in rated {
            let item = entry.item
            if entry.stars > (listed[item.subject]?.stars ?? 0) { listed[item.subject] = (entry.stars, item) }
        }
        stars = listed
        // The listener's scores count for more than old stars in putting picks on the listener's scale.
        var anchors: [Opinions.Subject: (score: Double, weight: Double)] = [:]
        for (subject, entry) in listed where subject.about == .song {
            if let guess = Opinions.guess(stars: entry.stars) { anchors[subject] = (guess, 1) }
        }
        for (subject, given) in ledger.scores where subject.about == .song {
            anchors[subject] = (given.value, 3)
        }
        ranking = Opinions.Ranking(picks: ledger.picks, anchors: anchors, listening: listening)
        generation += 1
    }

    /// The plays and skips of the last year, faded (`Opinions.Listening`), read again when
    /// either log has grown or a quarter of an hour has passed. Worked out off the main
    /// thread: the history can be a hundred thousand plays.
    private func readListening() async {
        guard let appState, isLoaded else { return }
        let plays = appState.history.plays
        let skips = appState.skips.skips
        let from = (plays: plays.count, skips: skips.count)
        if from == listenedFrom, let listenedAt, Date.now.timeIntervalSince(listenedAt) < 900 { return }
        listenedFrom = from
        listenedAt = .now
        let now = Date.now
        let cutoff = now.addingTimeInterval(-365 * 86_400)
        let recentPlays = plays.filter { $0.at > cutoff }
        let recentSkips = skips.filter { $0.at > cutoff }
        let (heardLately, items) = await Task.detached(priority: .utility) {
            var heard: [Opinions.Subject: Opinions.Listening] = [:]
            var latest: [Opinions.Subject: ListeningHistory.Play] = [:]
            for play in recentPlays {
                let subject = Opinions.Subject(about: .song, key: MixEngine.identity(title: play.title, artist: play.artist))
                heard[subject, default: .init()].plays += Opinions.Listening.weight(of: play.at, now: now)
                if !play.songID.isEmpty, play.at > (latest[subject]?.at ?? .distantPast) { latest[subject] = play }
            }
            for skip in recentSkips {
                let subject = Opinions.Subject(about: .song, key: MixEngine.identity(title: skip.title, artist: skip.artist))
                heard[subject, default: .init()].skips += Opinions.Listening.weight(of: skip.at, now: now)
            }
            var items: [Opinions.Subject: Opinions.Item] = [:]
            for (subject, play) in latest where (heard[subject]?.plays ?? 0) >= Opinions.Listening.heardLately {
                items[subject] = Opinions.Item(about: .song, id: play.songID, title: play.title, artist: play.artist,
                                               album: play.album, albumID: play.albumID, artistID: play.artistID,
                                               coverArt: play.coverArt, duration: play.duration > 0 ? play.duration : nil)
            }
            return (heard, items)
        }.value
        listening = heardLately
        heard = items
        rebuild()
    }

    /// Written now, on this thread: what was just said is on disk before anything else runs.
    private func saveNow() {
        saveTask?.cancel()
        guard isLoaded else {
            scheduleSave()
            return
        }
        let snapshot = Saved(events: events, unsent: Array(unsent), seq: seq, rated: rated, ratedAt: ratedAt)
        guard let data = try? JSONEncoder().encode(snapshot) else { return }
        try? data.write(to: url, options: .atomic)
    }

    private func scheduleSave() {
        saveTask?.cancel()
        saveTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            guard !Task.isCancelled, let self, isLoaded else { return }
            let snapshot = Saved(events: events, unsent: Array(unsent), seq: seq,
                                 rated: rated, ratedAt: ratedAt)
            let url = url
            await Task.detached(priority: .utility) {
                guard let data = try? JSONEncoder().encode(snapshot) else { return }
                try? data.write(to: url, options: .atomic)
            }.value
        }
    }
}

/// What a ranking page compares: everything, one album's songs, one artist's, or the song
/// playing against the queue.
enum RankScope: Hashable, Sendable {
    case all
    case album(AlbumRef)
    case artist(ArtistRef)
    case queue
}

extension RustPlaybackController {
    /// A song heard while comparing two: played now, the queue after it as it was, or paused
    /// and played again if it is the one playing.
    func hear(_ song: Song) {
        if currentSong?.id == song.id {
            togglePlayPause()
        } else if queue.isEmpty {
            play(songs: [song], startingAt: 0, source: "Compare")
        } else {
            playNext([song])
            next()
        }
    }
}
