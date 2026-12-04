import Foundation
import Testing
@testable import MusicLogic

/// A Release Radar cover is fetched once, however many cards ask for it, and at once.
struct RadarCoversTests {
    final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0
        func add() { lock.lock(); value += 1; lock.unlock() }
        var count: Int { lock.lock(); defer { lock.unlock() }; return value }
    }

    @Test func fetchedOnceAndKept() async {
        let covers = RadarCovers()
        let fetches = Counter()
        let fetch: @Sendable () async -> RadarCovers.Fetched = {
            fetches.add()
            try? await Task.sleep(for: .milliseconds(50))
            return .data(Data([1, 2, 3]))
        }
        // Four cards at once, then one more later.
        async let a = covers.cover("v1/radar/x/cover", fetch: fetch)
        async let b = covers.cover("v1/radar/x/cover", fetch: fetch)
        async let c = covers.cover("v1/radar/x/cover", fetch: fetch)
        async let d = covers.cover("v1/radar/x/cover", fetch: fetch)
        let all = await [a, b, c, d]
        #expect(all.allSatisfy { $0 == Data([1, 2, 3]) })
        #expect(await covers.cover("v1/radar/x/cover", fetch: fetch) == Data([1, 2, 3]))
        #expect(fetches.count == 1)
    }

    @Test func noneIsNotAskedAgainButAFailureIs() async {
        let covers = RadarCovers()
        let fetches = Counter()
        let absent: @Sendable () async -> RadarCovers.Fetched = { fetches.add(); return .absent }
        #expect(await covers.cover("a", fetch: absent) == nil)
        #expect(await covers.cover("a", fetch: absent) == nil)
        #expect(fetches.count == 1)
        let failed: @Sendable () async -> RadarCovers.Fetched = { fetches.add(); return .failed }
        _ = await covers.cover("b", fetch: failed)
        _ = await covers.cover("b", fetch: failed)
        #expect(fetches.count == 3)
    }

    @Test func boundedInCount() async {
        let covers = RadarCovers(most: 2)
        let fetches = Counter()
        let fetch: @Sendable () async -> RadarCovers.Fetched = { fetches.add(); return .data(Data([9])) }
        for path in ["1", "2", "3"] { _ = await covers.cover(path, fetch: fetch) }
        _ = await covers.cover("1", fetch: fetch)   // the oldest went: fetched again
        _ = await covers.cover("3", fetch: fetch)   // still kept
        #expect(fetches.count == 4)
    }
}
