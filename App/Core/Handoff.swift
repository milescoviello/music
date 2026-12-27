import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import Observation

/// - **One is playing:** its whole queue is fetched (once; kept for the next time), loaded here paused at where
/// it will have got to, and once the track has opened here it is moved on to where the other device has got to
/// by then and started -- and only when it is sounding is the other told to pause (`POST /v1/release`). The two
/// overlap by a tick rather than leave a gap. - **None is, but one was listened to more recently than this
/// one:** its queue, at the exact place it was paused. - **None answers:** the queue on the server, if another
/// device saved it more recently (`QueueSync`: every pause, and every twenty seconds while playing). -
/// **Otherwise** this device's own queue, as before.
///
/// The same happens, without playing, when the app comes to the front or the desktop's window is focused, so the
/// player already shows what a press of play will play.
///
/// Each paired device is watched over one open connection (`/v1/now/events`) that says something only when there
/// is news -- a track, a pause, a seek -- and the time is worked out here in between, so the device playing is
/// not woken every second to be asked. An older build without it is asked once a second while followed.
@MainActor
@Observable
final class Handoff {
    private(set) var isMoving = false
    private(set) var lastMove: (from: String, at: Date)?

    @ObservationIgnored weak var players: RemotePlayers?
    @ObservationIgnored private weak var app: AppState?
    /// The queue last taken from another device, so taking it again -- the same list, a track or two on -- needs
    /// only where that device has got to.
    @ObservationIgnored private var taken: (peerID: String, queue: RemoteHandoffQueue)?
    @ObservationIgnored private var serverLookedAt: Date?
    /// Paired devices that did not answer the last time, and when: asked again, but not waited for as long, so a
    /// laptop asleep in a bag does not slow down every press.
    @ObservationIgnored private var silentSince: [String: Date] = [:]
    @ObservationIgnored private var playWhenDone = false
    @ObservationIgnored private var caughtUpTo: SharedSession.Version?

    @ObservationIgnored private var lastAnswerAt: Date?
    @ObservationIgnored private var lastPlayingAt: Date?

    private(set) var following: String?

    struct Question: Identifiable, Equatable, Sendable {
        let id: UUID
        let deviceName: String
        let song: String?
        let artist: String?
        let startedHere: Bool
    }

    private(set) var question: Question? {
        didSet {
            let line = question.map { "asked: move it here from \($0.deviceName), or play here separately?" } ?? "question gone"
            Task { await Diagnostics.shared.record("handoff", line) }
        }
    }
    @ObservationIgnored private var asked: Answer?
    @ObservationIgnored private var questionExpiry: Task<Void, Never>?
    @ObservationIgnored private var followed: (computer: RemotePlayers.Computer, base: URL)?
    @ObservationIgnored private var followedState: (state: RemoteState, readAt: Date)?
    @ObservationIgnored private var followedList: UUID?
    @ObservationIgnored private var ticker: Task<Void, Never>?
    @ObservationIgnored private var watchers: [String: Task<Void, Never>] = [:]
    /// What each watched device said last, and what it has said that is not yet acted on.
    @ObservationIgnored private var latest: [String: Answer] = [:]
    @ObservationIgnored private var news: [String: Answer] = [:]
    @ObservationIgnored private var isCatchingUp = false
    @ObservationIgnored private var isObserving = false
    /// For the watch streams: given up on after the silence a ping would have broken.
    @ObservationIgnored private let streaming: URLSessionConfiguration
    #if canImport(UIKit)
    @ObservationIgnored private var isActive = false
    #else
    @ObservationIgnored private var isActive = true
    #endif

    static let startLead: Double = 0.15

    init(app: AppState) {
        self.app = app
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = RemoteControl.silence
        #if !canImport(FoundationNetworking)
        configuration.waitsForConnectivity = false
        #endif
        streaming = configuration
        ServerLink.shared.onSession = { [weak self] in self?.sharedQueueTold() }
    }

    func claimPlay() -> Bool {
        if isMoving {
            playWhenDone = true
            return true
        }
        guard let app, app.credentials != nil else { return false }
        let hasPeers = !(players?.paired.isEmpty ?? true)
        // A paired device playing lately -- followed, or so it said to a look -- is asked first, so the music is
        // taken over at the same second: reachable, it answers in a tenth of a second.
        let followedPlays = followedState?.state.isPlaying == true
        let sharedPlays = ServerLink.shared.isSessionCurrent && ServerLink.shared.session?.isPlaying == true
        if hasPeers, followedPlays || sharedPlays || lastPlayingAt.map({ Date.now.timeIntervalSince($0) < 120 }) == true {
            run(play: true)
            return true
        }
        // Otherwise this device plays at once, and whether another has newer music is looked at as it plays. The
        // shared queue the home server last told is known here without asking anyone: newer, it is what plays,
        // rather than this device's own and then a change to it a moment later.
        catchUpFromSharedQueue()
        if hasPeers || serverIsStale(within: 60) {
            checkAfterPlaying(localSavedAt: app.player.lastSavedAt, list: app.player.queue.listID)
        }
        return false
    }

    /// Play went ahead here without asking: if another device turns out to have been playing, or to have newer
    /// music, the music moves over to it after all.
    private func checkAfterPlaying(localSavedAt: Date?, list: UUID) {
        guard !isMoving, let app, let players else { return }
        isMoving = true
        Task {
            let askServer = serverIsStale(within: 60)
            async let fromServer = serverQueue(asking: askServer, within: 4)
            let answers = await askAll(players.paired, players: players)
            let server = await fromServer
            if askServer { serverLookedAt = .now }
            let player = app.player
            let choice = HandoffChoice.choose(
                peers: answers.map(\.now),
                serverSavedAt: server?.changedAt,
                localSavedAt: localSavedAt
            )
            await record("played at once: \(answers.count) of \(players.paired.count) paired answered → \(choice)")
            isMoving = false
            // Only over the press it followed: not if something else has been put on since.
            guard player.queue.listID == list, player.remote == nil, player.video == nil else { return }
            switch choice {
            case .takeOver(let id), .continueFrom(let id):
                guard let answer = answers.first(where: { $0.now.id == id }) else { return }
                if answer.now.state.isPlaying {
                    ask(about: answer, startedHere: true)
                    return
                }
                isMoving = true
                await bring(from: answer, play: true)
                isMoving = false
            case .server:
                guard let server else { return }
                let index = server.currentID.flatMap { id in server.songs.firstIndex { $0.id == id } } ?? 0
                taken = nil
                player.adopt(songs: server.songs, index: index, positionSeconds: server.positionSeconds,
                             source: server.deviceName, uploading: false)
                player.play(handingOff: false)
                lastMove = (server.deviceName, .now)
            case .here:
                break
            }
        }
    }

    /// The app came to the front, or the desktop's window was focused.
    func look() {
        startFollowing()
        guard !isMoving, let player = app?.player, !player.isPlaying, player.remote == nil,
              player.video == nil, app?.credentials != nil
        else { return }
        run(play: false)
    }

    private func sharedQueueTold() {
        guard isActive else { return }
        catchUpFromSharedQueue()
    }

    @discardableResult
    private func catchUpFromSharedQueue() -> Bool {
        guard let app, app.credentials != nil else { return false }
        let player = app.player
        let link = ServerLink.shared
        guard !player.isPlaying, player.remote == nil, player.video == nil,
              let session = link.session, session.version != caughtUpTo,
              let shared = link.sessionQueue,
              HandoffChoice.catchesUp(sharedSavedAt: shared.changedAt, sharedIsCurrent: link.isSessionCurrent,
                                      localSavedAt: player.lastSavedAt)
        else { return false }
        caughtUpTo = session.version
        let index = shared.currentID.flatMap { id in shared.songs.firstIndex { $0.id == id } } ?? 0
        taken = nil
        player.adopt(songs: shared.songs, index: index, positionSeconds: shared.positionSeconds,
                     source: session.source.isEmpty ? shared.deviceName : session.source, uploading: false)
        lastMove = (shared.deviceName, .now)
        Task { await record("caught up with \(shared.deviceName)'s queue from the home server, at \(LogReport.clock(shared.positionSeconds))") }
        return true
    }

    func setActive(_ active: Bool) {
        guard active != isActive || (active && watchers.isEmpty) else { return }
        isActive = active
        if active {
            startFollowing()
        } else {
            stopFollowing()
        }
    }

    private func run(play: Bool) {
        isMoving = true
        playWhenDone = false
        Task {
            await move(play: play)
            if !play, playWhenDone {
                playWhenDone = false
                await move(play: true)
            }
            isMoving = false
            reconsider()
        }
    }

    /// Notes who went quiet, so the next press does not wait as long on them.
    private func askAll(_ computers: [RemotePlayers.Computer], players: RemotePlayers) async -> [Answer] {
        let silent = silentSince
        let away = ServerLink.shared.status == .linked
            ? Set(computers.map(\.id)).subtracting(players.linkedThroughServer) : []
        let answers: [Answer] = await withTaskGroup(of: Answer?.self) { group in
            for computer in computers {
                let recentlySilent = silent[computer.id].map { Date.now.timeIntervalSince($0) < 300 } ?? false
                let quick = recentlySilent || away.contains(computer.id)
                group.addTask {
                    guard let reply = await players.ask(
                        computer, "v1/now", as: RemoteNow.self, within: quick ? 0.5 : 1.2
                    ) else { return nil }
                    return Answer(computer: computer, now: reply.answer, base: reply.base, roundTrip: reply.roundTrip, at: reply.at)
                }
            }
            var answers: [Answer] = []
            for await answer in group {
                if let answer { answers.append(answer) }
            }
            return answers
        }
        let answered = Set(answers.map(\.computer.id))
        for computer in computers {
            if answered.contains(computer.id) {
                silentSince[computer.id] = nil
            } else if silentSince[computer.id] == nil {
                silentSince[computer.id] = .now
            }
        }
        if !answers.isEmpty { lastAnswerAt = .now }
        if answers.contains(where: { $0.now.state.isPlaying }) {
            lastPlayingAt = .now
        } else if answered.count == computers.count {
            lastPlayingAt = nil
        }
        return answers
    }

    private func serverQueue(asking: Bool, within timeout: TimeInterval) async -> QueueSync.Remote? {
        guard asking, let app else { return nil }
        let saved = await app.queueSync.newest(within: timeout)
        guard let shared = ServerLink.shared.sessionQueue else { return saved }
        guard let saved else { return shared }
        return shared.changedAt > saved.changedAt ? shared : saved
    }

    private func serverIsStale(within seconds: TimeInterval) -> Bool {
        serverLookedAt.map { Date.now.timeIntervalSince($0) > seconds } ?? true
    }

    /// An edit to the queue made here while this device follows one that plays it (the queue shown here is that
    /// device's): sent there too, so the shared queue has it and nothing is lost when the music moves
    /// (docs/CONNECT.md, "Edits from anywhere"). Made here as well, so the screen shows it at once; the places
    /// line up, since this queue is a copy of that one.
    func forward(_ command: RemoteCommand) {
        guard let players, let followed, followedState?.state.isPlaying == true,
              let player = app?.player, !player.isPlaying, player.remote == nil,
              followedList == player.queue.listID
        else { return }
        let computer = followed.computer
        Task {
            let sent = await players.send(command, to: computer)
            await record("\(command.action.rawValue) made here, \(sent ? "sent to" : "could not reach") \(computer.name)")
        }
    }

    private func ask(about answer: Answer, startedHere: Bool) {
        let song = answer.now.state.song
        asked = answer
        question = Question(id: UUID(), deviceName: answer.now.name, song: song?.title,
                            artist: song?.displayArtist ?? song?.artist, startedHere: startedHere)
        questionExpiry?.cancel()
        questionExpiry = Task { [weak self] in
            try? await Task.sleep(for: .seconds(45))
            guard !Task.isCancelled else { return }
            self?.dismissQuestion()
        }
        Task { await record("asked: \(answer.now.name) is playing, move it here or play separately?") }
        #if targetEnvironment(simulator)
        // The look checks' hook: the simulator here can't draw an alert's buttons to tap.
        if let reply = ProcessInfo.processInfo.environment["MUSIC_ANSWER"], reply == "move" || reply == "separate" {
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(2))
                self?.answer(moveHere: reply == "move")
            }
        }
        #endif
    }

    func answer(moveHere: Bool) {
        guard let question, let answer = asked else { return }
        Task { await Diagnostics.shared.record("handoff", moveHere ? "answered: move it here" : "answered: play here separately") }
        dismissQuestion()
        if moveHere {
            isMoving = true
            Task {
                await bring(from: answer, play: true)
                isMoving = false
                await record("moved it here from \(answer.now.name)")
            }
        } else {
            if !question.startedHere { app?.player.play(handingOff: false) }
            Task { await record("played here separately; \(answer.now.name) plays on") }
        }
    }

    func dismissQuestion() {
        questionExpiry?.cancel()
        questionExpiry = nil
        question = nil
        asked = nil
    }

    private struct Answer: Sendable {
        var computer: RemotePlayers.Computer
        var now: RemoteNow
        var base: URL
        var roundTrip: TimeInterval
        var at: Date
    }

    private func move(play: Bool) async {
        guard let app, let players else {
            if play { app?.player.play(handingOff: false) }
            return
        }
        let player = app.player
        let computers = players.paired

        // A press asks the devices first, and the server only when none of them is playing and it has not been
        // asked lately: a device playing is taken over whatever the server holds, and the press was waiting on
        // both.
        let started = Date.now
        let looking = !play
        var askServer = looking
        async let fromServer = serverQueue(asking: looking, within: 4)
        let answers = await askAll(computers, players: players)
        var server = await fromServer
        if play {
            let took = String(format: "%.2f", Date.now.timeIntervalSince(started))
            player.notePressStep("asked \(computers.count) paired: \(answers.count) answered, \(took)s")
            if !answers.contains(where: { $0.now.state.isPlaying }), serverIsStale(within: 60) {
                askServer = true
                server = await serverQueue(asking: true, within: 1.5)
                player.notePressStep("asked the server, \(String(format: "%.2f", Date.now.timeIntervalSince(started)))s in all")
            }
        }
        if askServer { serverLookedAt = .now }

        let answered = Set(answers.map(\.computer.id))
        if !play, answered.count < computers.count { players.lookAround() }

        guard !player.isPlaying, player.remote == nil else { return }

        let choice = HandoffChoice.choose(
            peers: answers.map(\.now),
            serverSavedAt: server?.changedAt,
            localSavedAt: player.lastSavedAt
        )
        await record("\(play ? "play pressed" : "looked"): \(answers.count) of \(computers.count) paired answered\(askServer ? ", server \(server.map { "saved by \($0.deviceName)" } ?? "had nothing newer")" : "") → \(choice)")

        switch choice {
        case .takeOver(let id), .continueFrom(let id):
            guard let answer = answers.first(where: { $0.now.id == id }) else { break }
            if play, answer.now.state.isPlaying {
                // Another device is playing: asked, never taken from it unasked.
                ask(about: answer, startedHere: false)
                return
            }
            await bring(from: answer, play: play)
            if !play, answer.now.state.isPlaying { follow(answer) }
            return
        case .server:
            guard let server else { break }
            let index = server.currentID.flatMap { id in server.songs.firstIndex { $0.id == id } } ?? 0
            taken = nil
            player.adopt(
                songs: server.songs,
                index: index,
                positionSeconds: server.positionSeconds,
                source: server.deviceName,
                uploading: false
            )
            lastMove = (server.deviceName, .now)
        case .here:
            break
        }
        if play { player.play(handingOff: false) }
    }

    private func bring(from answer: Answer, play: Bool) async {
        guard let app, let players else { return }
        let player = app.player
        if play { clearFollow() }
        var now = answer.now
        var base = answer.base
        var readAt = answer.at.addingTimeInterval(-answer.roundTrip / 2)

        let queue: RemoteHandoffQueue
        var position = now.state.position
        if let taken, taken.peerID == now.id, taken.queue.listID == now.listID,
           taken.queue.songs.count == now.count {
            queue = taken.queue
        } else {
            guard let reply = await players.askWhereAnswered(
                answer.computer, at: base, "v1/queue", as: RemoteHandoffQueue.self, within: 10
            ), !reply.answer.songs.isEmpty
            else {
                await record("couldn't fetch \(answer.computer.name)'s queue")
                if play { player.play(handingOff: false) }
                return
            }
            queue = reply.answer
            taken = (now.id, queue)
            position = queue.position
            if position != now.state.position || Date.now.timeIntervalSince(answer.at) > 1,
               let again = await players.ask(answer.computer, "v1/now", as: RemoteNow.self, within: 1.2),
               again.answer.listID == queue.listID {
                now = again.answer
                base = again.base
                readAt = again.at.addingTimeInterval(-again.roundTrip / 2)
                position = now.state.position
            }
        }
        guard queue.songs.indices.contains(position) else {
            if play { player.play(handingOff: false) }
            return
        }

        let state = now.state
        func theirPlace() -> Double { state.elapsed(after: Date.now.timeIntervalSince(readAt)) }
        player.adopt(
            songs: queue.songs,
            index: position,
            positionSeconds: theirPlace(),
            source: queue.source.isEmpty ? now.name : queue.source,
            station: queue.station,
            uploading: false
        )
        lastMove = (now.name, .now)
        guard play else {
            await player.waitUntilHolding(count: queue.songs.count, songID: queue.songs[position].id, atMost: 2)
            return
        }

        let takingOver = state.isPlaying
        if takingOver {
            await player.waitUntilOpened(atMost: 4)
            player.seek(to: theirPlace() + Self.startLead)
        }
        player.play(handingOff: false)
        if takingOver {
            await player.waitUntilSounding(atMost: 1.5)
            await players.release(answer.computer, at: base)
        }
        let song = queue.songs[position].title
        await record("took “\(song)” from \(now.name) at \(LogReport.clock(player.elapsed))\(takingOver ? ", and paused it there" : "")")
    }

    private var shouldWatch: Bool {
        guard isActive, let app, app.credentials != nil else { return false }
        let player = app.player
        return !player.isPlaying && player.remote == nil && player.video == nil
    }

    private var canFollow: Bool { shouldWatch && !isMoving }

    private func startFollowing() {
        observeWatching()
        updateWatching()
    }

    private func observeWatching() {
        guard !isObserving, let app else { return }
        isObserving = true
        withObservationTracking {
            _ = app.credentials != nil
            _ = app.player.isPlaying
            _ = app.player.remote == nil
            _ = app.player.video == nil
            _ = players?.paired.map(\.id)
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.isObserving = false
                self.observeWatching()
                self.updateWatching()
            }
        }
    }

    private func updateWatching() {
        guard shouldWatch, let players else {
            // Playing here while the device followed was playing: the music has moved here, so that one stops.
            if let followed, followedState?.state.isPlaying == true, app?.player.isPlaying == true,
               let players {
                Task {
                    await players.release(followed.computer, at: followed.base)
                    await record("started playing here, so paused \(followed.computer.name)")
                }
            }
            stopWatching()
            clearFollow()
            return
        }
        let paired = players.paired
        let ids = Set(paired.map(\.id))
        for (id, watcher) in watchers where !ids.contains(id) {
            watcher.cancel()
            watchers[id] = nil
            latest[id] = nil
        }
        if let followed, !ids.contains(followed.computer.id) { clearFollow() }
        for computer in paired where watchers[computer.id] == nil {
            let id = computer.id
            watchers[id] = Task { [weak self] in await self?.watch(id) }
        }
    }

    private func stopWatching() {
        for watcher in watchers.values { watcher.cancel() }
        watchers = [:]
        latest = [:]
        news = [:]
    }

    private func stopFollowing() {
        stopWatching()
        ticker?.cancel()
        ticker = nil
        clearFollow()
    }

    /// Out of reach, it is looked for again less and less often, to every fifteen seconds -- a phone asleep in a
    /// pocket, a laptop shut -- since each look wakes the network for nothing.
    private func watch(_ id: String) async {
        var wait: TimeInterval = 3
        var streams = true
        while !Task.isCancelled {
            guard let players, let computer = players.paired.first(where: { $0.id == id }) else { return }
            let quiet = silentSince[computer.id].map { Date.now.timeIntervalSince($0) < 300 } ?? false
            let reply = await players.ask(computer, "v1/now", as: RemoteNow.self, within: quiet ? 0.5 : 1.2)
            guard !Task.isCancelled else { return }
            if let reply {
                silentSince[computer.id] = nil
                wait = 3
                heard(Answer(computer: computer, now: reply.answer, base: reply.base, roundTrip: reply.roundTrip, at: reply.at))
                if streams {
                    let started = Date.now
                    streams = await listen(to: computer, at: reply.base)
                    guard !Task.isCancelled else { return }
                    // Straight away, or not there to listen to: a second's rest, so nothing spins.
                    wait = streams && Date.now.timeIntervalSince(started) > 10 ? 0 : 1
                } else {
                    // An older build: asked each second while followed.
                    wait = followed?.computer.id == computer.id ? 1 : 3
                }
            } else {
                if silentSince[computer.id] == nil { silentSince[computer.id] = .now }
                if followed?.computer.id == computer.id { standStill() }
                wait = min(max(wait, 1.5) * 2, 15)
            }
            if wait > 0 { try? await Task.sleep(for: .seconds(wait)) }
        }
    }

    /// False when it has no such stream, being an older build.
    private func listen(to computer: RemotePlayers.Computer, at base: URL) async -> Bool {
        guard let token = players?.token(for: computer, at: base) else { return true }
        var request = URLRequest(url: base.appendingPathComponent("v1/now/events"))
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = RemoteControl.silence
        do {
            let (status, lines) = try await RemoteLines.open(request, configuration: streaming)
            if status == 404 { return false }
            guard status == 200 else { return true }
            var parser = EventStream.Parser()
            let decoder = JSONDecoder()
            for try await line in lines {
                lastAnswerAt = .now
                guard let event = parser.feed(line), event.name == "now",
                      let now = try? decoder.decode(RemoteNow.self, from: Data(event.data.utf8))
                else { continue }
                heard(Answer(computer: computer, now: now, base: base, roundTrip: 0, at: .now))
            }
        } catch {}
        return true
    }

    private func heard(_ answer: Answer) {
        lastAnswerAt = .now
        latest[answer.computer.id] = answer
        // Paused since, and no other playing: nothing to take over at the same second.
        if answer.now.state.isPlaying {
            lastPlayingAt = .now
        } else if !latest.values.contains(where: { $0.now.state.isPlaying }) {
            lastPlayingAt = nil
        }
        news[answer.computer.id] = answer
        guard !isCatchingUp else { return }
        isCatchingUp = true
        Task {
            while let next = news.first {
                news[next.key] = nil
                await consider(next.value)
            }
            isCatchingUp = false
        }
    }

    private func reconsider() {
        guard canFollow else { return }
        for answer in latest.values { heard(answer) }
    }

    private func consider(_ answer: Answer) async {
        guard canFollow else { return }
        if followed?.computer.id == answer.computer.id {
            await keepUp(with: answer)
        } else if answer.now.state.isPlaying, answer.now.count > 0,
                  followed == nil || followedState?.state.isPlaying != true {
            await keepUp(with: answer)
        }
    }

    /// The time, four times a second, as the player's own ticks would move it: only while a device being
    /// followed is playing.
    private func updateTicker() {
        let moving = followedState.map { $0.state.isPlaying && !$0.state.isBuffering } ?? false
        if moving, ticker == nil {
            ticker = Task { [weak self] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(250))
                    self?.tick()
                }
            }
        } else if !moving, let running = ticker {
            running.cancel()
            ticker = nil
            tick()
        }
    }

    private func clearFollow() {
        followed = nil
        followedState = nil
        followedList = nil
        if following != nil { following = nil }
        app?.player.endFollowing()
        updateTicker()
    }

    private func standStill() {
        if var last = followedState {
            last.state.elapsed = last.state.elapsed(after: Date.now.timeIntervalSince(last.readAt))
            last.state.isPlaying = false
            followedState = (last.state, .now)
        }
        followed = nil
        if following != nil { following = nil }
        updateTicker()
    }

    private func follow(_ answer: Answer) {
        followed = (answer.computer, answer.base)
        followedState = (answer.now.state, answer.at.addingTimeInterval(-answer.roundTrip / 2))
        followedList = app?.player.queue.listID
        if following != answer.now.name { following = answer.now.name }
        updateTicker()
    }

    private func keepUp(with answer: Answer) async {
        guard let player = app?.player else { return }
        let now = answer.now
        guard now.count > 0 else { return }
        let readAt = answer.at.addingTimeInterval(-answer.roundTrip / 2)
        let place = now.state.elapsed(after: Date.now.timeIntervalSince(readAt))
        let index = now.state.position
        let holdsTheirs = followedList == player.queue.listID && taken?.peerID == now.id
            && taken?.queue.listID == now.listID && player.queue.order.count == now.count
        if holdsTheirs, player.queue.order.indices.contains(index),
           player.queue.tracks.indices.contains(player.queue.order[index]),
           player.queue.tracks[player.queue.order[index]].id == now.state.song?.id {
            if player.queue.position != index { player.follow(to: index, at: place) }
        } else {
            await bring(from: answer, play: false)
            guard canFollow else { return }
        }
        follow(answer)
    }

    private func tick() {
        guard let followed = followedState, canFollow, let player = app?.player else { return }
        player.showFollowed(
            elapsed: followed.state.elapsed(after: Date.now.timeIntervalSince(followed.readAt)),
            playing: followed.state.isPlaying && !followed.state.isBuffering
        )
    }

    private func record(_ line: String) async {
        await Diagnostics.shared.record("handoff", line)
    }
}
