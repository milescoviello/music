import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

extension URLSession {
    /// `data(for:)`, except on the Linux desktop, where libcurl does the request itself
    /// (`CurlFetch`): Foundation's URLSession there drives libcurl through a timer and a
    /// dispatch source per socket, reset at every few kilobytes, which on the 2009 MacBook
    /// was most of what a launch's requests cost. The phone keeps Apple's URLSession.
    /// Logged, as every request is (`RequestLog`).
    func fetch(_ request: URLRequest) async throws -> (Data, URLResponse) {
        let started = Date.now
        do {
            #if os(Linux) && canImport(CCurl)
            // The shorter of the session's and the request's own, as URLSession would: a quick
            // question (`SubsonicClient.ping(timeout:)`) waited the session's whole eight seconds.
            let answer = try await CurlFetch.data(for: request, timeout: min(request.timeoutInterval, configuration.timeoutIntervalForRequest))
            #else
            let answer = try await data(for: request)
            #endif
            RequestLog.shared.record(request, answer.1, bytes: answer.0.count, since: started)
            return answer
        } catch {
            RequestLog.shared.record(request, nil, bytes: 0, since: started, error: error)
            throw error
        }
    }

    func fetch(from url: URL) async throws -> (Data, URLResponse) {
        try await fetch(URLRequest(url: url))
    }

    /// `data(for:)`, logged: the device links and the remote control. On the desktop these
    /// go through libcurl as well (`fetch`): Foundation's URLSession kept each connection it
    /// had used watched on libdispatch's event thread, which, with the server link open,
    /// woke hundreds of thousands of times a second.
    func loggedData(for request: URLRequest) async throws -> (Data, URLResponse) {
        #if os(Linux) && canImport(CCurl)
        return try await fetch(request)
        #else
        let started = Date.now
        do {
            let answer = try await data(for: request)
            RequestLog.shared.record(request, answer.1, bytes: answer.0.count, since: started)
            return answer
        } catch {
            RequestLog.shared.record(request, nil, bytes: 0, since: started, error: error)
            throw error
        }
        #endif
    }

    func loggedData(from url: URL) async throws -> (Data, URLResponse) {
        try await loggedData(for: URLRequest(url: url))
    }

    func loggedUpload(for request: URLRequest, fromFile file: URL) async throws -> (Data, URLResponse) {
        let started = Date.now
        do {
            let answer = try await upload(for: request, fromFile: file)
            RequestLog.shared.record(request, answer.1, bytes: answer.0.count, since: started)
            return answer
        } catch {
            RequestLog.shared.record(request, nil, bytes: 0, since: started, error: error)
            throw error
        }
    }

    #if canImport(Darwin)
    func loggedDownload(from url: URL) async throws -> (URL, URLResponse) {
        let started = Date.now
        let request = URLRequest(url: url)
        do {
            let answer = try await download(from: url)
            let size = ((try? FileManager.default.attributesOfItem(atPath: answer.0.path))?[.size] as? Int) ?? 0
            RequestLog.shared.record(request, answer.1, bytes: size, since: started)
            return answer
        } catch {
            RequestLog.shared.record(request, nil, bytes: 0, since: started, error: error)
            throw error
        }
    }
    #endif
}

/// Every request in the log, as `[http]`: the method, where it went, the answer, its size
/// and how long it took, made and served alike (`[served]`, the remote control's). Never
/// the query, which carries the sign-in, nor a token in the path.
///
/// What keeps repeating is counted rather than written each time: the same method, place
/// and answer again within a minute (a device following another asks where it is every
/// second; covers load by the hundred while scrolling) is one line, then one line a minute
/// saying how many more there were. So everything is in the log, and the log is still
/// readable.
final class RequestLog: @unchecked Sendable {
    static let shared = RequestLog()

    private struct Count {
        var times = 0
        var seconds = 0.0
        var bytes = 0
    }

    private let lock = NSLock()
    private var written: [String: Date] = [:]
    private var counted: [String: Count] = [:]
    private var flushedAt = Date.now

    /// A request this app made, answered (`response`) or failed (`error`).
    func record(_ request: URLRequest, _ response: URLResponse?, bytes: Int, since started: Date, error: (any Error)? = nil) {
        let method = request.httpMethod ?? "GET"
        let place = Self.place(request.url)
        let took = Date.now.timeIntervalSince(started)
        let answer: String
        if let error {
            answer = "failed: \(Diagnostics.describe(error))"
        } else {
            answer = "\((response as? HTTPURLResponse)?.statusCode ?? 0)"
        }
        note(area: "http", key: "\(method) \(Self.kind(of: place)) \(error.map { ($0 as NSError).code } ?? 0) \(answer.prefix(3))",
             line: "\(method) \(place) \(answer), \(Self.size(bytes)) in \(Diagnostics.duration(took))",
             took: took, bytes: bytes)
    }

    /// A request another device made of this one's remote control.
    func served(_ method: String, _ path: String, status: Int, to peer: String, took: TimeInterval) {
        let place = Self.place(path: path)
        note(area: "served", key: "\(method) \(Self.kind(of: place)) \(status) \(peer)",
             line: "\(method) \(place) \(status) to \(peer) in \(Diagnostics.duration(took))",
             took: took, bytes: 0)
    }

    /// Anything else that can come many times a second (the shared queue's updates, a
    /// stream's events): written once, then counted the same way. `key` says what counts
    /// as the same again.
    func repeating(_ area: String, key: String, _ line: String) {
        note(area: area, key: "\(area) \(key)", line: line, took: 0, bytes: 0)
    }

    /// The minute's counts as lines, now: before the log is sent.
    func flush() {
        let lines: [String]
        lock.lock()
        lines = takeCounts()
        lock.unlock()
        write(lines, area: "http")
    }

    private func note(area: String, key: String, line: String, took: TimeInterval, bytes: Int) {
        let now = Date.now
        var write: String?
        var summaries: [String] = []
        lock.lock()
        if let last = written[key], now.timeIntervalSince(last) < 60 {
            counted[key, default: Count()].times += 1
            counted[key]?.seconds += took
            counted[key]?.bytes += bytes
        } else {
            written[key] = now
            write = line
        }
        if now.timeIntervalSince(flushedAt) >= 60 { summaries = takeCounts() }
        lock.unlock()
        if let write { self.write([write], area: area) }
        // The minute's counts are requests, whichever line happened to bring them out.
        self.write(summaries, area: "http")
    }

    /// With the lock held.
    private func takeCounts() -> [String] {
        flushedAt = .now
        let lines = counted.sorted { $0.key < $1.key }.map { key, count in
            // The key's method and place, without the codes that keep answers apart.
            let what = key.split(separator: " ").prefix(2).joined(separator: " ")
            let each = Diagnostics.duration(count.seconds / Double(max(count.times, 1)))
            let data = count.bytes > 0 ? ", \(Self.size(count.bytes)) in all" : ""
            return "\(what) \(count.times) more \(count.times == 1 ? "time" : "times") like that in the last minute, \(each) each\(data)"
        }
        counted = [:]
        written = written.filter { Date.now.timeIntervalSince($0.value) < 60 }
        return lines
    }

    private func write(_ lines: [String], area: String) {
        guard !lines.isEmpty else { return }
        Task {
            for line in lines { await Diagnostics.shared.record(area, line) }
        }
    }

    /// "192.168.1.148:8650/rest/getCoverArt", without the query.
    static func place(_ url: URL?) -> String {
        guard let url else { return "?" }
        let host = url.host ?? ""
        let port = url.port.map { ":\($0)" } ?? ""
        return host + port + place(path: url.path)
    }

    /// A path with any token in it taken out: an account token ("acct-..."), and anything
    /// as long as one (a pairing token, a media link's).
    static func place(path: String) -> String {
        let bare = path.split(separator: "?", maxSplits: 1).first.map(String.init) ?? path
        let parts = bare.split(separator: "/", omittingEmptySubsequences: false).map { part in
            part.hasPrefix("acct-") || part.count >= 40 ? "…" : String(part)
        }
        let joined = parts.joined(separator: "/")
        return joined.count > 160 ? String(joined.prefix(160)) + "…" : joined
    }

    /// A place with its ids as ":id", so a request for each of a hundred covers counts as one
    /// kind ("GET host/v1/radar/:id/cover"): the first is written as it was, the rest counted.
    static func kind(of place: String) -> String {
        place.split(separator: "/", omittingEmptySubsequences: false).map { part in
            let isID = part.count >= 16 && part.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }
                && part.contains(where: \.isNumber)
            return isID ? ":id" : String(part)
        }.joined(separator: "/")
    }

    /// "312 B", "4.1 KB", "2.3 MB".
    static func size(_ bytes: Int) -> String {
        if bytes < 1_000 { return "\(bytes) B" }
        if bytes < 1_000_000 { return String(format: "%.1f KB", Double(bytes) / 1_000) }
        return String(format: "%.1f MB", Double(bytes) / 1_000_000)
    }
}
