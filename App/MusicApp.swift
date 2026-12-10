import SwiftUI
import UIKit

@main
struct MusicApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @Environment(\.scenePhase) private var scenePhase

    @State private var appState: AppState
    @State private var remotePlayers: RemotePlayers

    init() {
        let appState = AppState()
        _appState = State(initialValue: appState)
        // Where every stretch of the log starts: which build, on what.
        let launched = "launched \(SettingsView.version) on \(LogReport.currentSystem)"
        let signed = "signed: \(SigningInfo.summary)"
        Task {
            await Diagnostics.shared.record("app", launched)
            await Diagnostics.shared.record("app", signed)
        }
        _remotePlayers = State(initialValue: RemotePlayers(appState: appState, browser: NetworkRemoteBrowser()))
        // The desktop can play to the phone too, when it is allowed in Settings.
        RemoteControlServer.shared.start(app: appState, advertiser: BonjourAdvertiser())
        // And a car: what only this app can serve it, covers to the spectrum (`CarProvider`).
        RemoteControlServer.shared.carProvider = CarProvider(app: appState)
        RemoteControlServer.shared.carNavigator = CarNavigation.shared
        // Each album, playlist or artist put on, told to Siri so it learns to send a plain
        // "play ..." here.
        RustPlaybackController.onOrigin = SiriPlayMedia.donate
        // The widgets' buttons, run here (`WidgetControl`).
        WidgetControl.handler = { action in
            guard let appState = await MusicIntentBridge.state() else {
                await Diagnostics.shared.record("widget", "\(action.written): the app was not ready")
                return
            }
            switch action {
            case .toggle: appState.player.togglePlayPause()
            case .next: appState.player.next()
            case .previous: appState.player.previous()
            case let .mix(number): _ = await appState.quickPlay(.madeForYou, mix: number)
            case let .playlist(id):
                await appState.playlistStore.loadIfNeeded()
                guard let target = appState.playlistStore.playlists.first(where: { $0.id == id }) else {
                    await Diagnostics.shared.record("widget", "\(action.written): no such playlist")
                    return
                }
                _ = await appState.play(target, shuffled: false)
            }
            let now = appState.player.isPlaying ? "playing" : "paused"
            await Diagnostics.shared.record("widget", "\(action.written) done, now \(now): \(appState.player.currentSong?.title ?? "nothing")")
        }
        // And the presses the system ran in the widget instead, handed over (`WidgetRelay`).
        WidgetRelayListener.start()
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .evenSideMargins()
                .environment(appState)
                .environment(appState.artwork)
                .environment(appState.playlistArtwork)
                .environment(appState.history)
                .environment(appState.scope)
                .environment(appState.userState)
                .environment(appState.playlistStore)
                .environment(appState.queueSync)
                .environment(appState.playlistSync)
                .environment(appState.downloads)
                .environment(appState.reachability)
                .environment(appState.sleepTimer)
                .environment(appState.audio)
                .environment(appState.streaming)
                .environment(appState.playerSettings)
                .environment(appState.autoplay)
                .environment(appState.guestDJ)
                .environment(appState.stations)
                .environment(appState.libraryIndex)
                .environment(appState.recentPlays)
                .environment(appState.sonic)
                .environment(appState.video)
                .environment(appState.streamCache)
                .environment(remotePlayers)
                .remotePairingPrompt()
                // The desktop's pairing QR code, opened by the camera.
                .onOpenURL { url in
                    guard url.scheme == PairingLink.scheme else { return }
                    Task { await remotePlayers.pair(link: url) }
                }
                .alert(
                    remotePlayers.notice ?? "",
                    isPresented: Binding(
                        get: { remotePlayers.notice != nil },
                        set: { if !$0 { remotePlayers.notice = nil } }
                    )
                ) {
                    Button("OK", role: .cancel) { remotePlayers.notice = nil }
                }
                // Play pressed here while another device plays (`Handoff.question`). The
                // buttons clear it themselves, so the binding never does.
                .alert(
                    appState.handoff?.question.map { "Playing on \($0.deviceName)" } ?? "",
                    isPresented: Binding(get: { appState.handoff?.question != nil }, set: { _ in }),
                    presenting: appState.handoff?.question
                ) { _ in
                    Button("Move It Here") { appState.handoff?.answer(moveHere: true) }
                    Button("Play Here Separately") { appState.handoff?.answer(moveHere: false) }
                    Button("Cancel", role: .cancel) { appState.handoff?.dismissQuestion() }
                } message: { question in
                    let playing = [question.song, question.artist].compactMap { $0 }.joined(separator: " by ")
                    Text(playing.isEmpty ? "Move it here, or play here and leave it playing there?"
                         : "\(playing). Move it here, or play here and leave it playing there?")
                }
                // Siri's names for playlists, artists and albums, as soon as there are any.
                .onChange(of: appState.phase == .ready) { _, ready in
                    if ready {
                        MusicShortcuts.refreshNamesIfStale(force: true)
                        SpotlightLibrary.refreshIfChanged()
                    }
                }
                // How big the library is, for Siri (`SiriPlayMedia.tellSiri`).
                .onChange(of: appState.sonic.status?.tracks) { _, tracks in
                    if let tracks, tracks > 0 { SiriPlayMedia.tellSiri(libraryCount: tracks) }
                }
                // The log to the server every 15 minutes (`AutoLogs`).
                .task { AutoLogs.shared.start(app: appState, version: SettingsView.version) }
                // And again when a playlist is made, renamed or deleted.
                .onChange(of: appState.playlistStore.playlists.map(\.name)) { _, _ in
                    MusicShortcuts.refreshNamesIfStale(force: true)
                    SpotlightLibrary.refreshIfChanged()
                }
                // Today's mixes, for the Made for You widget, whenever they change.
                .task(id: appState.mixes.mixes.map(\.id)) {
                    await WidgetPublisher.shared.mixes(appState.mixes.mixes, artwork: appState.artwork)
                }
                .preferredColorScheme(.dark)
                .tint(.appTint)
                .onChange(of: scenePhase) { _, phase in
                    switch phase {
                    case .active:
                        // Whether the app was on screen when something went wrong.
                        Task { await Diagnostics.shared.record("app", "foreground") }
                        WidgetRelayListener.check(at: "the app coming to the front")
                        // Some apps interrupt playback and then never release the
                        // session, so `.ended` never arrives and coming back here is the
                        // only signal that the interruption is over.
                        appState.player.appBecameActive()
                        remotePlayers.appBecameActive()
                        RemoteControlServer.shared.appBecameActive()
                        // iOS clears the idle-timer flag when the app leaves the
                        // foreground, so it has to be set again on the way back.
                        appState.screenAwake.apply()
                        // Coming back is the most likely moment to have a network
                        // again after listening offline: what is owed and what moved
                        // on, once a quick question says the server is there.
                        appState.cameBack()
                        // Siri's names for playlists, artists and albums, read again.
                        MusicShortcuts.refreshNamesIfStale()
                        // The library in Spotlight, for Siri, when a name in it changed.
                        SpotlightLibrary.refreshIfChanged()
                        SiriPlayMedia.askForSiriIfNeeded()
                        appState.handoff?.setActive(true)
                        appState.grab.setInFront(true)
                    case .background:
                        appState.handoff?.setActive(false)
                        // No looks at requests under way while nothing shows them, the
                        // Requests screen left open included.
                        appState.grab.setInFront(false)
                        // Tonight's catching up, on the charger (`OvernightSync`).
                        OvernightSync.schedule()
                        Task { await Diagnostics.shared.record("app", "background") }
                        // What happened up to now, before iOS can end the app: with the
                        // time iOS gives to finish it.
                        let finishing = UIApplication.shared.beginBackgroundTask(withName: "Send the log")
                        Task {
                            await AutoLogs.shared.send(because: "going to the background")
                            UIApplication.shared.endBackgroundTask(finishing)
                        }
                        // Backgrounding does not kill the app while audio plays, but
                        // termination while paused is common and silent.
                        appState.player.persistNow()
                        appState.history.saveNow()
                        appState.downloads.flushCatalog()
                        appState.screenAwake.release()
                    case .inactive:
                        Task { await Diagnostics.shared.record("app", "inactive") }
                    @unknown default:
                        break
                    }
                }
        }
    }
}

struct RootView: View {
    @Environment(AppState.self) private var appState

    var body: some View {
        switch appState.phase {
        case .loading:
            ProgressView()
                .controlSize(.large)
        case .needsSetup:
            ServerSetupView()
        case .ready:
            MainTabView()
        }
    }
}
