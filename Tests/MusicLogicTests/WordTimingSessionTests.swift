import Testing
@testable import MusicLogic

struct WordTimingSessionTests {
    static let lines = [
        LyricLine(start: 10_000, value: "First light"),
        LyricLine(start: nil, value: "untimed line"),
        LyricLine(start: 14_000, value: "over the water"),
    ]

    @Test func eachHoldTimesAWordAndMovesOn() {
        var session = WordTimingSession(lines: Self.lines)
        #expect(session.total == 5)
        session.press(at: 10_100)
        #expect(session.isHolding)
        session.release(at: 10_600)
        session.press(at: 10_700)
        session.release(at: 11_400)
        #expect(session.place == .init(line: 1, word: 0))
        #expect(session.timedCount == 2)
        let saved = session.saved()
        #expect(saved.count == 1)
        #expect(saved[0].start == 10_100)
        #expect(saved[0].end == 11_400)
        #expect(saved[0].words.map(\.text) == ["First", "light"])
    }

    @Test func aWordHeldForNoTimeStillEndsAfterItStarts() {
        var session = WordTimingSession(lines: Self.lines)
        session.press(at: 5000)
        session.release(at: 4000)
        #expect(session.lines[0].words[0].end == 5001)
    }

    @Test func backAWordClearsItAndPlaysFromBeforeIt() {
        var session = WordTimingSession(lines: Self.lines)
        session.press(at: 10_100)
        session.release(at: 10_600)
        session.press(at: 10_700)
        session.release(at: 11_400)
        let from = session.backWord()
        #expect(from == 8700)
        #expect(session.place == .init(line: 0, word: 1))
        #expect(session.lines[0].words[1].start == nil)
        #expect(session.lines[0].words[0].end == 10_600)
    }

    @Test func backALineGoesToTheLineStartOrTheLineBefore() {
        var session = WordTimingSession(lines: Self.lines)
        for (start, end) in [(10_100, 10_600), (10_700, 11_400), (14_100, 14_500)] {
            session.press(at: start)
            session.release(at: end)
        }
        #expect(session.backLine() == 12_000)
        #expect(session.place == .init(line: 1, word: 0))
        #expect(session.lines[1].words[0].end == nil)
        #expect(session.backLine() == 8000)
        #expect(session.place == .init(line: 0, word: 0))
        #expect(session.timedCount == 0)
    }

    @Test func onceEveryWordIsTimedBackAWordReopensTheLast() {
        var session = WordTimingSession(lines: [LyricLine(start: 0, value: "One")])
        session.press(at: 100)
        session.release(at: 300)
        #expect(session.isComplete)
        #expect(session.backWord() == 0)
        #expect(session.place == .init(line: 0, word: 0))
        #expect(!session.isComplete)
    }

    @Test func undoTakesBackTheLastPressThenTheGoingBack() {
        var session = WordTimingSession(lines: Self.lines)
        #expect(!session.canUndo)
        session.press(at: 10_100)
        session.release(at: 10_600)
        session.press(at: 10_700)
        session.release(at: 11_400)
        _ = session.backLine()
        #expect(session.timedCount == 0)
        session.undo()
        #expect(session.timedCount == 2)
        #expect(session.place == .init(line: 1, word: 0))
        session.undo()
        #expect(session.timedCount == 1)
        #expect(session.place == .init(line: 0, word: 1))
        #expect(session.lines[0].words[1].start == nil)
        session.undo()
        #expect(session.timedCount == 0)
        #expect(!session.canUndo)
    }

    @Test func noUndoWhileAWordIsHeld() {
        var session = WordTimingSession(lines: Self.lines)
        session.press(at: 10_100)
        session.release(at: 10_600)
        session.press(at: 10_700)
        #expect(!session.canUndo)
        session.undo()
        #expect(session.isHolding)
        #expect(session.timedCount == 1)
    }

    @Test func theLyricsMenuSaysWhatWasTimedByHand() {
        typealias Sources = SonicClient.TimingSources
        #expect(Sources(lines: "lrclib", words: nil).byHand == nil)
        #expect(Sources(lines: "manual", words: "lrclib").byHand == "Lines Timed by Hand")
        #expect(Sources(lines: nil, words: "manual").byHand == "Words Timed by Hand")
        #expect(Sources(lines: "manual", words: "manual").byHand == "Lines and Words Timed by Hand")
    }

    @Test func eachLineStartsAtItsFirstTimedWord() {
        var session = WordTimingSession(lines: Self.lines)
        for (start, end) in [(10_100, 10_600), (10_700, 11_400), (13_900, 14_500)] {
            session.press(at: start)
            session.release(at: end)
        }
        #expect(session.lineStarts() == [0: 10_100, 2: 13_900])
    }
}
