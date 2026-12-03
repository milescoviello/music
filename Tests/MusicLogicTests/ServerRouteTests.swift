import Foundation
import Testing
@testable import MusicLogic

struct ServerRouteTests {
    private func defaults() -> UserDefaults {
        let name = "ServerRouteTests-\(UUID().uuidString)"
        return UserDefaults(suiteName: name)!
    }

    private let stream = URL(string: "http://192.168.50.20:4533/rest/stream.view?id=a")!

    @Test func onlyTheMachineAsSetUpMovesAndOnlyWhenAway() {
        let route = ServerRoute(defaults: defaults())
        route.learn(home: "192.168.50.20", others: ["100.101.102.103"])
        #expect(route.resolve(stream) == stream, "at home, as set up")

        route.use("100.101.102.103")
        #expect(route.resolve(stream).absoluteString == "http://100.101.102.103:4533/rest/stream.view?id=a")
        let elsewhere = URL(string: "http://10.0.0.5:8080/x")!
        #expect(route.resolve(elsewhere) == elsewhere)

        route.use(nil)
        #expect(route.resolve(stream) == stream)
    }

    @Test func anAddressItWasNeverToldOfIsNotUsed() {
        let route = ServerRoute(defaults: defaults())
        route.learn(home: "192.168.50.20", others: ["100.101.102.103"])
        route.use("10.9.9.9")
        #expect(route.away == nil)
        #expect(route.hosts == ["192.168.50.20", "100.101.102.103"])
    }

    @Test func keptAcrossLaunchesAndForgottenWithANewHome() {
        let store = defaults()
        let route = ServerRoute(defaults: store)
        route.learn(home: "192.168.50.20", others: ["100.101.102.103", "192.168.50.20", ""])
        route.use("100.101.102.103")
        #expect(ServerRoute(defaults: store).away == "100.101.102.103")
        #expect(ServerRoute(defaults: store).hosts == ["192.168.50.20", "100.101.102.103"])

        route.learn(home: "10.1.1.1", others: ["100.70.70.70"])
        #expect(route.away == nil)
        #expect(route.resolve(stream) == stream)
    }
}
