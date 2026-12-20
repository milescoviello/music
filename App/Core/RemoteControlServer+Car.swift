import Foundation

/// The car's routes: downloaded songs for a device of the account, the car's art, lyrics,
/// levels and browsing, its navigation, and the spectrum it follows.
extension RemoteControlServer {
    /// `GET /v1/media/<token>/<song id>[.<suffix>]`: a song downloaded here, for a device of
    /// the account that cannot reach the music server (`PeerMedia`). The token goes in the
    /// path because a player fetching the address cannot add a header; byte ranges as any
    /// player asks for them.
    func mediaRoute(_ request: HTTPServer.Request, on connection: HTTPConnection) -> Bool {
        let parts = request.path.split(separator: "/").map(String.init)
        guard request.method == "GET", parts.count == 4, parts[0] == "v1", parts[1] == "media" else { return false }
        guard device(forToken: parts[2]) != nil else {
            connection.respond(401)
            return true
        }
        let songID = parts[3].split(separator: ".").first.map(String.init) ?? parts[3]
        guard let file = app?.downloads.localURL(for: songID),
              let handle = try? FileHandle(forReadingFrom: file)
        else {
            connection.respond(404)
            return true
        }
        defer { try? handle.close() }
        let total = (try? FileManager.default.attributesOfItem(atPath: file.path)[.size] as? Int) ?? 0
        let type = RemoteMedia.contentType(for: file.pathExtension)
        guard let range = RemoteMedia.range(request.headers["range"], total: total) else {
            // The whole file, mapped rather than read.
            let data = (try? Data(contentsOf: file, options: .mappedIfSafe)) ?? Data()
            connection.respond(200, body: data, contentType: type, headers: ["Accept-Ranges": "bytes"])
            return true
        }
        guard range.lowerBound < total else {
            connection.respond(416, body: Data(), contentType: type, headers: ["Content-Range": "bytes */\(total)"])
            return true
        }
        try? handle.seek(toOffset: UInt64(range.lowerBound))
        let data = (try? handle.read(upToCount: range.count)) ?? Data()
        connection.respond(206, body: data, contentType: type, headers: [
            "Accept-Ranges": "bytes",
            "Content-Range": "bytes \(range.lowerBound)-\(range.lowerBound + data.count - 1)/\(total)",
        ])
        return true
    }

    /// The car's routes with what they ask for in the path (`RemoteControl`, "The car.").
    /// False for a path that isn't one, which is the caller's 404.
    func carRoute(_ request: HTTPServer.Request, on connection: HTTPConnection) -> Bool {
        let parts = request.path.split(separator: "/").map { String($0).removingPercentEncoding ?? String($0) }
        guard parts.count >= 2, parts[0] == "v1" else { return false }
        let route = parts[1]
        let rest = Array(parts.dropFirst(2))
        switch (request.method, route) {
        case ("POST", "trips"):
            guard device(for: request) != nil else { connection.respond(401); return true }
            guard rest.count == 1, RemoteCarTrips.save(request.body, id: rest[0]) else { connection.respond(400); return true }
            connection.respond(204)
            return true
        case ("GET", "nav"), ("POST", "nav"):
            guard device(for: request) != nil else { connection.respond(401); return true }
            guard let navigator = carNavigator else { connection.respond(404); return true }
            navigation(request.method, rest, body: request.body, navigator: navigator, on: connection)
            return true
        case ("GET", "art"), ("GET", "palette"), ("GET", "lyrics"), ("GET", "levels"), ("GET", "browse"):
            break
        default:
            return false
        }
        guard device(for: request) != nil else { connection.respond(401); return true }
        guard let provider = carProvider else { connection.respond(404); return true }
        // Answered when it is ready: the connection stays open after this returns.
        Task { @MainActor in
            switch route {
            case "art":
                guard rest.count == 2, let size = Int(rest[1]), (16...600).contains(size),
                      let pixels = await provider.art(coverArt: rest[0], size: size)
                else { return connection.respond(404) }
                connection.respond(200, body: pixels, contentType: "application/x-rgb24",
                                   headers: ["X-Width": "\(size)", "X-Height": "\(size)"])
            case "palette":
                guard rest.count == 1, let palette = await provider.palette(coverArt: rest[0]) else { return connection.respond(404) }
                connection.respond(200, json: encode(palette))
            case "lyrics":
                guard rest.count == 1, let lyrics = await provider.lyrics(songID: rest[0]) else { return connection.respond(404) }
                connection.respond(200, json: encode(lyrics))
            case "levels":
                guard rest.count == 1, let levels = await provider.levels(songID: rest[0]) else { return connection.respond(404) }
                connection.respond(200, json: encode(RemoteCarLevels(levels: levels)))
            default:
                guard let page = await provider.browse(path: rest.joined(separator: "/")) else { return connection.respond(404) }
                connection.respond(200, json: encode(page))
            }
        }
        return true
    }

    /// `GET /v1/nav/places`, `POST /v1/nav/start/<id>`, `POST /v1/nav/reroute`,
    /// `POST /v1/nav/stop`. Routes themselves go out as `route` events (`publishRoute`).
    func navigation(_ method: String, _ rest: [String], body: Data, navigator: any RemoteCarNavigator,
                            on connection: HTTPConnection) {
        switch (method, rest.first ?? "") {
        case ("GET", "places"):
            connection.respond(200, json: encode(navigator.places()))
        case ("POST", "start"):
            guard rest.count == 2 else { return connection.respond(400) }
            let id = rest[1]
            Task { @MainActor in
                connection.respond(await navigator.navigate(toPlace: id) ? 204 : 404)
            }
        case ("POST", "reroute"):
            guard let from = try? JSONDecoder().decode(RemoteCarReroute.self, from: body) else { return connection.respond(400) }
            connection.respond(202)
            Task { @MainActor in await navigator.reroute(from: from) }
        case ("POST", "stop"):
            navigator.stop()
            connection.respond(204)
        default:
            connection.respond(404)
        }
    }

    /// Tells the car about a new route, or that there is none (an empty object).
    func publishRoute(_ route: RemoteCarRoute?) {
        let text = route.map { json($0) } ?? "{}"
        broadcast(EventStream.frame("route", text))
    }

    /// A car following the spectrum: `spectrum` events, each with the song position of its
    /// samples, and with what is heard when, so the car's timing never drifts from the
    /// music's. Fed only while one listens; a ping when there is nothing new, so a paused
    /// song doesn't read as a dropped connection.
    func followSpectrum(on connection: HTTPConnection) {
        let key = ObjectIdentifier(connection)
        connection.onClose = {
            Task { @MainActor in RemoteControlServer.shared.dropSpectrum(key) }
        }
        spectrumStreams[key] = connection
        connection.startEvents()
        guard spectrumFeed == nil else { return }
        spectrumFeed = Task { @MainActor [weak self] in
            var last = -1.0
            var quietSince = Date.now
            while !Task.isCancelled {
                try? await Task.sleep(for: RemoteCarSpectrum.interval)
                guard let self, !self.spectrumStreams.isEmpty else { return }
                var event: String?
                if let frame = self.carProvider?.spectrum(), frame.mediaTime != last, let player = self.app?.player {
                    last = frame.mediaTime
                    let latency = self.carProvider?.outputLatency ?? 0
                    let rate = player.isPlaying && !player.isBuffering ? Double(player.speed) : 0
                    event = RemoteCarSpectrum.event(
                        mediaTime: frame.mediaTime, bands: frame.bands,
                        heard: max(0, player.elapsedNow - latency), at: ProcessInfo.processInfo.systemUptime, rate: rate
                    )
                    quietSince = .now
                } else if Date.now.timeIntervalSince(quietSince) > 5 {
                    event = EventStream.ping
                    quietSince = .now
                }
                guard let event else { continue }
                for connection in self.spectrumStreams.values { connection.send(event) }
            }
        }
    }

    func dropSpectrum(_ key: ObjectIdentifier) {
        spectrumStreams[key] = nil
        guard spectrumStreams.isEmpty else { return }
        spectrumFeed?.cancel()
        spectrumFeed = nil
    }
}
