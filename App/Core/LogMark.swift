import Foundation

struct LogMark {
    static let key = "autoLogs.sentThroughReference"
    static let earlierKey = "autoLogs.sentThrough"

    let defaults: UserDefaults

    func load() -> Date? {
        if let reference = defaults.object(forKey: Self.key) as? Double {
            return Date(timeIntervalSinceReferenceDate: reference)
        }
        return (defaults.object(forKey: Self.earlierKey) as? Double).map(Date.init(timeIntervalSince1970:))
    }

    func save(_ date: Date) {
        defaults.set(date.timeIntervalSinceReferenceDate, forKey: Self.key)
    }
}
