import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Testing

@testable import MusicLogic

struct FetchRetryTests {
    private let now = Date(timeIntervalSince1970: 1_793_700_000)

    @Test func aDroppedConnectionIsWorthAnotherTryAndARefusalIsNot() {
        #expect(FetchRetry.isTransient(URLError(.networkConnectionLost)))
        #expect(FetchRetry.isTransient(URLError(.timedOut)))
        #expect(FetchRetry.isTransient(URLError(.cannotConnectToHost)))
        #expect(!FetchRetry.isTransient(URLError(.badServerResponse)))
        #expect(!FetchRetry.isTransient(CocoaError(.fileWriteOutOfSpace)))
    }

    @Test func eachFailureWaitsTwiceAsLongUpToTenMinutes() {
        #expect(FetchRetry.delay(afterFailures: 1) == 30)
        #expect(FetchRetry.delay(afterFailures: 2) == 60)
        #expect(FetchRetry.delay(afterFailures: 3) == 120)
        #expect(FetchRetry.delay(afterFailures: 9) == 600)
    }

    @Test func aFailedSongWaitsThenMayGoAgain() {
        var retry = FetchRetry()
        #expect(!retry.isWaiting("a", at: now))
        retry.failed("a", at: now)
        #expect(retry.isWaiting("a", at: now.addingTimeInterval(29)))
        #expect(!retry.isWaiting("a", at: now.addingTimeInterval(31)))
        #expect(retry.nextTry(among: ["a", "b"], after: now) == now.addingTimeInterval(30))
        #expect(retry.nextTry(among: ["b"], after: now) == nil)

        retry.succeeded("a")
        #expect(!retry.isWaiting("a", at: now))
    }

    @Test func theNetworkComingBackLetsEverythingGoAtOnce() {
        var retry = FetchRetry()
        retry.failed("a", at: now)
        retry.failed("a", at: now)
        #expect(retry.isWaiting("a", at: now.addingTimeInterval(45)))
        retry.networkReturned(at: now.addingTimeInterval(5))
        #expect(!retry.isWaiting("a", at: now.addingTimeInterval(6)))
        let next = retry.failed("a", at: now.addingTimeInterval(6))
        #expect(next == 120)
    }
}

struct BatchTests {
    @Test func aLongListIsFetchedInBatchesAndComesBackInItsOwnOrder() async throws {
        let ids = (0..<250).map { "song-\($0)" }
        let found = try await ids.inBatches(of: 100) { batch -> [String] in
            if batch.first == "song-0" { try await Task.sleep(for: .milliseconds(30)) }
            return ["\(batch.count)"] + batch.filter { $0 != "song-7" }
        }
        #expect(found.filter { !$0.hasPrefix("song") } == ["100", "100", "50"])
        #expect(found.filter { $0.hasPrefix("song") } == ids.filter { $0 != "song-7" })
    }

    @Test func anEmptyListFetchesNothing() async throws {
        let found = try await [String]().inBatches(of: 100) { _ -> [String] in ["asked"] }
        #expect(found.isEmpty)
    }

    @Test func aBatchThatFailsFailsTheWholeFetch() async {
        await #expect(throws: URLError.self) {
            try await ["a", "b"].inBatches(of: 1) { batch -> [String] in
                if batch == ["b"] { throw URLError(.timedOut) }
                return batch
            }
        }
    }

    @Test func manySongsAreReadFromTheirOwnKey() throws {
        let answer = Data(#"{"subsonic-response":{"status":"ok","songs":{"song":[{"id":"a","title":"Song A"}]}}}"#.utf8)
        let decoded = try JSONDecoder().decode(SubsonicEnvelope<FetchedSongs>.self, from: answer)
        #expect(decoded.subsonicResponse.payload?.song.map(\.id) == ["a"])
    }
}
