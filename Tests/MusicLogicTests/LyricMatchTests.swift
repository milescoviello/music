import Foundation
import Testing

@testable import MusicLogic

struct LyricMatchTests {
    @Test func aMatchKeepsItsSongAndTimestamp() throws {
        let json = #"{"song_id":"s1","title":"Paper Moons","artist":"The Lanterns","line":"walkin' home slow","at_ms":84200,"extra":1}"#
        let match = try JSONDecoder().decode(LyricMatch.self, from: Data(json.utf8))
        #expect(match.songID == "s1")
        #expect(match.atMs == 84_200)
        #expect(match.line == "walkin' home slow")
    }

    @Test func untimedLinesHaveNoTimestamp() throws {
        let match = try JSONDecoder().decode(LyricMatch.self, from: Data(#"{"song_id":"s2"}"#.utf8))
        #expect(match.atMs == nil)
        #expect(match.title == nil)
    }
}
