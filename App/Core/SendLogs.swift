import Foundation

extension AppState {
    func logReport(version: String, note: String) async -> LogReport {
        let queue = player.queue
        var playback: [LogReport.Row] = []
        if let song = player.currentSong {
            let artist = song.artist.map { " — \($0)" } ?? ""
            playback.append(.init(label: "Song", value: "\(song.title)\(artist) (\(song.id))"))
            let state = player.isBuffering ? "Buffering" : player.isPlaying ? "Playing" : "Paused"
            playback.append(.init(label: "State", value: "\(state) at \(LogReport.clock(player.elapsed)) of \(LogReport.clock(player.duration))"))
            let order = queue.isShuffled ? "shuffled" : "in order"
            playback.append(.init(label: "Queue", value: "\(queue.position + 1) of \(queue.order.count), \(order), repeat \(queue.repeatMode.rawValue)"))
            if !queue.sourceDescription.isEmpty {
                playback.append(.init(label: "From", value: queue.sourceDescription))
            }
            playback.append(.init(label: "Analysis", value: trackAnalyses.summary(for: song.id)))
            if player.speed != 1 {
                playback.append(.init(label: "Speed", value: "\(player.speed)×"))
            }
        } else {
            playback.append(.init(label: "Song", value: "Nothing playing"))
        }
        if let unreachable = player.unreachableSongID {
            playback.append(.init(label: "Couldn't play", value: unreachable))
        }
        if let trouble = player.playTrouble {
            playback.append(.init(label: "Wouldn't play", value: "\(trouble.songID), \(trouble.step)"))
        }
        if player.remote != nil {
            playback.append(.init(label: "Playing to", value: "Another device"))
        }

        let connection: [LogReport.Row] = [
            .init(label: "Server", value: credentials?.baseURL.host ?? "Not signed in"),
            .init(label: "Reached at", value: ServerRoute.shared.away.map { "\($0), its other address" } ?? "its own address"),
            .init(label: "Network", value: reachability.isOnline ? "Online (\(reachability.network))" : "Offline"),
            .init(label: "Showing cached data", value: isShowingCachedData ? "Yes" : "No"),
            .init(label: "Server answering", value: serverSilentSince.map { "No, since \(Self.logTime($0))" } ?? "Yes"),
            .init(label: "Sonic", value: sonic.status.map { "\($0.analysed) of \($0.tracks) analysed" }
                ?? "Not connected\(sonic.lastError.map { ": \($0)" } ?? "")"),
            .init(label: "Widgets", value: AppGroup.standing),
        ]

        let pending = await outbox.summary()
        var sync: [LogReport.Row] = pending.keys.sorted { $0.rawValue < $1.rawValue }.map {
            .init(label: "Waiting to send (\($0.rawValue))", value: "\(pending[$0] ?? 0)")
        }
        sync.append(.init(label: "Queue uploaded", value: queueSync.lastPushedAt.map(Self.logTime) ?? "Not yet"))
        sync.append(.init(label: "Downloads", value: "\(downloads.catalog.entries.count)"))
        if !downloads.progress.isEmpty {
            sync.append(.init(label: "Downloading", value: "\(downloads.progress.count)"))
        }
        let stalled = downloads.catalog.pending.keys.filter { downloads.progress[$0] == nil }.count
        if stalled > 0 {
            sync.append(.init(label: "Stalled downloads", value: "\(stalled)"))
        }
        // A count alone gave nothing to tell the songs by.
        for (index, line) in (await downloads.waitingSummary()).enumerated() {
            sync.append(.init(label: "Waiting \(index + 1)", value: line))
        }
        sync.append(.init(label: "Daily mixes", value: "\(mixes.mixes.count) built"))

        let policy = streaming.policy
        let on = { (flag: Bool) in flag ? "on" : "off" }
        let settings: [LogReport.Row] = [
            .init(label: "On Wi-Fi", value: "\(policy.wifiQuality), cache ahead \(policy.wifiCacheAhead)"),
            .init(label: "On cellular", value: "\(policy.cellularQuality), cache ahead \(policy.cellularCacheAhead)"),
            .init(label: "Cache size", value: "\(policy.cacheMegabytes) MB"),
            .init(label: "Prefer downloads", value: "\(policy.preferDownloads)"),
            .init(label: "Sweet Fades", value: "\(on(audio.sweetFades)), beat-matched \(on(audio.beatMatchedFades))"),
            .init(label: "Loudness leveling", value: audio.loudnessLeveling
                ? "on, preamp \(gain(audio.preamp)), limiter \(on(audio.limiter))" : "off"),
            .init(label: "Output", value: audio.output?.name ?? "not known yet"),
            .init(label: "Equalizer", value: curve(audio.equalizer, audio.presetName, audio.bands, audio.equalizerPreamp)),
            .init(label: "Sound enhancement", value: audio.enhancement.summary),
            .init(label: "Autoplay", value: on(autoplay.isEnabled)),
            .init(label: "Made for You", value: scope.mixScope.logName),
            .init(label: "Browsing", value: scope.scope.logName),
        ] + audio.profiles.all.filter { $0.name != audio.output?.name }.map { entry in
            .init(label: "EQ for \(entry.name)", value: curve(entry.curve.isOn, entry.curve.presetName, entry.curve.bands, entry.curve.preamp))
        }

        await WidgetRelayListener.take(at: "Send Logs")
        let resources = ResourceUse.rows()
        await Diagnostics.shared.record("resources", ResourceUse.line())

        let since = usage.since.formatted(date: .abbreviated, time: .omitted)
        let used: [LogReport.Row] = usage.ranked.isEmpty
            ? [.init(label: "Nothing yet", value: "counting since \(since)")]
            : usage.ranked.map { .init(label: $0.what, value: "\($0.count)") }

        return LogReport(
            sentAt: .now,
            app: version,
            system: LogReport.currentSystem,
            note: note,
            sections: [
                .init(title: "Playback", rows: playback),
                .init(title: "Connection", rows: connection),
                .init(title: "Sync", rows: sync),
                .init(title: "Settings", rows: settings),
                .init(title: "Resources", rows: resources),
                .init(title: "Used since \(since)", rows: used),
            ],
            log: await Diagnostics.shared.export()
        )
    }

    func sendLogs(_ report: LogReport) async throws -> String {
        try await SonicClient(configuration: sonic.configuration).sendLogs(report.text(), source: LogReport.source)
    }

    private static func logTime(_ date: Date) -> String {
        date.formatted(date: .abbreviated, time: .standard)
    }
}

private func gain(_ decibels: some BinaryFloatingPoint) -> String {
    String(format: "%+.1f dB", Double(decibels))
}

private func curve(_ isOn: Bool, _ preset: String, _ bands: [Float], _ preamp: Float) -> String {
    guard isOn else { return "off" }
    let shape = bands.map { String(format: "%g", $0) }.joined(separator: " ")
    return "on, \(preset) [\(shape)], preamp \(gain(preamp))"
}
