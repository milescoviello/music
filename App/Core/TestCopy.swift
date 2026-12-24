import Foundation

/// A copy signed in to the real server once replaced the queue a phone was playing, so a copy
/// shares nothing. The simulator is always one unless run with `MUSIC_TEST_COPY=0`.
enum TestCopy {
    static let isOn: Bool = {
        let setting = ProcessInfo.processInfo.environment["MUSIC_TEST_COPY"]
        #if targetEnvironment(simulator)
        return setting != "0"
        #else
        return setting == "1"
        #endif
    }()
}
