import Foundation

/// Settings for the terminal: every switch and choice of the window's Settings pages, each
/// with a key (`mcli set KEY VALUE`), reading and writing the same stores; and the pages
/// that are actions more than settings: the server, Edit Home, Remote Control, the server's
/// music API keys, Diagnostics, Updates, signing in and out.
@MainActor
enum LocalSettingsPages {
    /// One setting: where it is shown, what it is, how it is read and written.
    struct Setting {
        var page: String
        var group: String
        var title: String
        var key: String
        var type: String
        var choices: () -> [LocalChoice] = { [] }
        var range: (min: Double, max: Double, step: Double)?
        var subtitle: String?
        var read: () -> JSON
        var write: (JSON) -> Bool
    }

    static func choice<T: Equatable>(_ options: [T], labels: @escaping (T) -> String, value: @escaping () -> T, set: @escaping (T) -> Void)
        -> (choices: () -> [LocalChoice], read: () -> JSON, write: (JSON) -> Bool) {
        (
            { options.enumerated().map { LocalChoice(label: labels($1), value: .of($0)) } },
            { .of(options.firstIndex(of: value()) ?? 0) },
            { json in
                guard let index = json.int, options.indices.contains(index) else { return false }
                set(options[index])
                return true
            }
        )
    }

    static func settings(_ app: AppState) -> [Setting] {
        let audio = app.audio
        let autoplay = app.autoplay
        let skips = app.skips
        let streaming = app.streaming
        let player = app.playerSettings
        let sync = app.playlistSync
        var all: [Setting] = []
        func toggle(_ page: String, _ group: String, _ title: String, _ key: String, subtitle: String? = nil,
                    _ get: @escaping () -> Bool, _ set: @escaping (Bool) -> Void) {
            all.append(Setting(page: page, group: group, title: title, key: key, type: "toggle", subtitle: subtitle,
                               read: { .bool(get()) }, write: { json in
                                   guard let on = json.bool else { return false }
                                   set(on)
                                   return true
                               }))
        }
        func pick<T: Equatable>(_ page: String, _ group: String, _ title: String, _ key: String, _ options: [T],
                                labels: @escaping (T) -> String, _ get: @escaping () -> T, _ set: @escaping (T) -> Void) {
            let made = choice(options, labels: labels, value: get, set: set)
            all.append(Setting(page: page, group: group, title: title, key: key, type: "choice", choices: made.choices,
                               read: made.read, write: made.write))
        }

        // Playback
        toggle("playback", "Loudness Leveling", "Loudness Leveling", "audio.leveling", { audio.loudnessLeveling }) { audio.loudnessLeveling = $0 }
        pick("playback", "Loudness Leveling", "Preamp", "audio.preamp", LoudnessLeveling.preampOptions, labels: { value in
            let text = value > 0 ? "+\(Int(value)) dB" : "\(Int(value)) dB"
            return value == LoudnessLeveling.defaultPreamp ? "\(text) (Default)" : text
        }, { audio.preamp }) { audio.preamp = $0 }
        toggle("playback", "Loudness Leveling", "Limiter", "audio.limiter", { audio.limiter }) { audio.limiter = $0 }
        toggle("playback", "Crossfades", "Sweet Fades", "audio.sweetFades", { audio.sweetFades }) { audio.sweetFades = $0 }
        toggle("playback", "Crossfades", "Beat-Matched Fades", "audio.beatFades", { audio.beatMatchedFades }) { audio.beatMatchedFades = $0 }
        toggle("playback", "Autoplay", "Autoplay", "autoplay.enabled",
               subtitle: "When the queue is about to run out, keep going with whatever is chosen at the bottom of Up Next.",
               { autoplay.isEnabled }) { autoplay.isEnabled = $0 }
        pick("playback", "Autoplay", "Album Direction", "autoplay.direction", [false, true], labels: { $0 ? "Previous Album" : "Next Album" },
             { autoplay.albumDirection == .previousAlbum }) { autoplay.albumDirection = $0 ? .previousAlbum : .nextAlbum }
        toggle("playback", "Skips", "Skips Shape What Plays", "skips.shape",
               subtitle: "A song skipped early by hand plays less in the mixes, radio, Autoplay and shuffle.",
               { skips.shapesWhatPlays }) { skips.shapesWhatPlays = $0 }
        toggle("playback", "Lyrics", "Romanize", "lyrics.romanize", { player.romanizesLyrics }) { player.romanizesLyrics = $0 }
        toggle("playback", "Lyrics", "Translate to English", "lyrics.translate", { player.translatesLyrics }) { player.translatesLyrics = $0 }

        // Equalizer
        toggle("equalizer", "Equalizer", "Equalizer", "eq.enabled", { audio.equalizer }) { audio.equalizer = $0 }
        all.append(Setting(page: "equalizer", group: "Equalizer", title: "Preset", key: "eq.preset", type: "choice",
                           choices: { audio.allPresets.map { LocalChoice(label: $0.name, value: .string($0.name)) } },
                           read: { .string(audio.presetName) }, write: { json in
                               guard let name = json.string, let preset = audio.allPresets.first(where: { $0.name == name }) else { return false }
                               audio.apply(preset)
                               return true
                           }))
        all.append(Setting(page: "equalizer", group: "Equalizer", title: "Preamp", key: "eq.preamp", type: "number", range: (-12, 6, 0.5),
                           read: { .number(Double(audio.equalizerPreamp)) }, write: { json in
                               guard let value = json.double, (-12...6).contains(value) else { return false }
                               audio.equalizerPreamp = Float(value)
                               return true
                           }))
        for band in 0..<Equalizer.bandCount {
            let range = Equalizer.gainRange
            all.append(Setting(page: "equalizer", group: "Bands", title: Equalizer.labels[band], key: "eq.band.\(band)", type: "number",
                               range: (Double(range.lowerBound), Double(range.upperBound), 0.5),
                               read: { .number(Double(audio.bands[band])) }, write: { json in
                                   guard let value = json.double, range.contains(Float(value)) else { return false }
                                   audio.setGain(Float((value * 2).rounded() / 2), forBand: band)
                                   return true
                               }))
        }

        // Streaming and caching
        pick("streaming", "Quality", "Unmetered Streaming", "stream.unmetered", StreamQuality.wifiOptions, labels: { $0.label },
             { streaming.policy.wifiQuality }) { streaming.policy.wifiQuality = $0 }
        pick("streaming", "Quality", "Metered Streaming", "stream.metered", StreamQuality.cellularOptions, labels: { $0.label },
             { streaming.policy.cellularQuality }) { streaming.policy.cellularQuality = $0 }
        pick("streaming", "Music Videos", "Video Quality", "video.quality", VideoQuality.allCases, labels: { $0.label },
             { app.video.quality }) { app.video.quality = $0 }
        let ahead = StreamingPolicy.cacheAheadOptions
        func aheadLabel(_ count: Int) -> String { count == 0 ? "Off" : count == 1 ? "Next Track" : "Next \(count) Tracks" }
        pick("streaming", "Caching", "Unmetered Caching", "cache.unmetered", ahead, labels: aheadLabel,
             { streaming.policy.wifiCacheAhead }) { streaming.policy.wifiCacheAhead = $0 }
        pick("streaming", "Caching", "Metered Caching", "cache.metered", ahead, labels: aheadLabel,
             { streaming.policy.cellularCacheAhead }) { streaming.policy.cellularCacheAhead = $0 }
        pick("streaming", "Caching", "Cache Size", "cache.size", StreamingPolicy.cacheSizeOptions, labels: { Int64($0 * 1_024 * 1_024).asFileSize },
             { streaming.policy.cacheMegabytes }) { streaming.policy.cacheMegabytes = $0 }
        pick("streaming", "Downloads", "Prefer Downloaded Media", "downloads.prefer", PreferDownloads.allCases, labels: { $0.label },
             { streaming.policy.preferDownloads }) { streaming.policy.preferDownloads = $0 }
        pick("streaming", "Most Played", "Keep Downloaded", "mostPlayed.keep", MostPlayedDownloads.choices, labels: { $0 == 0 ? "Off" : "Top \($0)" },
             { app.mostPlayed.count }) { app.mostPlayed.count = $0 }

        // Offline
        toggle("offline", "Automatic Downloads", "Keep Playlists Offline", "sync.enabled", { sync.isEnabled }) { on in
            sync.isEnabled = on
            if on { Task { await sync.sync() } }
        }
        toggle("offline", "Automatic Downloads", "Unmetered Only", "sync.unmeteredOnly", { sync.isWiFiOnly }) { sync.isWiFiOnly = $0 }
        toggle("offline", "Automatic Downloads", "Keep Favourites Offline", "sync.favourites", { sync.includesFavourites }) { on in
            sync.includesFavourites = on
            if on { Task { await sync.sync() } } else { sync.stopUnchosen() }
        }
        for playlist in app.playlistStore.playlists where playlist.readonly != true {
            toggle("offline", "Playlists", playlist.name, "sync.playlist.\(playlist.id)",
                   subtitle: playlist.songCount.map { "\($0) songs" }, { sync.isIncluded(playlist) }) { sync.setIncluded($0, for: playlist) }
        }

        // Experience
        toggle("experience", "Player", "Keep Screen On", "screen.awake", { app.screenAwake.isEnabled }) { app.screenAwake.isEnabled = $0 }
        toggle("experience", "Player", "Show Full Player", "player.opensFull", { player.opensPlayerOnPlay }) { player.opensPlayerOnPlay = $0 }
        pick("experience", "Player", "Seekbar Style", "player.seekbar", PlayerSettings.SeekbarStyle.allCases, labels: { $0.title },
             { player.seekbarStyle }) { player.seekbarStyle = $0 }
        pick("experience", "Player", "Background", "player.background", PlayerSettings.Background.allCases, labels: { $0.title },
             { player.background }) { player.background = $0 }
        pick("experience", "Player", "Shuffle", "player.shuffle", PlayerSettings.ShuffleStyle.allCases, labels: { $0.title },
             { player.shuffleStyle }) { player.shuffleStyle = $0 }
        toggle("experience", "Quick Skip", "Music Quick Skip", "skip.buttons", { player.showsSkipButtons }) { player.showsSkipButtons = $0 }
        pick("experience", "Quick Skip", "Skip Backwards", "skip.back", PlayerSettings.skipOptions, labels: { "\($0) sec" },
             { player.skipBackSeconds }) { player.skipBackSeconds = $0 }
        pick("experience", "Quick Skip", "Skip Forwards", "skip.forward", PlayerSettings.skipOptions, labels: { "\($0) sec" },
             { player.skipForwardSeconds }) { player.skipForwardSeconds = $0 }

        // Remote control
        let remote = RemoteControlServer.shared
        toggle("remote", "Remote Control", "Allow Control from Other Devices", "remote.enabled", { remote.isEnabled }) { remote.isEnabled = $0 }
        all.append(Setting(page: "remote", group: "Remote Control", title: "Name", key: "remote.name", type: "text",
                           read: { .string(remote.name) }, write: { json in
                               guard let text = json.string?.trimmingCharacters(in: .whitespaces), !text.isEmpty else { return false }
                               remote.name = String(text.prefix(60))
                               return true
                           }))
        return all
    }

    static let pages: [(key: String, title: String)] = [
        ("playback", "Playback"), ("equalizer", "Equalizer"), ("streaming", "Streaming & Caching"), ("offline", "Offline & Library"),
        ("experience", "Experience"), ("home", "Home Screen"), ("sonic", "Sonic Analysis"), ("remote", "Devices & Remote Control"),
        ("api", "Server API"), ("diagnostics", "Diagnostics"),
    ]

    static func rows(_ settings: [Setting]) -> [LocalSection] {
        var sections: [LocalSection] = []
        for setting in settings {
            let row = LocalRow(title: setting.title, subtitle: setting.subtitle,
                               setting: LocalSetting(type: setting.type, key: setting.key, value: setting.read(),
                                                     choices: setting.type == "choice" ? setting.choices() : nil,
                                                     min: setting.range?.min, max: setting.range?.max, step: setting.range?.step))
            if sections.last?.title == setting.group {
                sections[sections.count - 1].rows.append(row)
            } else {
                sections.append(LocalSection(title: setting.group, style: .form, rows: [row]))
            }
        }
        return sections
    }

    static func page(_ route: Route, app: AppState) async -> LocalPage? {
        switch route.head {
        case "settings": break
        case "signin": return signIn(app)
        default: return nil
        }
        let which = route.part(1) ?? ""
        switch which {
        case "": return root(app)
        case "home": return homeLayout()
        case "sonic": return await sonic(app)
        case "remote":
            var page = LocalPage(route: "settings/remote", title: "Devices & Remote Control")
            page.sections = rows(settings(app).filter { $0.page == "remote" })
            let remote = RemoteControlServer.shared
            let addresses = HTTPServer.localAddresses()
            page.sections.append(LocalSection(style: .facts, rows: [
                LocalRow(title: "Address", detail: remote.port.map { port in addresses.isEmpty ? "Port \(port)" : addresses.map { "\($0):\(port)" }.joined(separator: ", ") }
                    ?? (remote.isEnabled ? "Not listening" : "Off")),
                LocalRow(title: "Connected Now", detail: "\(remote.listenerCount)"),
                LocalRow(title: "Home Server", detail: ServerLink.shared.status == .linked ? "Linked" : "Not linked"),
            ]))
            page.sections.append(LocalSection(title: "Paired Devices", rows: remote.devices.map { device in
                LocalRow(title: device.name, subtitle: "Paired \(device.pairedAt.formatted(date: .abbreviated, time: .omitted))",
                         do: LocalAction("Forget", "forgetPaired", ["device": .string(device.id.uuidString)], ask: "confirm",
                                         prompt: "Forget \(device.name)?", destructive: true))
            }, footer: remote.devices.isEmpty ? "No other devices yet. Your own devices need no pairing." : nil))
            return page
        case "api": return await serverAPI(app)
        case "diagnostics": return await diagnostics(app)
        default:
            let title = pages.first { $0.key == which }?.title ?? "Settings"
            var page = LocalPage(route: route.text, title: title)
            page.sections = rows(settings(app).filter { $0.page == which })
            switch which {
            case "equalizer":
                page.actions = [
                    LocalAction("Flat", "eqFlat"),
                    LocalAction("Save Preset", "eqSave", ask: "text", prompt: "Name"),
                    LocalAction("Import an EQ", "eqImport", ask: "path", prompt: "An EQ file (AutoEQ's FixedBandEQ)"),
                    LocalAction("Export the EQ", "eqExport", ["text": .string("~/\(app.audio.presetName) FixedBandEQ.txt")], ask: "path", prompt: "Save the curve to"),
                ] + app.audio.customPresets.map { preset in
                    LocalAction("Delete \(preset.name)", "eqDelete", ["name": .string(preset.name)], ask: "confirm", prompt: "Delete \(preset.name)?", destructive: true)
                }
            case "streaming":
                page.sections.append(LocalSection(style: .facts, rows: [
                    LocalRow(title: "In Use", detail: app.streamCache.totalBytes.asFileSize),
                    LocalRow(title: "On This Computer", detail: "\(app.mostPlayed.downloadedCount) of \(app.mostPlayed.wanted.count) · \(app.mostPlayed.downloadedBytes.asFileSize)"),
                ]))
                page.actions = [LocalAction("Delete Caches", "deleteCaches", ask: "confirm",
                                            prompt: "Delete \(app.streamCache.totalBytes.asFileSize) of cached tracks? Downloads are not affected.", destructive: true)]
            case "offline":
                page.actions = [LocalAction("Sync Now", "syncPlaylists"), LocalAction("Rescan Library", "rescanLibrary")]
                if let summary = app.playlistSync.lastSummary { page.banner = summary }
            default: break
            }
            return page
        }
    }

    static func root(_ app: AppState) -> LocalPage {
        var page = LocalPage(route: "settings", title: "Settings")
        if let credentials = app.credentials {
            page.sections.append(LocalSection(title: "Server", style: .facts, rows: [
                LocalRow(title: "Address", detail: credentials.baseURL.absoluteString),
                LocalRow(title: "User", detail: credentials.username),
                LocalRow(title: "Status", detail: app.isServerUnreachable ? "Not answering" : "Connected"),
            ] + (app.waitingToSyncText.map { [LocalRow(title: "Waiting to sync", detail: $0)] } ?? [])))
            page.actions = [
                LocalAction("Test Connection", "testConnection"),
                LocalAction("Sync Now", "flushOutbox"),
            ] + LocalPages.scopeActions(app) + [
                LocalAction("Check for Updates", "checkUpdates"),
                LocalAction("Sign Out", "signOut", ask: "confirm", prompt: "Sign out? Downloads stay on this computer and play again when you sign back in.",
                            destructive: true),
            ]
        } else {
            page.actions = [LocalAction("Sign In", "open", ["route": "signin"])]
        }
        page.sections.append(LocalSection(rows: pages.map { LocalRow(title: $0.title, open: "settings/\($0.key)") }))
        let updater = Updater.shared
        page.sections.append(LocalSection(title: "About", style: .facts, rows: [
            LocalRow(title: "Version", detail: SettingsPages.version),
            LocalRow(title: "This Build", detail: updateText(updater.state)),
        ]))
        return page
    }

    static func updateText(_ state: Updater.State) -> String {
        switch state {
        case .idle: return "Not checked"
        case .checking: return "Checking…"
        case .upToDate: return "Up to date"
        case .available: return "An update is available"
        case .updating: return "Downloading and installing…"
        case .updated: return "Installed. Reopen Music to use it."
        case let .failed(why): return why
        }
    }

    static func homeLayout() -> LocalPage {
        let layout = LocalPages.layout
        var page = LocalPage(route: "settings/home", title: "Edit Home")
        page.sections = [LocalSection(style: .form, rows: layout.order.enumerated().map { index, hub in
            LocalRow(title: hub.title, setting: LocalSetting(type: "toggle", key: "home.\(hub.rawValue)", value: .bool(layout.isVisible(hub))))
        }, footer: "Shelves with nothing to show stay out of the way on their own.")]
        page.actions = layout.order.enumerated().flatMap { index, hub -> [LocalAction] in
            var moves: [LocalAction] = []
            if index > 0 { moves.append(LocalAction("Move \(hub.title) Up", "homeMove", ["hub": .string(hub.rawValue), "by": -1])) }
            if index + 1 < layout.order.count { moves.append(LocalAction("Move \(hub.title) Down", "homeMove", ["hub": .string(hub.rawValue), "by": 1])) }
            return moves
        } + [LocalAction("Reset to Default", "homeReset", ask: "confirm", prompt: "Back to the shelves Home starts with?", destructive: true)]
        return page
    }

    static func sonic(_ app: AppState) async -> LocalPage {
        let sonic = app.sonic
        await sonic.refreshStatus(force: false)
        var page = LocalPage(route: "settings/sonic", title: "Sonic Analysis")
        var rows: [LocalRow] = []
        if let current = sonic.status {
            rows.append(LocalRow(title: "Analysed", detail: "\(current.analysed) of \(current.tracks)",
                                 value: Double(current.analysed) / Double(max(current.tracks, 1))))
            rows.append(LocalRow(title: "Now", detail: current.analysing ? "Analysing new music" : "Up to date"))
            rows.append(LocalRow(title: "Model", detail: current.model))
        } else {
            rows.append(LocalRow(title: "Status", detail: sonic.lastError ?? "Not connected"))
        }
        page.sections.append(LocalSection(title: "Status", style: .facts, rows: rows))
        page.sections.append(LocalSection(title: "Service", style: .form, rows: [
            LocalRow(title: "Address", setting: LocalSetting(type: "text", key: "sonic.address", value: .string(sonic.configuration.baseURL.absoluteString))),
            LocalRow(title: "Token (optional)", setting: LocalSetting(type: "secret", key: "sonic.token", value: .string(sonic.configuration.token == nil ? "" : "••••"))),
        ]))
        page.actions = [LocalAction("Check Now", "sonicCheck")]
        return page
    }

    static func serverAPI(_ app: AppState) async -> LocalPage {
        var page = LocalPage(route: "settings/api", title: "Server API")
        let link = ServerLink.shared
        page.sections.append(LocalSection(style: .facts, rows: [
            LocalRow(title: "Server", detail: link.status == .linked ? (link.isAdmin ? "Linked" : "Linked, can't make keys") : "Not linked"),
        ], footer: "The server is an MCP server at /mcp. Make a key named for it, then: claude mcp add --transport http music <server>/mcp --header \"Authorization: Bearer <key>\"."))
        if let keys = try? await link.keys() {
            page.sections.append(LocalSection(title: "Keys", rows: keys.map { key in
                LocalRow(title: key.name, subtitle: key.scopes.joined(separator: ", "),
                         detail: key.lastUsed.map { "Used \(Date(timeIntervalSince1970: $0).formatted(date: .abbreviated, time: .omitted))" } ?? "Not used",
                         do: key.device == RemoteControlServer.shared.serverID ? nil
                            : LocalAction("Revoke", "revokeKey", ["id": .string(key.id)], ask: "confirm",
                                          prompt: "Revoke \(key.name)? Anything using it stops working.", destructive: true))
            }, footer: keys.isEmpty ? "No keys yet" : nil))
        }
        if link.isAdmin {
            page.actions = [LocalAction("Make a Key", "makeKey", ask: "text",
                                        prompt: "Name, then its powers: read library play grab admin (e.g. \"laptop scripts read play\")")]
        }
        return page
    }

    static func diagnostics(_ app: AppState) async -> LocalPage {
        var page = LocalPage(route: "settings/diagnostics", title: "Diagnostics")
        let pending = await app.outbox.summary()
        let lines = await Diagnostics.shared.recent()
        page.actions = [
            LocalAction("Send Logs", "sendLogs", ask: "text", prompt: "What went wrong? (optional)"),
            LocalAction("Sync Now", "flushOutbox"),
            LocalAction("Rebuild Daily Mixes", "rebuildMixes"),
            LocalAction("Clear Log", "clearLog", ask: "confirm", prompt: "Clear the log?", destructive: true),
        ]
        page.sections.append(LocalSection(title: "Pending", style: .facts, rows: pending.isEmpty ? [LocalRow(title: "Nothing waiting")]
            : pending.sorted { $0.key.rawValue < $1.key.rawValue }.map { LocalRow(title: $0.key.rawValue.capitalized, detail: "\($0.value)") }))
        page.sections.append(LocalSection(title: "Sync", style: .facts, rows: [
            LocalRow(title: "Queue Uploaded", detail: app.queueSync.lastPushedAt?.formatted(date: .omitted, time: .shortened) ?? "Not yet"),
            LocalRow(title: "Downloads", detail: "\(app.downloads.catalog.entries.count)"),
            LocalRow(title: "Daily Mixes", detail: "\(app.mixes.mixes.count) built"),
        ]))
        page.sections.append(LocalSection(title: "Log", rows: lines.reversed().prefix(300).map { line in
            LocalRow(title: line.message, subtitle: line.area, detail: line.at.formatted(date: .omitted, time: .standard))
        }, footer: lines.isEmpty ? "Nothing logged yet." : "Newest first."))
        return page
    }

    static func signIn(_ app: AppState) -> LocalPage {
        var page = LocalPage(route: "signin", title: "Sign In")
        page.sections = [LocalSection(style: .text, text: "Sign in to your Navidrome server: its address (host and port; http:// is assumed unless you type https://), your user name and password.")]
        page.actions = [LocalAction("Sign In", "signIn", ask: "text", prompt: "address user password")]
        if let credentials = app.credentials { page.banner = "Signed in to \(credentials.baseURL.absoluteString) as \(credentials.username)" }
        return page
    }

    // MARK: - Actions

    static func perform(_ name: String, _ ask: JSON, app: AppState) async -> LocalDone? {
        switch name {
        case "set":
            guard let key = ask["key"]?.string else { return .failed("Which setting?") }
            let value = ask["value"] ?? ask["text"] ?? .null
            if key.hasPrefix("home.") {
                guard let hub = HomeHub(rawValue: String(key.dropFirst(5))), let on = value.bool else { return .failed("No such shelf") }
                var layout = LocalPages.layout
                layout.setVisible(on, hub)
                UserDefaults.standard.set(layout.encoded, forKey: LocalPages.layoutKey)
                HomePage.resetLayoutVersion()
                return .said("\(hub.title): \(on ? "shown" : "hidden")")
            }
            if key == "sonic.address" || key == "sonic.token" {
                let sonic = app.sonic
                var url = sonic.configuration.baseURL
                var token = sonic.configuration.token
                if key == "sonic.address" {
                    guard let text = value.string, let made = URL(string: text.contains("://") ? text : "http://\(text)") else { return .failed("That address is not valid.") }
                    url = made
                } else {
                    token = value.string?.isEmpty == false ? value.string : nil
                }
                sonic.configuration = SonicClient.Configuration(baseURL: url, token: token)
                await sonic.refreshStatus(force: true)
                return .said("Saved")
            }
            guard let setting = settings(app).first(where: { $0.key == key }) else { return .failed("No setting called \(key)") }
            var given = value
            if setting.type == "choice", let text = value.string, value.int == nil || setting.key == "eq.preset" {
                // A choice by its label, or its index.
                if let found = setting.choices().first(where: { $0.label.lowercased() == text.lowercased() }) { given = found.value }
            }
            guard setting.write(given) else { return .failed("\(setting.title) can't be \(value.string ?? "that")") }
            return .said("\(setting.title): \(label(setting))")
        case "homeMove":
            guard let raw = ask["hub"]?.string, let hub = HomeHub(rawValue: raw), let by = ask["by"]?.int else { return .failed("No such shelf") }
            var layout = LocalPages.layout
            guard let index = layout.order.firstIndex(of: hub) else { return .failed("No such shelf") }
            let target = index + by
            guard layout.order.indices.contains(target) else { return .done }
            layout.move(fromOffsets: IndexSet(integer: index), toOffset: by > 0 ? target + 1 : target)
            UserDefaults.standard.set(layout.encoded, forKey: LocalPages.layoutKey)
            HomePage.resetLayoutVersion()
            return .done
        case "homeReset":
            HomePage.resetLayout()
            return .said("Home is back to its default shelves")
        case "eqFlat":
            app.audio.apply(.flat)
            return .said("Flat")
        case "eqSave":
            guard let text = ask["text"]?.string, !text.isEmpty else { return .failed("A name, please") }
            app.audio.saveCurrent(as: text)
            return .said("Saved \(text)")
        case "eqDelete":
            guard let name = ask["name"]?.string, let preset = app.audio.customPresets.first(where: { $0.name == name }) else { return .failed("No such preset") }
            app.audio.deleteCustom(preset)
            return .said("Deleted \(name)")
        case "eqImport":
            guard let path = ask["text"]?.string, let data = FileManager.default.contents(atPath: (path as NSString).expandingTildeInPath) else {
                return .failed("Couldn't read that file")
            }
            guard app.audio.importCurve(String(decoding: data, as: UTF8.self), from: "a file") != nil else { return .failed("That isn't an EQ curve") }
            app.audio.saveCurrent(as: EqualizerImport.name(fromFile: (path as NSString).lastPathComponent))
            return .said("Imported")
        case "eqExport":
            guard let path = ask["text"]?.string else { return .failed("Where to?") }
            let url = URL(fileURLWithPath: (path as NSString).expandingTildeInPath)
            do {
                try Data(app.audio.curveText.utf8).write(to: url, options: .atomic)
                return .said("Saved to \(url.path)")
            } catch {
                return .failed("Couldn't write \(url.path)")
            }
        case "deleteCaches":
            app.streamCache.removeAll()
            return .said("Deleted the caches")
        case "syncPlaylists":
            await app.playlistSync.sync()
            return .said(app.playlistSync.lastSummary ?? "Synced")
        case "rescanLibrary":
            let scan = await app.rescanLibrary()
            return .said(scan.map { "Scanning: \($0.count ?? 0) tracks" } ?? "Asked the server to scan")
        case "sonicCheck":
            await app.sonic.refreshStatus(force: true)
            return .said(app.sonic.status.map { "\($0.analysed) of \($0.tracks) analysed" } ?? (app.sonic.lastError ?? "Not connected"))
        case "testConnection":
            do {
                try await app.client.ping()
                return .said("Connected")
            } catch {
                return .failed("Can't reach the server")
            }
        case "flushOutbox":
            await app.flushOutbox()
            return .said(app.waitingToSyncText ?? "Nothing waiting")
        case "checkUpdates":
            let updater = Updater.shared
            if case .available = updater.state { await updater.update() } else { await updater.check() }
            return .said(updateText(updater.state))
        case "signOut":
            await app.signOut()
            return LocalDone(ok: true, message: "Signed out", open: "signin")
        case "signIn":
            let words = (ask["text"]?.string ?? "").split(separator: " ").map(String.init)
            let address = ask["server"]?.string ?? words.first ?? ""
            let user = ask["user"]?.string ?? (words.count > 1 ? words[1] : "")
            let password = ask["password"]?.string ?? (words.count > 2 ? words[2...].joined(separator: " ") : "")
            guard let url = URL(string: address.contains("://") ? address : "http://\(address)"), !user.isEmpty, !password.isEmpty else {
                return .failed("The address, your user name and password")
            }
            do {
                try await app.signIn(baseURL: url, username: user, password: password)
                return LocalDone(ok: true, message: "Signed in", open: "home")
            } catch {
                return .failed("Couldn't sign in: \(error.localizedDescription)")
            }
        case "forgetPaired":
            guard let id = ask["device"]?.string, let device = RemoteControlServer.shared.devices.first(where: { $0.id.uuidString == id }) else {
                return .failed("No such device")
            }
            RemoteControlServer.shared.forget(device)
            return .said("Forgot \(device.name)")
        case "makeKey":
            let words = (ask["text"]?.string ?? "").split(separator: " ").map(String.init)
            let powers = ["read", "library", "play", "grab", "admin"]
            let scopes = words.filter { powers.contains($0) }
            let title = words.filter { !powers.contains($0) }.joined(separator: " ")
            guard !title.isEmpty else { return .failed("Name the key first: what it's for.") }
            do {
                let made = try await ServerLink.shared.makeKey(name: title, scopes: scopes.isEmpty ? ["read"] : scopes)
                return LocalDone(ok: true, message: "Copy it now: it isn't shown again.", value: made.token)
            } catch {
                return .failed(error.localizedDescription)
            }
        case "revokeKey":
            guard let id = ask["id"]?.string else { return .failed("Which key?") }
            do {
                try await ServerLink.shared.revokeKey(id)
                return .said("Revoked")
            } catch {
                return .failed(error.localizedDescription)
            }
        case "sendLogs":
            let report = await app.logReport(version: SettingsPages.logVersion, note: ask["text"]?.string ?? "")
            do {
                _ = try await app.sendOrKeepLogs(report)
                return .said("Sent the logs")
            } catch {
                return .failed("\(LogReport.failure(error)) Kept it to send when the server can be reached.")
            }
        case "rebuildMixes":
            app.mixes.forgetToday()
            await app.mixes.loadAndWait(appState: app, scope: app.scope.mixScope)
            return .said("\(app.mixes.mixes.count) mixes built")
        case "clearLog":
            await Diagnostics.shared.clear()
            return .said("Cleared the log")
        default:
            return nil
        }
    }

    static func label(_ setting: Setting) -> String {
        let value = setting.read()
        if setting.type == "choice" {
            return setting.choices().first { $0.value == value }?.label ?? value.string ?? ""
        }
        if case let .bool(on) = value { return on ? "On" : "Off" }
        return value.string ?? ""
    }
}
