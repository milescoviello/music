import Foundation

/// What this device tells the others of itself: what plays here and its state, the whole
/// queue for a handoff, and the answers relayed through the home server.
extension RemoteControlServer {
    /// What a device reached through the home server is asked (`ServerLink`): the routes a
    /// remote and a handoff use, answered without a socket. The streams the server replays
    /// from the frames `uplink` sends it.
    func relayed(method: String, path: String, body: Data?) -> (status: Int, body: Data?) {
        switch (method, path) {
        case ("GET", "/v1/info"):
            return (200, encode(RemoteInfo(id: id, name: name, addresses: HTTPServer.localAddresses())))
        case ("GET", "/v1/now"):
            return (200, encode(now()))
        case ("GET", "/v1/queue"):
            guard let queue = handoffQueue() else { return (404, nil) }
            return (200, encode(queue))
        case ("POST", "/v1/release"):
            let release = body.flatMap { try? JSONDecoder().decode(RemoteRelease.self, from: $0) }
            app?.player.release(to: release?.to)
            return (204, nil)
        case ("POST", "/v1/command"):
            guard let body, let command = try? JSONDecoder().decode(RemoteCommand.self, from: body) else { return (400, nil) }
            return (perform(command) ? 204 : 409, nil)
        case ("POST", "/v1/peer"):
            // The server already knows every device and where: nothing to keep.
            return (204, nil)
        case ("GET", "/v1/clock"):
            return (200, encode(RemoteClock(uptime: ProcessInfo.processInfo.systemUptime)))
        default:
            return (404, nil)
        }
    }

    /// What plays here, for a device deciding whether to take it over. Nothing while this
    /// device is itself playing to another: its queue is not its own then.
    func now() -> RemoteNow {
        guard let player = app?.player, player.remote == nil else {
            return RemoteNow(id: id, name: name, listID: "", count: 0, state: RemoteState(), savedAt: nil)
        }
        let queue = player.queue
        return RemoteNow(
            id: id,
            name: name,
            listID: queue.isEmpty ? "" : queue.listID.uuidString,
            count: queue.order.count,
            state: currentState(player),
            savedAt: player.lastSavedAt
        )
    }

    func handoffQueue() -> RemoteHandoffQueue? {
        guard let player = app?.player, player.remote == nil, !player.queue.isEmpty else { return nil }
        let queue = player.queue
        var songs: [Song] = []
        var position = 0
        for (place, index) in queue.order.enumerated() where queue.tracks.indices.contains(index) {
            if place == queue.position { position = songs.count }
            songs.append(queue.tracks[index])
        }
        return RemoteHandoffQueue(
            listID: queue.listID.uuidString,
            songs: songs,
            position: position,
            source: queue.sourceDescription,
            station: queue.station,
            repeatMode: queue.repeatMode
        )
    }

    func currentState(_ player: RustPlaybackController) -> RemoteState {
        RemoteState(
            song: player.currentSong,
            isPlaying: player.isPlaying,
            isBuffering: player.isBuffering,
            elapsed: player.elapsedNow,
            duration: player.duration,
            speed: Double(player.speed),
            volume: volume.read(),
            position: player.queue.position,
            repeatMode: player.queue.repeatMode,
            canAddToUpNext: player.canAddToUpNext,
            signalPath: localSignalPath()
        )
    }

    /// The path of what plays here, sent with the state.
    func localSignalPath() -> RemoteSignalPath? {
        guard let app else { return nil }
        return SignalPathLight.local(app).map(RemoteSignalPath.init)
    }

    /// `state` as sent, with the car's timing: the song position leaving the speakers now
    /// (`RemoteState.mediaTime`). Kept off the copy compared, since it changes every instant.
    func timed(_ state: RemoteState, _ player: RustPlaybackController) -> RemoteState {
        var state = state
        let latency = carProvider?.outputLatency ?? 0
        state.mediaTime = max(0, player.elapsedNow - latency)
        state.atUptime = ProcessInfo.processInfo.systemUptime
        state.rate = player.isPlaying && !player.isBuffering ? Double(player.speed) : 0
        state.outputLatency = latency
        return state
    }
}
