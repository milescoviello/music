import Foundation
import Testing

@testable import MusicLogic

/// Scores out of ten, picks between two songs, notes: what the log folds up to.
struct OpinionTests {
    private func song(_ id: String, _ title: String, artist: String = "Glass Harbor") -> Opinions.Item {
        Opinions.Item(about: .song, id: id, title: title, artist: artist, album: "Salt Year")
    }

    private func at(_ seconds: Double) -> Date { Date(timeIntervalSince1970: 1_800_000_000 + seconds) }

    @Test func aScoreIsSaidToTheTenthAndRoundsToNavidromesStars() {
        #expect(Opinions.tenth(8.74) == 8.7)
        #expect(Opinions.tenth(11) == 10)
        #expect(Opinions.tenth(-1) == 0)
        #expect(Opinions.text(8.7) == "8.7")
        #expect(Opinions.text(10) == "10.0")
        #expect(Opinions.text(0) == "0.0")
        #expect([0, 2.0, 2.1, 4.0, 6.1, 8.0, 8.1, 10].map(Opinions.stars(for:)) == [1, 1, 2, 2, 4, 4, 5, 5])
        #expect(Opinions.guess(stars: 4) == 7)
        #expect(Opinions.guess(stars: 5) == 9)
        // A guess rounds back to the stars it came from.
        #expect((1...5).allSatisfy { Opinions.stars(for: Opinions.guess(stars: $0)!) == $0 })
        #expect(Opinions.guess(stars: 0) == nil)
    }

    @Test func theLatestWordWinsHoweverLateItArrives() {
        let tide = song("s1", "Low Tide")
        let events: [Opinions.Event] = [
            .score(9.0, for: tide, at: at(10)),
            .note("The bridge.", for: tide, at: at(5)),
            .score(7.5, for: tide, at: at(1)),
        ]
        let ledger = Opinions.Ledger(events)
        #expect(ledger.scores[tide.subject]?.value == 9.0)
        #expect(ledger.notes[tide.subject]?.text == "The bridge.")

        // Taken back: no score, no note.
        let cleared = Opinions.Ledger(events + [.score(nil, for: tide, at: at(20)), .note("  ", for: tide, at: at(20))])
        #expect(cleared.scores[tide.subject] == nil)
        #expect(cleared.notes[tide.subject] == nil)
    }

    @Test func bothLibrariesCopiesAreOneSong() {
        let mine = song("s1", "Low Tide")
        let other = song("x9", "Low Tide")
        let ledger = Opinions.Ledger([.score(8.2, for: mine, at: at(0))])
        #expect(mine.subject == other.subject)
        #expect(ledger.scores[other.subject]?.value == 8.2)
    }

    @Test func aPickTakenBackCountsForNothing() {
        let a = song("s1", "Low Tide"), b = song("s2", "Paper Moons")
        let pick = Opinions.Event.pick(a, b, .a, from: .close, at: at(0))
        let ledger = Opinions.Ledger([pick, .unpick(pick.id, at: at(1)), .pick(a, b, .b, from: .close, at: at(2))])
        #expect(ledger.picks.count == 1)
        #expect(ledger.picks.first?.result == .b)
    }

    /// Four songs, each beating the ones below it most of the time.
    private func chain() -> (items: [Opinions.Item], picks: [Opinions.Pick]) {
        let items = (0..<4).map { song("s\($0)", "Song \($0)") }
        var events: [Opinions.Event] = []
        var time = 0.0
        for _ in 0..<3 {
            for i in 0..<4 {
                for j in (i + 1)..<4 {
                    time += 1
                    events.append(.pick(items[i], items[j], .a, from: .close, at: at(time)))
                }
            }
        }
        // One upset, so nobody is perfect.
        events.append(.pick(items[1], items[2], .b, from: .close, at: at(time + 1)))
        return (items, Opinions.Ledger(events).picks)
    }

    @Test func picksPutSongsInOrderAndOnTheScale() {
        let (items, picks) = chain()
        let anchors: [Opinions.Subject: (score: Double, weight: Double)] = [
            items[0].subject: (10, 1), items[1].subject: (8, 1), items[2].subject: (8, 1), items[3].subject: (4, 1),
        ]
        let ranking = Opinions.Ranking(picks: picks, anchors: anchors)
        #expect(ranking.order == items.map(\.subject))
        #expect(ranking.entry(items[0].subject)?.rank == 1)
        let scores = items.compactMap { ranking.score(of: $0.subject) }
        #expect(scores.count == 4)
        #expect(scores == scores.sorted(by: >))
        #expect(scores.allSatisfy { $0 > 0 && $0 < 10 })
        // A song that won every pick still has a finite strength.
        #expect(ranking.strength(of: items[0].subject)?.isFinite == true)
    }

    @Test func aSongIsNotPlacedUntilItHasBeenPickedEnough() {
        let a = song("s1", "Low Tide"), b = song("s2", "Paper Moons")
        let picks = Opinions.Ledger([.pick(a, b, .a, from: .close, at: at(0)), .pick(a, b, .tie, from: .close, at: at(1))]).picks
        let ranking = Opinions.Ranking(picks: picks, anchors: [:])
        #expect(ranking.games(of: a.subject) == 2)
        #expect(ranking.score(of: a.subject) == nil)
        #expect(ranking.order.isEmpty)
        #expect((ranking.strength(of: a.subject) ?? 0) > (ranking.strength(of: b.subject) ?? 0))
    }

    @Test func aScoreIsHisThenPicksThenOldStars() {
        let (items, picks) = chain()
        let ledger = Opinions.Ledger([.score(6.4, for: items[0], at: at(0))])
        let ranking = Opinions.Ranking(picks: picks, anchors: [:])
        #expect(Opinions.score(of: items[0].subject, ledger: ledger, ranking: ranking, stars: 5) == .init(value: 6.4, basis: .yours))
        #expect(Opinions.score(of: items[1].subject, ledger: ledger, ranking: ranking, stars: 5)?.basis == .picks)
        let unpicked = song("s9", "Night Bus")
        #expect(Opinions.score(of: unpicked.subject, ledger: ledger, ranking: ranking, stars: 3) == .init(value: 5, basis: .stars))
        #expect(Opinions.score(of: unpicked.subject, ledger: ledger, ranking: ranking, stars: 0) == nil)
    }

    @Test func aPairIsTwoSongsAndNotTheOneJustAsked() {
        var generator = SystemRandomNumberGenerator()
        let pool = (0..<6).map { song("s\($0)", "Song \($0)") } + [song("dup", "Song 0")]
        for _ in 0..<50 {
            guard let (a, b) = Opinions.pair(from: pool, ranking: .empty, scores: [:], picks: [], using: &generator) else {
                Issue.record("no pair")
                return
            }
            #expect(a.subject != b.subject)
        }
        // The song playing is one of the two.
        let playing = pool[3]
        for _ in 0..<20 {
            let pair = Opinions.pair(from: pool, first: playing, ranking: .empty, scores: [:], picks: [], using: &generator)
            #expect(pair.map { $0.0.subject == playing.subject || $0.1.subject == playing.subject } == true)
        }
        // Two songs only, and just compared: still offered, as there is nothing else.
        let two = Array(pool.prefix(2))
        let done = Opinions.Ledger([.pick(two[0], two[1], .a, from: .close, at: at(0))]).picks
        #expect(Opinions.pair(from: two, ranking: .empty, scores: [:], picks: done, using: &generator) != nil)
        #expect(Opinions.pair(from: [two[0]], ranking: .empty, scores: [:], picks: [], using: &generator) == nil)
    }

    @Test func theNextPairIsNotOneJustCompared() {
        var generator = SystemRandomNumberGenerator()
        let pool = (0..<3).map { song("s\($0)", "Song \($0)") }
        let just = Opinions.Ledger([.pick(pool[0], pool[1], .a, from: .close, at: at(0))]).picks
        for _ in 0..<30 {
            let pair = Opinions.pair(from: pool, first: pool[0], ranking: .empty, scores: [:], picks: just, using: &generator)
            #expect(pair.map { Set([$0.0.subject, $0.1.subject]) } == Set([pool[0].subject, pool[2].subject]))
        }
    }

    @Test func theStatsCountWhereEachScoreComesFrom() {
        let (items, picks) = chain()
        var events: [Opinions.Event] = picks.enumerated().map { index, pick in
            .pick(items.first { $0.subject == pick.a }!, items.first { $0.subject == pick.b }!, pick.result,
                  from: .close, at: at(Double(index)))
        }
        events.append(.score(3.3, for: items[3], at: at(100)))
        events.append(.note("Too long.", for: items[3], at: at(100)))
        let ledger = Opinions.Ledger(events)
        let ranking = Opinions.Ranking(picks: ledger.picks, anchors: [:])
        let starred = song("s8", "Night Bus")
        let summary = Opinions.summary(ledger: ledger, ranking: ranking, stars: [starred.subject: (4, starred)],
                                       now: at(200))
        #expect(summary.picks == picks.count)
        #expect(summary.yours == 1)
        #expect(summary.fromPicks == 3)
        #expect(summary.guessed == 1)
        #expect(summary.spread.reduce(0, +) == 5)
        // The old 4 stars, a 7.0, among them.
        #expect(summary.spread[7] >= 1)
        #expect(summary.notes == 1)
        #expect(summary.top.first?.item.subject == items[0].subject)
        #expect(summary.albums.first?.songs == 5)
        // His 3.3 against where picks put the last of four.
        #expect(summary.disagreements.allSatisfy { $0.item.subject == items[3].subject })
    }

    /// The same picks every run.
    private struct Seeded: RandomNumberGenerator {
        var state: UInt64
        mutating func next() -> UInt64 {
            state = state &* 6364136223846793005 &+ 1442695040888963407
            return state
        }
    }

    /// Thirty songs, the higher numbered the better, played lately the more the better (the
    /// logarithm of plays rising with the number), each picked about six times against a
    /// near neighbour, the better winning but for one upset in five.
    private func listenedWorld() -> (items: [Opinions.Item], events: [Opinions.Event], listening: [Opinions.Subject: Opinions.Listening]) {
        var generator = Seeded(state: 42)
        let items = (0..<30).map { song("s\($0)", "Song \($0)") }
        var events: [Opinions.Event] = []
        var time = 0.0
        for round in 0..<3 {
            for i in 0..<30 {
                let j = (i + 1 + round * 3 + Int.random(in: 0..<3, using: &generator)) % 30
                guard i != j else { continue }
                time += 1
                let upset = Int.random(in: 0..<5, using: &generator) == 0
                events.append(.pick(items[i], items[j], (i > j) != upset ? .a : .b, from: .close, at: at(time)))
            }
        }
        var listening: [Opinions.Subject: Opinions.Listening] = [:]
        for (i, item) in items.enumerated() {
            listening[item.subject] = Opinions.Listening(plays: exp(Double(i) / 8) - 1)
        }
        return (items, events, listening)
    }

    @Test func aPlayFadesByHalfAMonthOn() {
        let now = at(0)
        #expect(Opinions.Listening.weight(of: now, now: now) == 1)
        #expect(abs(Opinions.Listening.weight(of: now.addingTimeInterval(-30 * 86_400), now: now) - 0.5) < 1e-9)
        // One from the future counts as now.
        #expect(Opinions.Listening.weight(of: now.addingTimeInterval(60), now: now) == 1)
    }

    @Test func leastSquaresFindsTheLineAndLeavesOutWhatNeverMoves() {
        // y = 1 + 2a - 3b; the last column always 0.
        let rows: [[Double]] = (0..<12).map { i in [1, Double(i % 4), Double(i / 4), 0] }
        let targets = rows.map { 1 + 2 * $0[1] - 3 * $0[2] }
        let weights = Opinions.Ranking.leastSquares(rows, targets, ridge: 0)
        #expect(abs(weights[0] - 1) < 0.01)
        #expect(abs(weights[1] - 2) < 0.01)
        #expect(abs(weights[2] + 3) < 0.01)
        #expect(weights[3] == 0)
        // A column only one row has is not fitted to it.
        var lone = rows.map { $0 + [0] }
        lone[0][4] = 1
        var off = targets
        off[0] += 5
        #expect(abs(Opinions.Ranking.leastSquares(lone, off)[4]) < 2.5)
    }

    @Test func listeningSaysWhereASongStartsOnceThereAreSongsEnoughPlaced() {
        let (items, events, listening) = listenedWorld()
        let picks = Opinions.Ledger(events).picks
        let ranking = Opinions.Ranking(picks: picks, anchors: [:], listening: listening)
        #expect(ranking.order.count >= Opinions.Ranking.learnsFrom)
        // Learnt: played more lately, starts higher.
        let low = ranking.entry(items[2].subject)?.start ?? 0
        let high = ranking.entry(items[27].subject)?.start ?? 0
        #expect(high > low)

        // A song never picked, played a lot lately, has a guess, high; one barely heard has
        // none.
        let loved = song("n1", "Night Bus"), barely = song("n2", "Paper Moons")
        var more = listening
        more[loved.subject] = Opinions.Listening(plays: 10)
        more[barely.subject] = Opinions.Listening(plays: 0.2)
        let guessed = Opinions.Ranking(picks: picks, anchors: [:], listening: more)
        let guess = guessed.entry(loved.subject)?.guess
        #expect(guess != nil)
        #expect((guess ?? 0) > (guessed.score(of: items[5].subject) ?? 10))
        #expect(guessed.entry(barely.subject) == nil)
        #expect(Opinions.score(of: loved.subject, ledger: Opinions.Ledger(), ranking: guessed, stars: 0)?.basis == .guess)
        // Not placed, so not in the order.
        #expect(!guessed.order.contains(loved.subject))

        // Too few placed to learn from: no starts, no guesses, old stars as before.
        let few = Opinions.Ranking(picks: Array(picks.prefix(10)), anchors: [:], listening: listening)
        #expect(few.entries.values.allSatisfy { $0.start == nil && $0.guess == nil })
    }

    @Test func aFewPicksNudgeASongFromWhereItStarted() {
        let (items, world, listening) = listenedWorld()
        var events = world
        // Two new songs, each losing its four picks to the same mid songs: the one played a lot
        // lately stays above the one not heard at all.
        let played = song("n1", "Night Bus"), unheard = song("n2", "Paper Moons")
        for k in 0..<4 {
            events.append(.pick(items[14 + k], played, .a, from: .close, at: at(1_000 + Double(k))))
            events.append(.pick(items[14 + k], unheard, .a, from: .close, at: at(2_000 + Double(k))))
        }
        var more = listening
        more[played.subject] = Opinions.Listening(plays: 12)
        let ranking = Opinions.Ranking(picks: Opinions.Ledger(events).picks, anchors: [:], listening: more)
        let a = ranking.strength(of: played.subject) ?? 0, b = ranking.strength(of: unheard.subject) ?? 0
        #expect(a > b)
        // Both still lost all four, so neither is above the songs that beat them.
        #expect(a < (ranking.strength(of: items[17].subject) ?? 0) + 1)
    }

    @Test func aPairStartsWhereHisPicksAndListeningDisagree() {
        let (items, events, listening) = listenedWorld()
        let picks = Opinions.Ledger(events).picks
        let agreed = Opinions.Ranking(picks: picks, anchors: [:], listening: listening)
        // The least picked song, its listening turned against what its picks say.
        let song = items.min { agreed.games(of: $0.subject) < agreed.games(of: $1.subject) }!
        let entry = agreed.entry(song.subject)!
        var against = listening
        against[song.subject] = (entry.picksAlone ?? 0) >= (entry.start ?? 0)
            ? Opinions.Listening(plays: 0, skips: 3) : Opinions.Listening(plays: 400)
        let disagreed = Opinions.Ranking(picks: picks, anchors: [:], listening: against)
        #expect(abs((disagreed.entry(song.subject)?.picksAlone ?? 0) - (disagreed.entry(song.subject)?.start ?? 0)) > 0.8)

        func asked(_ ranking: Opinions.Ranking) -> Int {
            var generator = Seeded(state: 7)
            var count = 0
            for _ in 0..<200 {
                guard let (a, b) = Opinions.pair(from: items, ranking: ranking, scores: [:], picks: picks, using: &generator)
                else { continue }
                if a.subject == song.subject || b.subject == song.subject { count += 1 }
            }
            return count
        }
        #expect(asked(disagreed) > 100)
        #expect(asked(disagreed) > asked(agreed) + 50)

        // Just asked about, it waits a turn or two.
        let other = items.first { $0.subject != song.subject }!
        let just = picks + Opinions.Ledger([.pick(song, other, .a, from: .close, at: at(9_999))]).picks
        var generator = Seeded(state: 11)
        for _ in 0..<50 {
            let pair = Opinions.pair(from: items, ranking: disagreed, scores: [:], picks: just, using: &generator)
            #expect(pair.map { $0.0.subject != song.subject && $0.1.subject != song.subject } == true)
        }
    }

    @Test func anEventOfAKindNotKnownYetIsPassedOver() throws {
        let data = Data("""
        {"seq": 3, "events": [
          {"id": "e1", "kind": "score", "at": 1, "item": {"about": "song", "id": "s1", "title": "Low Tide"}, "score": 8.1},
          {"id": "e2", "kind": "shrug", "at": 2},
          {"id": "e3", "kind": "pick", "at": 3, "a": {"about": "song", "id": "s1", "title": "Low Tide"},
           "b": {"about": "song", "id": "s2", "title": "Paper Moons"}, "result": "tie", "from": "elsewhere"}
        ]}
        """.utf8)
        let page = try JSONDecoder().decode(SonicClient.OpinionPage.self, from: data)
        #expect(page.seq == 3)
        #expect(page.events.map(\.id) == ["e1", "e3"])
        let ledger = Opinions.Ledger(page.events)
        #expect(ledger.picks.first?.from == nil)
        #expect(ledger.picks.first?.result == .tie)
    }
}
