import Foundation
import Testing
@testable import MusicLogic

@MainActor
struct HomeModelTests {
    @MainActor private final class Gate {
        private var waiting: [CheckedContinuation<Void, Never>] = []
        private var isOpen = false

        func wait() async {
            if isOpen { return }
            await withCheckedContinuation { waiting.append($0) }
        }

        func open() {
            isOpen = true
            waiting.forEach { $0.resume() }
            waiting = []
        }
    }

    private func album(_ id: String) -> Album { Album(id: id, name: "Album \(id)") }

    private func source(starredWaitsFor gate: Gate) -> HomeSource {
        HomeSource(
            saved: { .init() },
            played: { [album("played")] },
            added: { [album("added")] },
            frequent: { [album("often")] },
            starred: { await gate.wait(); return [Song(id: "song", title: "Song A")] },
            lastPlays: { [] },
            month: { [album("month")] },
            genre: { _ in nil },
            savedLibrary: { nil },
            library: { nil },
            filter: { nil }
        )
    }

    private func wait(for condition: () -> Bool) async {
        for _ in 0..<200 where !condition() {
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    @Test func aSlowRequestHoldsUpOnlyItsOwnShelf() async {
        let gate = Gate()
        let model = HomeModel()
        let load = Task { await model.load(from: source(starredWaitsFor: gate), library: "all") }
        await wait { !model.recentlyPlayed.isEmpty && !model.recentlyAdded.isEmpty && !model.mostPlayedThisMonth.isEmpty }
        #expect(model.recentlyPlayed.map(\.id) == ["played"])
        #expect(model.recentlyAdded.map(\.id) == ["added"])
        #expect(model.mostPlayedThisMonth.map(\.id) == ["month"])
        #expect(model.favoriteSongs.isEmpty)
        #expect(!model.hasLoaded)
        gate.open()
        await load.value
        #expect(model.favoriteSongs.map(\.id) == ["song"])
        #expect(model.hasLoaded)
    }

    @Test func savedShelvesShowAtOnceAndAFailedRequestKeepsThem() async {
        let gate = Gate()
        let model = HomeModel()
        var source = source(starredWaitsFor: gate)
        source.saved = { .init(played: [album("saved")], starred: [Song(id: "kept", title: "Song B")]) }
        source.played = { await gate.wait(); return nil }
        source.starred = { await gate.wait(); return nil }
        let slow = source
        let load = Task { await model.load(from: slow, library: "all") }
        await wait { !model.favoriteSongs.isEmpty }
        #expect(model.recentlyPlayed.map(\.id) == ["saved"])
        gate.open()
        await load.value
        #expect(model.recentlyPlayed.map(\.id) == ["saved"])
        #expect(model.favoriteSongs.map(\.id) == ["kept"])
    }

    @Test func askingAgainWhileLoadingRunsOnceMoreAfterwards() async {
        let gate = Gate()
        let model = HomeModel()
        var asked = 0
        var source = source(starredWaitsFor: gate)
        source.added = { asked += 1; return [album("added")] }
        let counted = source
        let first = Task { await model.load(from: counted, library: "all") }
        await wait { asked == 1 }
        let more = [Task { await model.load(from: counted, library: "all") }, Task { await model.load(from: counted, library: "all") }]
        try? await Task.sleep(for: .milliseconds(50))
        #expect(asked == 1)
        gate.open()
        await first.value
        for task in more { await task.value }
        #expect(asked == 2)
    }
}
