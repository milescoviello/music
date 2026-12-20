import SwiftUI

/// The line being sung, lit word by word as each is sung: the words still to come dimmer.
/// Redrawn by a timeline of its own, a dozen times a second, so only this line is -- and
/// only while the time moves: paused, it changes with a seek and not otherwise.
struct SungWords: View {
    @Environment(AppState.self) private var appState
    let words: [WordCue]
    /// When the line is sung, in milliseconds.
    let start: Int

    var body: some View {
        let player = appState.player
        if player.isTimeMoving {
            TimelineView(.periodic(from: .now, by: 0.08)) { _ in
                line(at: player.elapsedNow)
            }
        } else {
            line(at: player.elapsed)
        }
    }

    private func line(at seconds: Double) -> Text {
        let count = WordTiming.sung(words, at: Int(seconds * 1000) - start)
        let done = words.prefix(count).map(\.text).joined()
        let rest = words.dropFirst(count).map(\.text).joined()
        return Text(done) + Text(rest).foregroundStyle(.white.opacity(0.45))
    }
}

/// Which line is being sung, told to the lyrics whenever it changes.
struct LyricClock: View {
    @Environment(AppState.self) private var appState

    let lines: [LyricLine]
    let isSynced: Bool
    let offset: Int
    /// Lines being timed by hand, some perhaps not yet, which the search below would
    /// trip over.
    var isTiming = false
    let onChange: (Int?) -> Void

    var body: some View {
        Color.clear
            .onChange(of: currentLineIndex) { _, index in onChange(index) }
    }

    /// Binary search rather than a scan: called on every tick.
    private var currentLineIndex: Int? {
        guard isSynced, !lines.isEmpty else { return nil }

        // A positive offset means the lines come *sooner* -- OpenSubsonic's rule, and the
        // LRC `[offset:]` tag's it comes from -- so the clock runs ahead by it. This
        // subtracted it, which made a positive offset come later.
        let now = Int(appState.player.elapsed * 1000) + offset
        if isTiming { return LyricsTiming.current(at: now, in: lines) }
        var low = 0
        var high = lines.count - 1
        var result: Int?

        while low <= high {
            let mid = (low + high) / 2
            guard let start = lines[mid].start else {
                low = mid + 1
                continue
            }
            if start <= now {
                result = mid
                low = mid + 1
            } else {
                high = mid - 1
            }
        }
        return result
    }
}
