import Foundation
import Testing
@testable import MusicLogic

/// What the log says about a request, and what counts as the same request again.
struct RequestLogTests {
    @Test func noQueryAndNoTokenInThePlace() {
        #expect(RequestLog.place(URL(string: "http://192.168.1.148:4533/rest/stream.view?u=miles&t=secret")) == "192.168.1.148:4533/rest/stream.view")
        let token = String(repeating: "a1", count: 30)
        #expect(RequestLog.place(path: "/v1/media/\(token)/song1") == "/v1/media/…/song1")
        #expect(RequestLog.place(path: "/v2/devices/acct-ff00/now") == "/v2/devices/…/now")
    }

    @Test func idsCountAsOneKind() {
        let place = "192.168.1.148:8650/v1/radar/a1d35f6e-8e90-4e96-a839-eec0460c62d7/cover"
        #expect(RequestLog.kind(of: place) == "192.168.1.148:8650/v1/radar/:id/cover")
        #expect(RequestLog.kind(of: "192.168.1.148:8650/v1/songs/0bgABH4Cl8zTScv5FXNo5T") == "192.168.1.148:8650/v1/songs/:id")
        // Words stay words.
        #expect(RequestLog.kind(of: "192.168.1.148:4533/rest/getCoverArt") == "192.168.1.148:4533/rest/getCoverArt")
    }

    @Test func sizes() {
        #expect(RequestLog.size(312) == "312 B")
        #expect(RequestLog.size(4_100) == "4.1 KB")
        #expect(RequestLog.size(2_300_000) == "2.3 MB")
    }
}
