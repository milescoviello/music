import Foundation

extension RemoteControlServer {
    func followSound(on connection: HTTPConnection) {
        let key = ObjectIdentifier(connection)
        connection.onClose = {
            Task { @MainActor in RemoteControlServer.shared.soundStreams[key] = nil }
        }
        soundStreams[key] = connection
        connection.startEvents()
        guard soundFeed == nil else { return }
        soundFeed = Task { @MainActor [weak self] in
            await self?.feedSound()
            self?.soundFeed = nil
        }
    }

    private func feedSound() async {
        var saidAt = Date.now
        while !soundStreams.isEmpty, !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(33))
            let playsHere = app.map { $0.player.isPlaying && $0.player.remote == nil } ?? false
            var event = playsHere ? soundFrame().map { EventStream.frame("sound", $0) } : nil
            if event == nil, Date.now.timeIntervalSince(saidAt) > 5 { event = EventStream.ping }
            guard let event else { continue }
            saidAt = .now
            for connection in soundStreams.values { connection.send(event) }
        }
    }
}
