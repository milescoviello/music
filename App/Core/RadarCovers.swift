import Foundation

/// Release Radar covers, fetched once each and kept for the app's life: whoever asks while one
/// is on its way waits for that fetch rather than starting another. One the service has none
/// for is not asked for again for ten minutes; one that failed is asked for again next time.
actor RadarCovers {
    enum Fetched: Sendable {
        case data(Data)
        case absent
        case failed
    }

    static let shared = RadarCovers()

    private var kept: [String: Data] = [:]
    private var keptOrder: [String] = []
    private var none: [String: Date] = [:]
    private var coming: [String: Task<Fetched, Never>] = [:]
    private let most: Int

    init(most: Int = 150) {
        self.most = most
    }

    func cover(_ path: String, fetch: @escaping @Sendable () async -> Fetched) async -> Data? {
        if let data = kept[path] { return data }
        if let since = none[path], Date.now.timeIntervalSince(since) < 600 { return nil }
        let task: Task<Fetched, Never>
        if let already = coming[path] {
            task = already
        } else {
            task = Task { await fetch() }
            coming[path] = task
        }
        let fetched = await task.value
        coming[path] = nil
        switch fetched {
        case let .data(data):
            if kept[path] == nil {
                kept[path] = data
                keptOrder.append(path)
                if keptOrder.count > most { kept[keptOrder.removeFirst()] = nil }
            }
            return data
        case .absent:
            none[path] = .now
            return nil
        case .failed:
            return nil
        }
    }
}
