import Foundation

enum RemoteControl {
    static let serviceType = "_music-remote._tcp"
    static let defaultPort: UInt16 = 47823
    static let protocolVersion = 1

    static let silence: TimeInterval = 40
    static let pingInterval: TimeInterval = 15
}

struct RemoteInfo: Codable, Equatable, Sendable {
    var id: String
    var name: String
    var version: Int = RemoteControl.protocolVersion
    /// Every address it can be reached at -- the LAN's and Tailscale's -- so a device that has seen it once can
    /// find it again on another network.
    var addresses: [String]?
}

enum RemotePairing {
    struct Request: Codable, Equatable, Sendable {
        var device: String
    }

    struct Confirm: Codable, Equatable, Sendable {
        var device: String
        var code: String
        var peer: RemotePeer?
    }

    struct Grant: Codable, Equatable, Sendable {
        var token: String
        var id: String
        var name: String
    }
}

struct RemotePeer: Codable, Equatable, Sendable {
    var id: String
    var name: String
    var port: UInt16
    var addresses: [String]
    var token: String
}

struct RemoteNow: Codable, Equatable, Sendable {
    var id: String
    var name: String
    var listID: String
    var count: Int
    var state: RemoteState
    var savedAt: Date?
}

/// Every track in play order, not `RemoteQueue`'s window, because the one taking over keeps it.
struct RemoteHandoffQueue: Codable, Equatable, Sendable {
    var listID: String
    var songs: [Song]
    var position: Int
    var source: String
    var station: Station?
    var repeatMode: RepeatMode
}

struct RemoteRelease: Codable, Equatable, Sendable {
    var to: String
}

/// The key is a pairing code too long to guess, good for ten minutes, so scanning it is the whole pairing:
/// nothing to type.
struct PairingLink: Equatable, Sendable {
    static let scheme = "music-remote"

    var id: String
    var name: String
    var port: UInt16
    var addresses: [String]
    var key: String

    var url: URL {
        var components = URLComponents()
        components.scheme = Self.scheme
        components.host = "pair"
        components.queryItems = [
            URLQueryItem(name: "id", value: id),
            URLQueryItem(name: "n", value: name),
            URLQueryItem(name: "p", value: String(port)),
            URLQueryItem(name: "a", value: addresses.joined(separator: ",")),
            URLQueryItem(name: "k", value: key),
        ]
        return components.url ?? URL(string: "\(Self.scheme)://pair")!
    }

    init(id: String, name: String, port: UInt16, addresses: [String], key: String) {
        self.id = id
        self.name = name
        self.port = port
        self.addresses = addresses
        self.key = key
    }

    init?(_ url: URL) {
        guard url.scheme?.lowercased() == Self.scheme, url.host?.lowercased() == "pair",
              let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems
        else { return nil }
        func value(_ name: String) -> String? {
            items.first { $0.name == name }?.value.flatMap { $0.isEmpty ? nil : $0 }
        }
        guard let id = value("id"), let key = value("k"),
              let addresses = value("a")?.split(separator: ",").map(String.init), !addresses.isEmpty
        else { return nil }
        self.init(
            id: id,
            name: value("n") ?? "Computer",
            port: value("p").flatMap(UInt16.init) ?? RemoteControl.defaultPort,
            addresses: addresses,
            key: key
        )
    }
}

/// Not a task group: a group always waits for every child before it returns, so one address that never answers
/// -- or a server slow to answer at all -- held up a press of play for its whole timeout, cancelled or not.
enum Race {
    static func first<Answer: Sendable>(
        of jobs: [@Sendable () async -> Answer?],
        within seconds: TimeInterval
    ) async -> Answer? {
        guard !jobs.isEmpty else { return nil }
        return await withCheckedContinuation { continuation in
            let finish = Finish(continuation, waitingFor: jobs.count)
            for job in jobs {
                Task.detached { finish.offer(await job()) }
            }
            Task.detached {
                try? await Task.sleep(for: .seconds(seconds))
                finish.giveUp()
            }
        }
    }

    private final class Finish<Answer: Sendable>: @unchecked Sendable {
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Answer?, Never>?
        private var waitingFor: Int

        init(_ continuation: CheckedContinuation<Answer?, Never>, waitingFor: Int) {
            self.continuation = continuation
            self.waitingFor = waitingFor
        }

        func offer(_ answer: Answer?) {
            lock.lock()
            waitingFor -= 1
            let done = answer != nil || waitingFor == 0
            let continuation = done ? self.continuation : nil
            if done { self.continuation = nil }
            lock.unlock()
            continuation?.resume(returning: answer)
        }

        func giveUp() {
            lock.lock()
            let continuation = self.continuation
            self.continuation = nil
            lock.unlock()
            continuation?.resume(returning: nil)
        }
    }
}

enum HandoffChoice: Equatable, Sendable {
    case takeOver(peer: String)
    case continueFrom(peer: String)
    case server
    case here

    /// A second's leeway, because two devices' clocks are never quite the same.
    static func choose(peers: [RemoteNow], serverSavedAt: Date?, localSavedAt: Date?) -> HandoffChoice {
        let candidates = peers.filter { $0.count > 0 }
        if let playing = candidates.filter({ $0.state.isPlaying })
            .max(by: { ($0.savedAt ?? .distantPast) < ($1.savedAt ?? .distantPast) }) {
            return .takeOver(peer: playing.id)
        }
        let local = localSavedAt ?? .distantPast
        let newestPeer = candidates.compactMap { peer in peer.savedAt.map { (peer.id, $0) } }
            .max { $0.1 < $1.1 }
        let peerIsNewer = newestPeer.map { $0.1 > local.addingTimeInterval(1) } ?? false
        let serverIsNewer = serverSavedAt.map { $0 > local.addingTimeInterval(1) } ?? false
        switch (peerIsNewer, serverIsNewer) {
        case (true, true):
            return serverSavedAt! > newestPeer!.1.addingTimeInterval(5) ? .server : .continueFrom(peer: newestPeer!.0)
        case (true, false):
            return .continueFrom(peer: newestPeer!.0)
        case (false, true):
            return .server
        case (false, false):
            return .here
        }
    }

    /// Not one told of before this device slept, which may have moved on.
    static func catchesUp(sharedSavedAt: Date?, sharedIsCurrent: Bool, localSavedAt: Date?) -> Bool {
        guard sharedIsCurrent, let shared = sharedSavedAt else { return false }
        return shared > (localSavedAt ?? .distantPast).addingTimeInterval(1)
    }
}

struct RemoteHello: Codable, Equatable, Sendable {
    var id: String
    var name: String
    var server: String?
}

struct RemoteCommand: Codable, Equatable, Sendable {
    enum Action: String, Codable, Sendable {
        case play, pause, toggle, next, previous
        case seek
        case skip
        case speed
        case volume
        case startOver
        case playSongs
        case playNext, addToUpNext, append
        case jump
        case remove
        case move
        case clearQueue
        case shuffle
        case `repeat`
        case playItem
        /// The local token only (`engine.json`): a paired phone cannot quit the computer's player.
        case quit
    }

    var action: Action
    var seconds: Double?
    var value: Double?
    var index: Int?
    var to: Int?
    var songs: [Song]?
    var source: String?
    var shuffled: Bool?
    var paused: Bool?
    var repeatMode: RepeatMode?
    var station: Station?
    var kind: String?
    var id: String?

    init(_ action: Action) {
        self.action = action
    }

    static func seek(to seconds: Double) -> RemoteCommand {
        var command = RemoteCommand(.seek)
        command.seconds = seconds
        return command
    }

    static func skip(by seconds: Double) -> RemoteCommand {
        var command = RemoteCommand(.skip)
        command.seconds = seconds
        return command
    }

    static func speed(_ value: Float) -> RemoteCommand {
        var command = RemoteCommand(.speed)
        command.value = Double(value)
        return command
    }

    static func volume(_ value: Double) -> RemoteCommand {
        var command = RemoteCommand(.volume)
        command.value = value
        return command
    }

    static func playSongs(
        _ songs: [Song],
        from index: Int,
        source: String,
        shuffled: Bool = false,
        startAt seconds: Double = 0,
        station: Station? = nil,
        paused: Bool = false
    ) -> RemoteCommand {
        var command = RemoteCommand(.playSongs)
        command.songs = songs
        command.index = index
        command.source = source
        command.shuffled = shuffled ? true : nil
        command.seconds = seconds > 0 ? seconds : nil
        command.station = station
        command.paused = paused ? true : nil
        return command
    }

    static func songs(_ action: Action, _ songs: [Song]) -> RemoteCommand {
        var command = RemoteCommand(action)
        command.songs = songs
        return command
    }

    static func at(_ action: Action, _ index: Int, to destination: Int? = nil) -> RemoteCommand {
        var command = RemoteCommand(action)
        command.index = index
        command.to = destination
        return command
    }

    static func shuffle(_ on: Bool) -> RemoteCommand {
        var command = RemoteCommand(.shuffle)
        command.shuffled = on
        return command
    }

    static func `repeat`(_ mode: RepeatMode) -> RemoteCommand {
        var command = RemoteCommand(.repeat)
        command.repeatMode = mode
        return command
    }
}

struct RemoteState: Codable, Equatable, Sendable {
    var song: Song?
    var isPlaying = false
    var isBuffering = false
    var elapsed: Double = 0
    var duration: Double = 0
    var speed: Double = 1
    var volume: Double = 1
    var position = 0
    var repeatMode: RepeatMode = .off
    var canAddToUpNext = false
    /// Set only on the copy sent, never on the one compared: it changes every instant.
    var mediaTime: Double?
    var atUptime: Double?
    var rate: Double?
    var outputLatency: Double?
    var signalPath: RemoteSignalPath?

    func elapsed(after interval: TimeInterval) -> Double {
        guard isPlaying, !isBuffering else { return elapsed }
        let moved = elapsed + max(0, interval) * speed
        return duration > 0 ? min(moved, duration) : moved
    }

    func differs(from previous: RemoteState, after interval: TimeInterval, by tolerance: Double = 1) -> Bool {
        var timeless = self
        timeless.elapsed = previous.elapsed
        guard timeless == previous else { return true }
        return abs(previous.elapsed(after: interval) - elapsed) > tolerance
    }
}

/// A window rather than the queue, because the queue can be a smart playlist of the whole library, 28,000 songs
/// that would be megabytes on every change. The window moves in steps, so a long queue is re-sent every fifty
/// tracks rather than every track.
struct RemoteQueue: Codable, Equatable, Sendable {
    var offset: Int
    var count: Int
    var songs: [Song]
    var source: String
    var isShuffled: Bool
    var station: Station?

    static let behind = 25
    static let step = 50
    static let size = 300

    static func range(around position: Int, count: Int) -> Range<Int> {
        let start = min(max(0, position - behind) / step * step, max(0, count - size))
        return start..<min(count, start + size)
    }

    init(offset: Int, count: Int, songs: [Song], source: String, isShuffled: Bool, station: Station? = nil) {
        self.offset = offset
        self.count = count
        self.songs = songs
        self.source = source
        self.isShuffled = isShuffled
        self.station = station
    }

    init(_ queue: PlaybackQueue) {
        let range = Self.range(around: queue.position, count: queue.order.count)
        self.init(
            offset: range.lowerBound,
            count: queue.order.count,
            songs: queue.order[range].compactMap { queue.tracks.indices.contains($0) ? queue.tracks[$0] : nil },
            source: queue.sourceDescription,
            isShuffled: queue.isShuffled,
            station: queue.station
        )
    }
}

struct RemoteMirror: Sendable {
    private(set) var window: RemoteQueue?
    private(set) var state = RemoteState()
    private(set) var stateReceivedAt = Date.distantPast
    private(set) var queue = PlaybackQueue()

    mutating func apply(_ window: RemoteQueue) {
        self.window = window
        queue = PlaybackQueue(
            tracks: window.songs,
            order: Array(window.songs.indices),
            position: localPosition(state.position, in: window),
            repeatMode: state.repeatMode,
            isShuffled: window.isShuffled,
            sourceDescription: window.source,
            station: window.station
        )
    }

    mutating func apply(_ state: RemoteState, at time: Date) {
        self.state = state
        stateReceivedAt = time
        // Position and repeat leave the queue's `listID` alone, so the queue view keeps its rows.
        if let window {
            let position = localPosition(state.position, in: window)
            if queue.position != position { queue.position = position }
        }
        if queue.repeatMode != state.repeatMode { queue.repeatMode = state.repeatMode }
    }

    func elapsed(at time: Date) -> Double {
        state.elapsed(after: time.timeIntervalSince(stateReceivedAt))
    }

    mutating func correct(elapsed: Double, at time: Date) {
        state.elapsed = elapsed
        stateReceivedAt = time
    }

    /// Shows a command's effect before the desktop confirms it, where waiting would show the old value for a
    /// moment: a seek would snap the slider back, a volume slider would fight the finger.
    mutating func anticipate(_ command: RemoteCommand, at time: Date) {
        switch command.action {
        case .seek:
            guard let seconds = command.seconds else { return }
            state.elapsed = seconds
            stateReceivedAt = time
        case .volume:
            guard let value = command.value else { return }
            state.volume = value
        default:
            break
        }
    }

    func translate(_ command: RemoteCommand) -> RemoteCommand {
        let offset = window?.offset ?? 0
        var command = command
        switch command.action {
        case .jump, .remove, .move:
            command.index = command.index.map { $0 + offset }
            command.to = command.to.map { $0 + offset }
        default:
            break
        }
        return command
    }

    private func localPosition(_ position: Int, in window: RemoteQueue) -> Int {
        min(max(0, position - window.offset), max(0, window.songs.count - 1))
    }
}

@MainActor
protocol RemotePlayerLink: AnyObject {
    var elapsedNow: Double { get }
    func send(_ command: RemoteCommand)
    func keepExact()
}

enum EventStream {
    struct Event: Equatable, Sendable {
        var name: String
        var data: String
    }

    /// `data` must be a single line, which `JSONEncoder` output is unless asked to pretty-print.
    static func frame(_ name: String, _ data: String) -> String {
        "event: \(name)\ndata: \(data)\n\n"
    }

    static let ping = ": ping\n\n"

    struct Parser {
        private var name: String?

        mutating func feed(_ line: some StringProtocol) -> Event? {
            var line = Substring(line)
            if line.hasSuffix("\r") { line = line.dropLast() }
            if line.hasPrefix("event:") {
                name = Self.value(line.dropFirst(6))
                return nil
            }
            guard line.hasPrefix("data:") else { return nil }
            defer { name = nil }
            return Event(name: name ?? "message", data: Self.value(line.dropFirst(5)))
        }

        private static func value(_ field: Substring) -> String {
            String(field.hasPrefix(" ") ? field.dropFirst() : field)
        }
    }
}

struct SharedSession: Codable, Equatable, Sendable {
    struct Version: Codable, Equatable, Sendable {
        var counter: Int64
        var device: String
    }

    var version: Version
    var device: String
    var deviceName: String
    var listID: String
    var count: Int
    var source: String
    var queue: RemoteHandoffQueue
    var isPlaying: Bool
    var elapsed: Double
    var at: Double

    /// Where a session sent put the song, kept by the device that sent it: a song more than five seconds from
    /// where that says it should be by now (a seek, a stall) is news, since the server's copy is where the other
    /// devices pick the music up.
    struct Place: Equatable, Sendable {
        var elapsed: Double
        var at: Date

        static let slack: TimeInterval = 5

        func isOff(from elapsedNow: Double, playing: Bool, speed: Double, at now: Date) -> Bool {
            let expected = elapsed + (playing ? now.timeIntervalSince(at) * speed : 0)
            return abs(elapsedNow - expected) > Self.slack
        }
    }
}

struct RemoteMediaIndex: Codable, Equatable, Sendable {
    var ids: [String]
}

enum RemoteMedia {
    static func range(_ header: String?, total: Int, limit: Int = 16 << 20) -> Range<Int>? {
        guard let header, header.hasPrefix("bytes=") else { return nil }
        let spec = header.dropFirst(6).split(separator: ",").first.map(String.init) ?? ""
        let ends = spec.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
        guard ends.count == 2 else { return nil }
        if ends[0].isEmpty, let tail = Int(ends[1]) {
            let start = max(0, total - tail)
            return start..<total
        }
        guard let start = Int(ends[0]) else { return nil }
        let wanted = Int(ends[1]).map { $0 + 1 } ?? total
        let end = min(wanted, total, start + limit)
        return start..<max(start, end)
    }

    static func contentType(for suffix: String) -> String {
        switch suffix.lowercased() {
        case "flac": "audio/flac"
        case "mp3": "audio/mpeg"
        case "m4a", "alac", "aac": "audio/mp4"
        case "ogg", "oga": "audio/ogg"
        case "opus": "audio/ogg"
        case "wav": "audio/wav"
        default: "application/octet-stream"
        }
    }
}
