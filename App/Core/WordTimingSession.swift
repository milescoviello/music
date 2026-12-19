import Foundation

/// The words of a song's timed lines being timed by hand: each word held while it is sung,
/// pressed as it starts and let go as it ends, then the next. Going back a word or a line
/// clears what was timed from there, to time it again; the screen plays from a little
/// before it (`backWord`, `backLine` say from when).
struct WordTimingSession: Equatable, Sendable {
    struct Word: Equatable, Sendable {
        let text: String
        var start: Int?
        var end: Int?
    }

    struct Line: Equatable, Sendable {
        /// When the line starts, as its lyrics are timed.
        let start: Int
        let text: String
        var words: [Word]
    }

    struct Place: Equatable, Sendable {
        var line: Int
        var word: Int
    }

    /// A line as it is saved: times in milliseconds from the song's start.
    struct SavedLine: Encodable, Equatable, Sendable {
        struct Word: Encodable, Equatable, Sendable {
            let start: Int
            let end: Int
            let text: String
        }

        let start: Int
        let end: Int
        let text: String
        let words: [Word]
    }

    /// How long before a place the song plays from when going back, to come up to it.
    static let runUp = 2000

    private(set) var lines: [Line]
    /// The word the next press times; nil once every word is timed.
    private(set) var place: Place?
    /// When the word being held was pressed.
    private(set) var pressedAt: Int?

    /// The timed lines' words, split at spaces; lines without a time, or words, are left out.
    init(lines: [LyricLine]) {
        self.lines = lines.compactMap { line in
            guard let start = line.start else { return nil }
            let words = line.value.split(whereSeparator: \.isWhitespace).map { Word(text: String($0)) }
            return words.isEmpty ? nil : Line(start: start, text: line.value, words: words)
        }
        place = self.lines.isEmpty ? nil : Place(line: 0, word: 0)
    }

    var total: Int { lines.reduce(0) { $0 + $1.words.count } }
    var timedCount: Int { lines.reduce(0) { $0 + $1.words.filter { $0.end != nil }.count } }
    var isHolding: Bool { pressedAt != nil }
    var isComplete: Bool { place == nil && total > 0 }
    var canSave: Bool { timedCount > 0 && !isHolding }

    mutating func press(at milliseconds: Int) {
        guard let place, pressedAt == nil else { return }
        pressedAt = max(0, milliseconds)
        lines[place.line].words[place.word].start = max(0, milliseconds)
    }

    mutating func release(at milliseconds: Int) {
        guard let place, let pressed = pressedAt else { return }
        pressedAt = nil
        lines[place.line].words[place.word].end = max(milliseconds, pressed + 1)
        self.place = after(place)
    }

    /// Back to the word before the one to time next (or the last, once all are timed), it
    /// and every later word cleared. Returns when to play from.
    mutating func backWord() -> Int? {
        let target: Place? = if let place { before(place) ?? place } else { last }
        guard let target else { return nil }
        let from = lines[target.line].words[target.word].start ?? lines[target.line].start
        clear(from: target)
        return max(0, from - Self.runUp)
    }

    /// Back to the start of the line being timed, or of the line before when at a line's
    /// first word, its words and every later one cleared. Returns when to play from.
    mutating func backLine() -> Int? {
        let line: Int? = if let place { place.word > 0 ? place.line : max(0, place.line - 1) } else { last?.line }
        guard let line else { return nil }
        clear(from: Place(line: line, word: 0))
        return max(0, lines[line].start - Self.runUp)
    }

    /// The timed words, line by line: a line from its first timed word's start to its last's
    /// end. Lines with no word timed are left out.
    func saved() -> [SavedLine] {
        lines.compactMap { line in
            let words = line.words.compactMap { word -> SavedLine.Word? in
                guard let start = word.start, let end = word.end else { return nil }
                return SavedLine.Word(start: start, end: end, text: word.text)
            }
            guard let first = words.first, let last = words.last else { return nil }
            return SavedLine(start: first.start, end: last.end, text: line.text, words: words)
        }
    }

    private var last: Place? {
        guard let line = lines.indices.last else { return nil }
        return Place(line: line, word: lines[line].words.count - 1)
    }

    private func after(_ place: Place) -> Place? {
        if place.word + 1 < lines[place.line].words.count { return Place(line: place.line, word: place.word + 1) }
        return place.line + 1 < lines.count ? Place(line: place.line + 1, word: 0) : nil
    }

    private func before(_ place: Place) -> Place? {
        if place.word > 0 { return Place(line: place.line, word: place.word - 1) }
        guard place.line > 0 else { return nil }
        return Place(line: place.line - 1, word: lines[place.line - 1].words.count - 1)
    }

    private mutating func clear(from target: Place) {
        pressedAt = nil
        for line in target.line..<lines.count {
            for word in (line == target.line ? target.word : 0)..<lines[line].words.count {
                lines[line].words[word].start = nil
                lines[line].words[word].end = nil
            }
        }
        place = target
    }
}
