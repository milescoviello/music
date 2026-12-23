import Foundation
import Testing
@testable import MusicLogic

struct SpotlightContentsTests {
    private let wanted: [String: UInt64] = [
        "song:1": SpotlightContents.hash("Song A", "Test Artist", "Album A"),
        "song:2": SpotlightContents.hash("Song B", "Test Artist", "Album A"),
        "playlist:1": SpotlightContents.hash("Playlist A"),
    ]

    private func filled() -> SpotlightContents {
        var contents = SpotlightContents()
        contents.put(Array(wanted.keys), from: wanted)
        return contents
    }

    @Test func anUnchangedLibraryAsksForNothing() {
        #expect(filled().changes(to: wanted).isEmpty)
    }

    @Test func onlyWhatWasAddedRenamedOrRemovedChanges() {
        var next = wanted
        next["song:1"] = SpotlightContents.hash("Song A (live)", "Test Artist", "Album A")
        next["song:3"] = SpotlightContents.hash("Song C", nil, nil)
        next["playlist:1"] = nil
        let changes = filled().changes(to: next)
        #expect(changes.put == ["song:1", "song:3"])
        #expect(changes.removed == ["playlist:1"])
    }

    @Test func anUpdateCutShortCarriesOnWhereItStopped() throws {
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("spotlight-\(UUID().uuidString).json")
        defer { try? FileManager.default.removeItem(at: file) }
        var contents = SpotlightContents()
        contents.put(["song:1"], from: wanted)
        try contents.save(to: file)
        let saved = try #require(SpotlightContents.saved(at: file))
        #expect(saved.changes(to: wanted).put == ["song:2", "playlist:1"])
    }

    @Test func aNameMovedBetweenFieldsIsAChange() {
        #expect(SpotlightContents.hash("A", "B") != SpotlightContents.hash("AB", nil))
    }
}
