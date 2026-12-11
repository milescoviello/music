import Foundation
import Testing
#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

@testable import MusicLogic

/// What the remote server's accept loop does when `accept` fails.
struct RemoteHTTPServerTests {
    @Test func aDeadListeningSocketIsReplacedNotRetried() {
        // What every accept answers once iOS has taken back a suspended app's listening
        // socket: retrying it held a core until iOS ended the app.
        #expect(HTTPServer.afterFailedAccept(errno: ECONNABORTED) == .reopen)
    }

    @Test func anInterruptedAcceptIsRetriedAndAClosedSocketEndsTheLoop() {
        #expect(HTTPServer.afterFailedAccept(errno: EINTR) == .retry)
        #expect(HTTPServer.afterFailedAccept(errno: EBADF) == .stop)
        #expect(HTTPServer.afterFailedAccept(errno: EINVAL) == .stop)
    }
}
