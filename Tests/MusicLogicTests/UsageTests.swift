import Foundation
import Testing
@testable import MusicLogic

@MainActor
struct UsageTests {
    private enum Page {
        case stats
        case album(String)
    }

    @Test func aPageCountsByItsCaseAndNeverWhatItCarries() {
        #expect(Usage.name(of: Page.stats) == "stats")
        #expect(Usage.name(of: Page.album("Glass Harbor")) == "album")
    }

    @Test func countsComeBackMostUsedFirstAndAreKept() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("usage-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let usage = Usage(directory: folder)
        for name in ["stats", "album", "album", "stations", "album", "stats"] { usage.note(name) }
        #expect(usage.ranked.map(\.what) == ["album", "stats", "stations"])
        #expect(usage.ranked.first?.count == 3)

        try await Task.sleep(for: .seconds(3.5))
        let again = Usage(directory: folder)
        #expect(again.counts == ["album": 3, "stats": 2, "stations": 1])
        #expect(abs(again.since.timeIntervalSince(usage.since)) < 1)
    }
}
