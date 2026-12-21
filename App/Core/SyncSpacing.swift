import Foundation

struct SyncSpacing: Sendable {
    let minimum: TimeInterval
    private(set) var lastFinished: Date?

    init(minimum: TimeInterval) {
        self.minimum = minimum
    }

    func allows(at now: Date) -> Bool {
        lastFinished.map { now.timeIntervalSince($0) >= minimum } ?? true
    }

    mutating func finished(at now: Date) {
        lastFinished = now
    }
}
