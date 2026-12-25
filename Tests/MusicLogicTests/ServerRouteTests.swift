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
}
