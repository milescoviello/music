import Foundation
import Observation

@MainActor
@Observable
final class AppState {
    enum Phase: Equatable {
        case loading
        case needsSetup
        case ready
    }

    private(set) var phase: Phase = .loading
    private(set) var credentials: SubsonicClient.Credentials? {
        didSet { if credentials != oldValue { player.useCredentials(credentials) } }
    }
    private(set) var signer: SubsonicSigner?
    var isShowingCachedData = false
    /// Over a link that reaches nothing, each screen opened was a spinner for eight seconds and then
    /// the copy it could have shown from the start.
    private(set) var serverSilentSince: Date?
    var isServerSilent: Bool { serverSilentSince != nil }
    private(set) var serverReturns = 0
    var isServerUnreachable: Bool { isServerSilent || reachability.network == .offline }

    func isPlayableHere(_ song: Song) -> Bool {
        downloads.localURL(for: song) != nil || streamCache.anyFile(for: song.id) != nil
    }

    private(set) var waitingToSync: [ServerOutbox.Kind: Int] = [:]
    var waitingToSyncText: String? { ServerOutbox.waitingText(waitingToSync) }

    func refreshWaitingToSync() {
        Task { waitingToSync = await outbox.summary() }
    }

    @ObservationIgnored private var launchWaits = false

    let client = SubsonicClient()
    let artwork = ArtworkStore()
    let scope = LibraryScopeStore()
    let userState = UserStateStore()
    let playlistStore = PlaylistStore()
    let playlistArrangement = PlaylistArrangement()
    let queueSync = QueueSync()
    @ObservationIgnored var handoff: Handoff?
    let playlistSync = PlaylistSync()
    let cache = LibraryCache()
    let playlistArtwork = PlaylistArtwork()
    let history = ListeningHistory()
    let skips = SkipLog()
    let usage = Usage()
    let mostPlayed = MostPlayedDownloads()
    let taste = TasteSync()
    let opinions = OpinionStore()
    let radar = ReleaseRadar()
    let shows = NearbyShows()
    let wordTimings = WordTimingCache()
    let downloadExtras = DownloadExtras()
    let mixes = DailyMixes()
    let recentSearches = RecentSearches()
    let search = SearchService()
    let navigator = Navigator()
    let screenAwake = ScreenAwake()
    let resume = ResumeStore()
    let native = NavidromeClient()
    let downloads = DownloadCenter()
    let downloadFolders = DownloadFolderStore()
    let reachability = Reachability()
    let outbox = ServerOutbox()
    let sleepTimer = SleepTimer()
    let audio = AudioSettings()
    let streaming = StreamingSettings()
    let playerSettings = PlayerSettings()
    let autoplay = AutoplayService()
    let guestDJ = GuestDJService()
    let stations = StationService()
    let libraryIndex = LibraryIndex()
    @ObservationIgnored var libraryFilters: [String: LibraryFilter] = [:]
    let recentPlays = RecentPlaysStore()
    let sonic = SonicService()
    let video = VideoService()
    let grab = GrabService()
    let streamCache = StreamCache()
    let shapes = TrackShapeStore()
    let seekbarLevels = SeekbarLevelsStore()
    let trackAnalyses = TrackAnalysisStore()
    /// Shared PCM ring. One buffer for the whole app, because only one thing can be
    /// visualised at a time and it must survive an output switch.
    let spectrumBuffer = AudioSampleBuffer()
    let player = RustPlaybackController()

    init() {
        // Directories must exist before anything touches disk, and before a
        // background download session can be relaunched into.
        Paths.bootstrap()
        skips.history = history
        userState.configure(client: client, outbox: outbox)
        resume.configure(client: client, outbox: outbox)
        playlistStore.configure(client: client, appState: self)
        queueSync.configure(client: client)
        playlistSync.configure(
            client: client, downloads: downloads, reachability: reachability,
            cache: cache, folders: downloadFolders
        )
        downloads.attach(appState: self)
        mostPlayed.attach(self)
        taste.attach(self)
        opinions.attach(self)
        radar.attach(self)
        shows.attach(self)
        downloadFolders.configure(downloads: downloads, cache: cache)
        autoplay.configure(appState: self)
        guestDJ.configure(appState: self)
        stations.configure(appState: self)
        libraryIndex.configure(appState: self)
        search.configure(appState: self)
        sonic.configure(appState: self)
        video.configure(appState: self)
        grab.configure(appState: self)
        seekbarLevels.measured = { [shapes] in shapes.loadedShape(for: $0)?.levels }
        seekbarLevels.fetch = { [sonic] songID in
            let client = SonicClient(configuration: await sonic.configuration)
            return try await client.levels(songID: songID, points: TrackShape.levelPoints)?.levels
        }
        player.attach(appState: self)

        sleepTimer.onFire = { [weak self] in
            self?.player.fadeOutAndPause()
        }

        audio.onTransitionsChange = { [weak self] in
            self?.player.transitionSettingsChanged()
        }

        streaming.onChange = { [weak self] in
            self?.player.streamingSettingsChanged()
        }
        reachability.onNetworkChange = { [weak self] in
            guard let self else { return }
            let network = reachability.network
            Task { await Diagnostics.shared.record("network", "now \(network)") }
            player.networkChanged()
            if network != .offline, credentials != nil {
                Task {
                    await self.preferSetUpAddress()
                    _ = await self.serverAnswersQuickly()
                }
            }
        }

        reachability.onCameOnline = { [weak self] in
            Task { await self?.flushOutbox() }
        }

        // Intents cannot be injected into, so the running app is published here for
        // them to find. Set last, once everything above is wired.
        MusicIntentBridge.appState = self

        streamCache.onSongCached = { [weak self] song in self?.downloadExtras.keepCached(song) }
        queueSync.isHeld = { [weak self] in self?.isServerSilent ?? false }
        queueSync.isPlaceShared = { ServerLink.shared.status == .linked }

        let client = client
        Task {
            await client.setOnAnswer { [weak self] sent in
                guard let self else { return }
                Task { @MainActor in self.serverAnswered(sentAt: sent) }
            }
            await client.setOnSilence { [weak self] confirmed in
                Task { @MainActor in self?.requestUnanswered(confirmed: confirmed) }
            }
            ServerRoute.shared.onUnanswered { [weak self] in
                Task { @MainActor in self?.requestUnanswered(confirmed: false) }
            }
            await outbox.setOnChange { [weak self] in
                Task { @MainActor in self?.refreshWaitingToSync() }
            }
            self.refreshWaitingToSync()
        }
        downloadExtras.attach(self)

        Task { await restore() }
    }

    /// Restores a saved session on launch. A stored credential is trusted without a
    /// round trip, so the app reaches `.ready` with no network at all -- which is
    /// what lets downloaded music play offline from a cold launch.
    func restore() async {
        guard let saved = Keychain.loadCredentials() else {
            #if targetEnvironment(simulator)
            if await signInFromLaunchEnvironment() { return }
            #endif
            phase = .needsSetup
            return
        }

        credentials = saved
        await client.configure(saved)
        await native.configure(saved)
        signer = await client.makeSigner()
        artwork.configure(signer: signer)
        downloads.resumeWaiting()
        phase = .ready
        async let answers = serverAnswersQuickly()
        Task { await preferSetUpAddress() }
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 20 * 1_000_000_000)
            await self?.mostPlayed.refresh()
        }

        // Before the queue is rebuilt, so the restored track is found in Downloads. A
        // few milliseconds of disk; without it, launch raced the catalog and lost.
        await downloads.catalogLoaded()
        // Before any sync: files a lost catalog left behind come back as downloads.
        await downloads.readoptUntracked()
        await player.restore()
        // A server answering nothing held each of these for a request's whole timeout, one
        // after another. They wait for it instead (`serverAnswered`), and the saved copies
        // show meanwhile.
        guard await answers else {
            launchWaits = true
            return
        }
        await finishLaunch()
    }

    private func finishLaunch() async {
        await sonic.refreshStatus(force: true)
        Task { await grab.refreshAvailability(force: true) }
        await flushOutbox()
        await refreshRequests()

        await resume.refresh()
        handoff?.look()
        await playlistSync.sync()
        await loadServerContext()
    }

    /// One quick question first: every return to the app sent about ten requests that each waited
    /// out eight seconds on a link that reached nothing.
    func cameBack() {
        guard phase == .ready else { return }
        Task {
            await preferSetUpAddress()
            guard await serverAnswersQuickly() else { return }
            catchUp()
        }
    }

    /// Waited for, so iOS keeps the app awake for it.
    func overnightSync() async -> Bool {
        guard credentials != nil else { return false }
        await Diagnostics.shared.record("app", "overnight sync: started")
        guard await serverAnswersQuickly() else {
            await Diagnostics.shared.record("app", "overnight sync: the server isn't answering")
            return false
        }
        await flushOutbox()
        await playlistSync.sync()
        await mostPlayed.refresh()
        downloads.resumeWaiting()
        downloadExtras.sweep(force: true)
        let finished = await downloadExtras.idle()
        await Diagnostics.shared.record("app", "overnight sync: \(finished ? "done" : "stopped before the end")"
            + ", \(downloads.activeCount) downloads still arriving")
        return finished
    }

    func serverAnswersQuickly() async -> Bool {
        do {
            try await client.ping(timeout: 3)
            return true
        } catch {
            guard await tryOtherAddresses() else { return false }
            return (try? await client.ping(timeout: 3)) != nil
        }
    }

    /// Away from home the address set up can reach nothing: on a network that uses the same range
    /// of addresses it answered nothing for 25 minutes.
    @discardableResult
    private func tryOtherAddresses() async -> Bool {
        if let rerouting { return await rerouting.value }
        let client = client
        let task = Task { () -> Bool in
            let route = ServerRoute.shared
            let inUse = route.away ?? route.setUp
            for host in route.hosts where host != inUse {
                guard await client.answers(at: host, timeout: 3) else { continue }
                route.use(host)
                await Diagnostics.shared.record("network", "\(inUse ?? "the server's address") answers nothing; "
                    + "the server answers at \(host), used from now on")
                return true
            }
            return false
        }
        rerouting = task
        let found = await task.value
        rerouting = nil
        return found
    }

    @ObservationIgnored private var rerouting: Task<Bool, Never>?

    private func preferSetUpAddress() async {
        let route = ServerRoute.shared
        guard route.away != nil, let home = route.setUp, await client.answers(at: home, timeout: 2) else { return }
        route.use(nil)
        await Diagnostics.shared.record("network", "the server answers at \(home) again, used from now on")
    }

    private func catchUp() {
        Task { await flushOutbox() }
        Task { await refreshRequests() }
        Task { await sonic.refreshStatus() }
        Task { await grab.refreshAvailability() }
        Task { await playlistSync.sync() }
        downloads.resumeWaiting()
        Task { await mostPlayed.refresh() }
        Task { await playlistStore.refreshIfStale() }
        queueSync.pushNow(queue: player.queue, elapsed: player.elapsed)
        handoff?.look()
    }

    #if targetEnvironment(simulator)
    /// `simctl launch` passes variables prefixed `SIMCTL_CHILD_`, so a fresh simulator signs in
    /// without typing on the setup screen.
    private func signInFromLaunchEnvironment() async -> Bool {
        let environment = ProcessInfo.processInfo.environment
        guard let server = environment["MUSIC_SERVER"], let baseURL = URL(string: server),
              let username = environment["MUSIC_USER"], !username.isEmpty,
              let password = environment["MUSIC_PASSWORD"], !password.isEmpty
        else { return false }
        do {
            try await signIn(baseURL: baseURL, username: username, password: password)
            return true
        } catch {
            return false
        }
    }
    #endif

    /// Verifies credentials against the server before storing them, so a typo
    /// surfaces at the setup screen rather than as an empty library later.
    func signIn(baseURL: URL, username: String, password: String) async throws {
        let candidate = SubsonicClient.Credentials(
            baseURL: baseURL,
            username: username,
            password: password
        )

        await client.configure(candidate)

        do {
            try await client.ping()
        } catch {
            await client.configure(credentials)
            throw error
        }

        Keychain.save(candidate)
        credentials = candidate
        await native.configure(candidate)
        signer = await client.makeSigner()
        artwork.configure(signer: signer)
        downloads.resumeWaiting()
        phase = .ready

        await loadServerContext()
    }

    func signOut() async {
        Keychain.clear()
        credentials = nil
        signer = nil
        await client.configure(nil)
        await native.configure(nil)
        artwork.configure(signer: nil)
        userState.reset()
        playlistStore.reset()
        queueSync.reset()
        phase = .needsSetup
    }

    var radio: RadioBuilder { RadioBuilder(client: client, native: native) }

    func startRadio(named name: String, songs: [Song], shuffled: Bool = false, station: Station? = nil) {
        guard !songs.isEmpty else { return }
        player.play(songs: songs, startingAt: 0, source: name, shuffled: shuffled, station: station)
    }

    func flushOutbox() async {
        guard credentials != nil, !isServerSilent else { return }
        downloadExtras.sweep()
        let hadPlaylistEdits = await outbox.hasPlaylistEdits()
        _ = await outbox.flush(using: client)
        if hadPlaylistEdits {
            await playlistStore.load()
            playlistSync.syncSoon()
        }
        await flushUnsentLogs()
        await taste.sync()
        await opinions.sync()
        // After the sync, which may bring in other devices' plays under old ids too.
        await HistoryRepair.runIfDue(self)
    }

    /// Fetch-with-fallback, used by every library screen. Online the server always wins,
    /// because stars and play counts also change from the desktop client; the cache is
    /// only ever consulted when the alternative is an empty screen.
    func cached<T: Codable & Sendable>(
        _ key: String,
        _ fetch: @escaping @Sendable () async throws -> T
    ) async -> T? {
        if isServerSilent, let saved = await cache.load(T.self, for: key) {
            let cache = cache
            Task.detached(priority: .utility) { _ = await cache.value(for: key, fetch: fetch) }
            isShowingCachedData = true
            cachedDataSince = .now
            return saved
        }
        let (value, isStale) = await cache.value(for: key, fetch: fetch)
        // Only ever raised here, never lowered. Home loads four shelves concurrently, so
        // an assignment here meant the last fetch to finish decided the answer for all of
        // them -- one stale shelf among three fresh ones silently cleared the flag.
        if isStale, value != nil {
            isShowingCachedData = true
            cachedDataSince = .now
        }
        return value
    }

    @ObservationIgnored private var cachedDataSince: Date?

    func serverAnswered(sentAt sent: Date) {
        if let silent = serverSilentSince {
            serverSilentSince = nil
            let quiet = Diagnostics.duration(Date.now.timeIntervalSince(silent))
            Task { await Diagnostics.shared.record("network", "the server answers again, after \(quiet) without") }
            downloadExtras.serverAnswered()
            autoplay.serverChanged()
            serverReturns += 1
            if launchWaits {
                launchWaits = false
                Task { await finishLaunch() }
            } else {
                catchUp()
            }
        }
        guard isShowingCachedData, let since = cachedDataSince, sent > since else { return }
        isShowingCachedData = false
    }

    /// A request went unanswered. Silent only when the quick question goes unanswered too:
    /// one request can hang on its own -- the server stuck reading one song's file -- while
    /// it answers everything else, and taking that for silence flipped the whole app into
    /// its offline ways and back every fifteen seconds.
    private func requestUnanswered(confirmed: Bool) {
        if confirmed { return serverWentSilent() }
        guard !isServerSilent, silenceCheck == nil else { return }
        silenceCheck = Task { [weak self] in
            _ = await self?.serverAnswersQuickly()
            self?.silenceCheck = nil
        }
    }

    @ObservationIgnored private var silenceCheck: Task<Void, Never>?

    private func serverWentSilent() {
        guard serverSilentSince == nil else { return }
        serverSilentSince = .now
        PeerMedia.shared.refresh()
        Task { await Diagnostics.shared.record("network", "the server isn't answering: saved copies first until it does") }
        Task { [weak self] in
            guard let self, await self.tryOtherAddresses() else { return }
            try? await self.client.ping(timeout: 3)
        }
        probeWhileSilent()
        player.serverWentSilent()
        autoplay.serverChanged()
    }

    private func probeWhileSilent() {
        guard silenceProbe == nil else { return }
        silenceProbe = Task { [weak self] in
            var wait: Double = 15
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(wait))
                guard let self, self.isServerSilent else { break }
                try? await self.client.ping()
                wait = min(wait * 2, 60)
            }
            self?.silenceProbe = nil
        }
    }

    @ObservationIgnored private var silenceProbe: Task<Void, Never>?

    func beginLoadPass() {
        isShowingCachedData = false
    }

    /// Returned as saved: Navidrome serves them only once its watcher has scanned the folder again,
    /// a few seconds later.
    func saveLyrics(_ timing: LyricsTiming, from lyrics: StructuredLyrics, songID: String) async throws -> StructuredLyrics {
        let signIn = try sonicSignIn()
        try await SonicClient(configuration: sonic.configuration).saveLyrics(songID: songID, timing: timing, signIn: signIn)
        let saved = timing.saved(from: lyrics)
        await LyricsStore.shared.replace(lyrics, with: saved, for: songID)
        await Diagnostics.shared.record("lyrics", "saved \(timing.lines.count) timed lines into \(songID)")
        return saved
    }

    func saveWords(_ session: WordTimingSession, from lyrics: StructuredLyrics, songID: String) async throws {
        let signIn = try sonicSignIn()
        let lines = session.saved()
        try await SonicClient(configuration: sonic.configuration).saveWords(songID: songID, lines: lines, signIn: signIn)
        let shown = lines.map(\.wordLine)
        await LyricsStore.shared.saveWords(shown, for: songID, in: downloads.isDownloaded(songID) ? .download : .cache)
        wordTimings.replace(songID, with: shown)
        await Diagnostics.shared.record("lyrics", "saved \(session.timedCount) words timed by hand for \(songID)")
        var timing = LyricsTiming(lyrics)
        timing.follow(session.lineStarts())
        guard timing.hasChanges else { return }
        guard timing.canSave else {
            throw LyricsSaveError(message: "The words are saved; the line starts couldn't follow them, as a line has no time.")
        }
        do {
            _ = try await saveLyrics(timing, from: lyrics, songID: songID)
        } catch {
            throw LyricsSaveError(message: "The words are saved; the line starts couldn't follow them: \(error.localizedDescription)")
        }
    }

    func findLyrics(songID: String) async throws -> SonicClient.FoundLyrics {
        let signIn = try sonicSignIn()
        let answer = try await SonicClient(configuration: sonic.configuration).findLyrics(songID: songID, signIn: signIn)
        switch answer {
        case let .found(lyrics):
            if downloads.isDownloaded(songID) { await LyricsStore.shared.save([lyrics], for: songID) }
            await Diagnostics.shared.record("lyrics", "found \(lyrics.lines.count) lines for \(songID) on LRCLIB")
        case .notFound:
            await Diagnostics.shared.record("lyrics", "none on LRCLIB for \(songID)")
        case .instrumental:
            await Diagnostics.shared.record("lyrics", "LRCLIB has \(songID) as instrumental")
        }
        return answer
    }

    private func sonicSignIn() throws -> SonicClient.SignIn {
        guard let credentials else { throw LyricsSaveError(message: "Sign in to the server first.") }
        let salt = SubsonicAuth.makeSalt()
        return SonicClient.SignIn(
            u: credentials.username,
            t: SubsonicAuth.token(password: credentials.password, salt: salt),
            s: salt
        )
    }

    @discardableResult
    func rescanLibrary() async -> ScanStatus? {
        try? await client.startScan()
    }

    func refreshRequests() async {
        guard credentials != nil else { return }
        await grab.refresh()
    }

    private func loadServerContext() async {
        // Cached so the scope switcher still exists after a cold launch with no network;
        // without it the control simply vanishes and the app looks single-library.
        let client = self.client
        if let folders: [MusicFolder] = await cached(CacheKey.musicFolders, {
            try await client.musicFolders()
        }) {
            scope.adopt(folders: folders)
        }
    }
}
