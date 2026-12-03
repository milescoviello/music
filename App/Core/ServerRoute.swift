import Foundation

/// Which address of the server's machine the apps use: the one it was set up with, or another
/// of the same machine's when that one does not answer.
///
/// A home network's address works away from home only through whatever routes it there, and on
/// a network that uses the same range it reaches a stranger's device or nothing. The machine's
/// own Tailscale address works from anywhere Tailscale does. The sonic service, on the same
/// machine, says what its other addresses are (`SonicClient.Status.alsoAt`); every client builds
/// its URLs through `resolve`, so one switch moves the music server, sonic and the videos at once.
/// The address set up stays what is shown and compared everywhere else.
final class ServerRoute: @unchecked Sendable {
    static let shared = ServerRoute()

    private let lock = NSLock()
    private let defaults: UserDefaults
    /// The host as set up, the same machine's other hosts, and the one in use (nil: as set up).
    private var home: String?
    private var others: [String] = []
    private var current: String?

    private static let homeKey = "route.home"
    private static let othersKey = "route.others"
    private static let currentKey = "route.current"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        home = defaults.string(forKey: Self.homeKey)
        others = defaults.stringArray(forKey: Self.othersKey) ?? []
        current = defaults.string(forKey: Self.currentKey).flatMap { others.contains($0) ? $0 : nil }
    }

    /// The machine at `home` is also at `hosts`. A new home forgets the old one's.
    func learn(home host: String, others hosts: [String]) {
        let hosts = hosts.filter { !$0.isEmpty && $0 != host }
        locked {
            if home != host { current = nil }
            home = host
            others = hosts
            if let current, !hosts.contains(current) { self.current = nil }
            save()
        }
    }

    /// The host in use when it is not the one set up.
    var away: String? { locked { current } }
    var setUp: String? { locked { home } }
    /// Every host the machine is known by, the one set up first.
    var hosts: [String] { locked { (home.map { [$0] } ?? []) + others } }

    /// Uses `host` from now on; nil or the set-up host, that one again.
    func use(_ host: String?) {
        locked {
            current = host == home ? nil : host.flatMap { others.contains($0) ? $0 : nil }
            save()
        }
    }

    /// `url` at the host in use, when it points at the machine as set up; anything else as it is.
    func resolve(_ url: URL) -> URL {
        guard let route = locked({ () -> (home: String, current: String)? in
            guard let home, let current else { return nil }
            return (home, current)
        }), url.host == route.home else { return url }
        return Self.url(url, at: route.current)
    }

    /// `url` with its host swapped for `host`.
    static func url(_ url: URL, at host: String) -> URL {
        var components = URLComponents(url: url, resolvingAgainstBaseURL: false)
        components?.host = host
        return components?.url ?? url
    }

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    private func save() {
        defaults.set(home, forKey: Self.homeKey)
        defaults.set(others, forKey: Self.othersKey)
        defaults.set(current, forKey: Self.currentKey)
    }
}
