import Foundation
import Testing
@testable import MusicLogic

struct ServerRouteTests {
    private func defaults() -> UserDefaults {
        let name = "ServerRouteTests-\(UUID().uuidString)"
        return UserDefaults(suiteName: name)!
    }

    private let stream = URL(string: "http://192.0.2.20:4533/rest/stream.view?id=a")!

    @Test func onlyTheMachineAsSetUpMovesAndOnlyWhenAway() {
        let route = ServerRoute(defaults: defaults())
        route.learn(home: "192.0.2.20", others: ["198.51.100.103"])
        #expect(route.resolve(stream) == stream, "at home, as set up")

        route.use("198.51.100.103")
        #expect(route.resolve(stream).absoluteString == "http://198.51.100.103:4533/rest/stream.view?id=a")
        let elsewhere = URL(string: "http://203.0.113.5:8080/x")!
        #expect(route.resolve(elsewhere) == elsewhere)

        route.use(nil)
        #expect(route.resolve(stream) == stream)
    }

    @Test func anAddressItWasNeverToldOfIsNotUsed() {
        let route = ServerRoute(defaults: defaults())
        route.learn(home: "192.0.2.20", others: ["198.51.100.103"])
        route.use("203.0.113.9")
        #expect(route.away == nil)
        #expect(route.hosts == ["192.0.2.20", "198.51.100.103"])
    }

    @Test func aMoveIsToldOnceWithTheSettingsAlreadySaved() {
        final class Seen: @unchecked Sendable {
            let store: UserDefaults
            var hosts: [String?] = []
            init(_ store: UserDefaults) { self.store = store }
        }
        let store = defaults()
        let route = ServerRoute(defaults: store)
        route.learn(home: "192.0.2.20", others: ["198.51.100.103"])
        let seen = Seen(store)
        route.onChange { [unowned route] in
            seen.hosts.append(route.away)
            #expect(seen.store.string(forKey: "route.current") == route.away)
        }
        route.use("198.51.100.103")
        route.use("198.51.100.103")
        route.learn(home: "192.0.2.20", others: ["198.51.100.103"])
        route.use(nil)
        #expect(seen.hosts == ["198.51.100.103", nil])
    }

    @Test func keptAcrossLaunchesAndForgottenWithANewHome() {
        let store = defaults()
        let route = ServerRoute(defaults: store)
        route.learn(home: "192.0.2.20", others: ["198.51.100.103", "192.0.2.20", ""])
        route.use("198.51.100.103")
        #expect(ServerRoute(defaults: store).away == "198.51.100.103")
        #expect(ServerRoute(defaults: store).hosts == ["192.0.2.20", "198.51.100.103"])

        route.learn(home: "203.0.113.1", others: ["198.51.100.70"])
        #expect(route.away == nil)
        #expect(route.resolve(stream) == stream)
    }

    @Test func aRequestThatGoesUnansweredIsToldButNotOneThatWasCancelled() async {
        final class Count: @unchecked Sendable { var told = 0 }
        let route = ServerRoute(defaults: defaults())
        let count = Count()
        route.onUnanswered { count.told += 1 }
        #expect(await (try? route.reporting { 4 }) == 4)
        _ = try? await route.reporting { throw CancellationError() }
        _ = try? await route.reporting { throw URLError(.cancelled) }
        #expect(count.told == 0)
        _ = try? await route.reporting { throw URLError(.timedOut) }
        #expect(count.told == 1)
    }

    private func twoAddresses() -> ServerRoute {
        let route = ServerRoute(defaults: defaults())
        route.learn(home: "192.0.2.20", others: ["198.51.100.103"])
        _ = route.foundAskingAgain()
        return route
    }

    private func hang() async {
        try? await Task.sleep(for: .seconds(8))
    }

    @Test func addressesAreAskedAtOnceAndTheOneSetUpWinsATie() async {
        let route = twoAddresses()
        #expect(await route.firstToAnswer { _ in true } == "192.0.2.20")
        let started = Date.now
        let first = await route.firstToAnswer { host in
            if host == "192.0.2.20" { await hang() }
            return host != "192.0.2.20"
        }
        #expect(first == "198.51.100.103")
        #expect(Date.now.timeIntervalSince(started) < 2)
        #expect(await route.firstToAnswer { _ in false } == nil)
    }

    @Test func addressesAreAskedAgainWhenTheNetworkChangesMeanwhile() async {
        let route = twoAddresses()
        let asked = Tally()
        let started = Date.now
        async let first = route.firstToAnswer { host in
            guard host == "192.0.2.20" else { return false }
            asked.raise()
            if asked.count == 1 { await hang() }
            return true
        }
        await asked.past(0)
        route.wayChanged()
        #expect(await first == "192.0.2.20")
        #expect(Date.now.timeIntervalSince(started) < 4)
    }

    @Test func aReadIsAskedAgainOnlyOnceTheServerIsFoundAfterAChange() async throws {
        let route = twoAddresses()
        let asked = Tally()
        let started = Date.now
        async let answer = route.read {
            asked.raise()
            if asked.count == 1 { await hang() }
            return asked.count
        }
        await asked.past(0)
        #expect(route.foundAskingAgain() == 0, "nothing had changed")
        route.wayChanged()
        while route.foundAskingAgain() == 0, Date.now.timeIntervalSince(started) < 4 {
            route.wayChanged()
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(try await answer == 2)
        #expect(route.foundAskingAgain() == 0, "already asked again")
        #expect(Date.now.timeIntervalSince(started) < 4)
    }

    @Test func aReadGivenUpOnStopsWaiting() async {
        let route = twoAddresses()
        let started = Date.now
        let reading = Task { try await route.read { try await Task.sleep(for: .seconds(8)) } }
        reading.cancel()
        await #expect(throws: CancellationError.self) { try await reading.value }
        #expect(Date.now.timeIntervalSince(started) < 4)
    }

    @Test func aPageAlreadyLoadingShowsItsSavedCopyOnceTheServerIsSilent() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("saved-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let cache = LibraryCache(directory: folder)
        await cache.store(["saved"], for: "page")
        let silences = Tally()
        let started = Date.now
        async let shown: (value: [String]?, isStale: Bool) = cache.value(
            for: "page", savedAfter: { await silences.past(0) }, fetch: { await hang(); return ["fresh"] }
        )
        silences.raise()
        #expect(await shown.value == ["saved"])
        #expect(await shown.isStale)
        #expect(Date.now.timeIntervalSince(started) < 4)

        let fresh: (value: [String]?, isStale: Bool) = await cache.value(
            for: "page", savedAfter: { await silences.past(1) }, fetch: { ["fresh"] }
        )
        #expect(fresh.value == ["fresh"])
        #expect(!fresh.isStale)
    }
}
