import Foundation
import Testing

@testable import MusicLogic

/// The pieces of the devices working together that are plain logic (docs/CONNECT.md).
struct ConnectTests {
    @Test func byteRangesAsPlayersAskForThem() {
        #expect(RemoteMedia.range("bytes=0-65535", total: 1_000_000) == 0..<65536)
        #expect(RemoteMedia.range("bytes=500-", total: 1_000, limit: 10_000) == 500..<1000)
        #expect(RemoteMedia.range("bytes=-100", total: 1_000) == 900..<1000)
        // An open end is served a slice at a time, never the whole file in memory.
        #expect(RemoteMedia.range("bytes=0-", total: 100 << 20, limit: 16 << 20) == 0..<(16 << 20))
        // Asked past the end: clipped to what there is.
        #expect(RemoteMedia.range("bytes=900-5000", total: 1_000) == 900..<1000)
        #expect(RemoteMedia.range(nil, total: 1_000) == nil)
        #expect(RemoteMedia.range("items=0-5", total: 1_000) == nil)
    }

    @Test func aPlayerIsToldWhatItIsGetting() {
        #expect(RemoteMedia.contentType(for: "FLAC") == "audio/flac")
        #expect(RemoteMedia.contentType(for: "m4a") == "audio/mp4")
        #expect(RemoteMedia.contentType(for: "xyz") == "application/octet-stream")
    }

    /// The server reads `listID`, `count` and `version` at the top of a shared queue, and
    /// keeps the newer: a change in those names would leave every device's queue stale there.
    @Test func theSharedQueueSaysWhatTheServerReads() throws {
        let queue = RemoteHandoffQueue(listID: "L1", songs: [Song(id: "s1", title: "One")], position: 0,
                                       source: "Tidewater", station: nil, repeatMode: .off)
        let session = SharedSession(version: .init(counter: 1_700_000_000_000, device: "D"), device: "D",
                                    deviceName: "Desk", listID: "L1", count: 1, source: "Tidewater", queue: queue,
                                    isPlaying: true, elapsed: 42, at: 1_700_000_000)
        let object = try #require(JSONSerialization.jsonObject(with: JSONEncoder().encode(session)) as? [String: Any])
        #expect(object["listID"] as? String == "L1")
        #expect(object["count"] as? Int == 1)
        let version = try #require(object["version"] as? [String: Any])
        #expect(version["counter"] as? Int64 == 1_700_000_000_000)
        #expect(version["device"] as? String == "D")
        #expect(try JSONDecoder().decode(SharedSession.self, from: JSONEncoder().encode(session)) == session)
    }
}
