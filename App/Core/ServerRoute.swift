import Foundation

final class ServerRoute: @unchecked Sendable {
    static let shared = ServerRoute()

    private let lock = NSLock()
    private let defaults: UserDefaults
    private var home: String?
    private var others: [String] = []
    private var current: String?
    private var changed: (@Sendable () -> Void)?
    private var unansweredRequest: (@Sendable () -> Void)?
    private var hasChanged = false
    private let finds = Tally()
    private let changes = Tally()

    private static let homeKey = "route.home"
    private static let othersKey = "route.others"
    private static let currentKey = "route.current"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        home = defaults.string(forKey: Self.homeKey)
        others = defaults.stringArray(forKey: Self.othersKey) ?? []
        current = defaults.string(forKey: Self.currentKey).flatMap { others.contains($0) ? $0 : nil }
    }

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
        let (moved, tell) = locked { () -> (Bool, (@Sendable () -> Void)?) in
            let before = (home, current)
            body()
            return (before != (home, current), changed)
        }
        guard moved else { return }
        wayChanged()
        tell?()
    }

    func wayChanged() {
        locked { hasChanged = true }
        changes.raise()
    }

    func foundAskingAgain() -> Int {
        let isFirst = locked {
            defer { hasChanged = false }
            return hasChanged
        }
        return isFirst ? finds.raise() : 0
    }

    /// A request sent before a change waits out its whole timeout, so it is asked again once the server is
    /// found. Never a write, which the server may have acted on.
    func read<T: Sendable>(_ ask: @escaping @Sendable () async throws -> T) async throws -> T {
        while true {
            let answer = try await Self.unless(finds, ask)
            if let answer { return answer }
            try Task.checkCancellation()
        }
    }

    func firstToAnswer(_ answers: @escaping @Sendable (String) async -> Bool) async -> String? {
        while !Task.isCancelled {
            let first = try? await Self.unless(changes) { [self] in await askAll(answers) }
            if let first { return first.host }
        }
        return nil
    }

    private struct First: Sendable {
        let host: String?
    }

    /// Where several answer, the one set up is the shorter way, so it gets a head start.
    private func askAll(_ answers: @escaping @Sendable (String) async -> Bool) async -> First {
        let home = setUp
        return await withTaskGroup(of: String?.self) { group in
            for host in hosts {
                group.addTask {
                    if host != home { try? await Task.sleep(for: .milliseconds(250)) }
                    return await answers(host) ? host : nil
                }
            }
            defer { group.cancelAll() }
            for await case let host? in group { return First(host: host) }
            return First(host: nil)
        }
    }

    private static func unless<T: Sendable>(_ tally: Tally, _ ask: @escaping @Sendable () async throws -> T) async throws -> T? {
        let seen = tally.count
        return try await withThrowingTaskGroup(of: T?.self) { group in
            group.addTask { try await ask() }
            group.addTask {
                await tally.past(seen)
                return nil
            }
            defer { group.cancelAll() }
            return try await group.next() ?? nil
        }
    }

    func onUnanswered(_ action: @escaping @Sendable () -> Void) {
        locked { unansweredRequest = action }
    }

    func reporting<T: Sendable>(_ request: () async throws -> T) async throws -> T {
        do {
            return try await request()
        } catch {
            if !error.isCancellation { locked { unansweredRequest }?() }
            throw error
        }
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

extension Error {
    var isCancellation: Bool {
        self is CancellationError || (self as NSError).code == NSURLErrorCancelled
    }
}
