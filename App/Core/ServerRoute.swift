import Foundation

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
    private var home: String?
    private var others: [String] = []
    private var current: String?
    private var changed: (@Sendable () -> Void)?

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
        change {
            if home != host { current = nil }
            home = host
            others = hosts
            if let current, !hosts.contains(current) { self.current = nil }
            save()
        }
    }

    var away: String? { locked { current } }
    var setUp: String? { locked { home } }
    var hosts: [String] { locked { (home.map { [$0] } ?? []) + others } }

    func use(_ host: String?) {
        change {
            current = host == home ? nil : host.flatMap { others.contains($0) ? $0 : nil }
            save()
        }
    }

    func resolve(_ url: URL) -> URL {
        guard let route = locked({ () -> (home: String, current: String)? in
            guard let home, let current else { return nil }
            return (home, current)
        }), url.host == route.home else { return url }
        return Self.url(url, at: route.current)
    }

    static func url(_ url: URL, at host: String) -> URL {
        var components = URLComponents(url: url, resolvingAgainstBaseURL: false)
        components?.host = host
        return components?.url ?? url
    }

    /// The Rust engine reads the same settings, and only when told: it went on asking the
    /// address set up while the phone was away from it.
    func onChange(_ action: @escaping @Sendable () -> Void) {
        locked { changed = action }
    }

    /// Told outside the lock: the listener reads the settings back.
    private func change(_ body: () -> Void) {
        let tell = locked { () -> (@Sendable () -> Void)? in
            let before = (home, current)
            body()
            return before == (home, current) ? nil : changed
        }
        tell?()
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
