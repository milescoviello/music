import Foundation
import Testing

@testable import MusicLogic

struct LogMarkTests {
    private func fresh() -> UserDefaults {
        let name = "LogMarkTests-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: name)!
        defaults.removePersistentDomain(forName: name)
        return defaults
    }

    @Test func aSavedMarkReadsBackAsTheSameMoment() {
        let mark = LogMark(defaults: fresh())
        for offset in [0.000_001_234, 0.123_456_789, 3_600.987_654_321] {
            let line = Date(timeIntervalSinceReferenceDate: 787_000_000 + offset)
            mark.save(line)
            #expect(mark.load() == line)
        }
    }

    @Test func aMarkFromAnEarlierVersionIsStillRead() {
        let defaults = fresh()
        defaults.set(1_797_744_438.5, forKey: LogMark.earlierKey)
        #expect(LogMark(defaults: defaults).load() == Date(timeIntervalSince1970: 1_797_744_438.5))
    }
}
