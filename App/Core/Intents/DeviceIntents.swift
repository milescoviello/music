import AppIntents
import Foundation

// MARK: - Devices

/// One of the account's devices to play on, or this iPhone.
struct DeviceEntity: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Device"
    static let defaultQuery = DeviceQuery()

    /// "here", or the device's id (`RemoteControlServer.serverID`).
    let id: String
    @Property(title: "Device Name")
    var name: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)")
    }

    init(id: String, name: String) {
        self.id = id
        self.name = name
    }

    static let here = DeviceEntity(id: "here", name: "This iPhone")
}

/// Every device, for Siri to choose from: its tools only find what a query lists in full.
struct DeviceQuery: EnumerableEntityQuery, EntityStringQuery {
    @MainActor
    private func devices() async -> [DeviceEntity] {
        guard let appState = await MusicIntentBridge.state() else { return [.here] }
        let others = appState.handoff?.players?.paired.map { DeviceEntity(id: $0.id, name: $0.name) } ?? []
        return [.here] + others
    }

    @MainActor
    func allEntities() async throws -> [DeviceEntity] {
        await devices()
    }

    @MainActor
    func suggestedEntities() async throws -> [DeviceEntity] {
        await devices()
    }

    @MainActor
    func entities(matching string: String) async throws -> [DeviceEntity] {
        let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]
        return await devices().filter { $0.name.range(of: string, options: options) != nil }
    }

    @MainActor
    func entities(for identifiers: [String]) async throws -> [DeviceEntity] {
        await devices().filter { identifiers.contains($0.id) }
    }
}

/// Plays a song, playlist, artist or album on any of the account's devices: the way Play On in
/// the player does, so the device plays it and this iPhone shows it.
struct PlayOnDeviceIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play on a Device"
    static let description = IntentDescription(
        "Plays a song, a playlist, an artist or an album on this iPhone or on one of your computers running Sonic."
    )

    @Parameter(title: "Music", description: "The song, playlist, artist or album in the library.")
    var item: LibraryItemEntity

    @Parameter(title: "Device", description: "Where to play: this iPhone, or a computer running Sonic, by its name.")
    var device: DeviceEntity

    @Parameter(title: "Shuffle", description: "Whether to play it in random order.", default: false)
    var shuffle: Bool

    static var parameterSummary: some ParameterSummary {
        Summary("Play \(\.$item) on \(\.$device)") {
            \.$shuffle
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Play On: “\(item.name)” (\(item.id)) on \(device.name)\(shuffle ? ", shuffled" : "")")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        guard let players = appState.handoff?.players else { return MusicIntentBridge.answer("Sonic isn't ready yet.") }
        if device.id == DeviceEntity.here.id {
            if players.session != nil { await players.playHere(moving: false) }
        } else {
            guard let computer = players.paired.first(where: { $0.id == device.id }) else {
                return MusicIntentBridge.answer("I can't find \(device.name).")
            }
            await players.select(computer)
            guard players.session?.computer.id == computer.id else {
                let why = players.problem ?? "I couldn't reach \(device.name)."
                return MusicIntentBridge.answer("\(why)")
            }
        }
        if device.id == DeviceEntity.here.id {
            let said = await MusicIntentBridge.said(afterStarting: appState) { await item.play(in: appState, shuffled: shuffle) }
            return MusicIntentBridge.answer(said)
        }
        let said = await item.play(in: appState, shuffled: shuffle)
        return MusicIntentBridge.answer("\(said)")
    }
}

enum PlaybackActionChoice: String, AppEnum {
    case play, pause, toggle, next, previous

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Playback"
    static let caseDisplayRepresentations: [PlaybackActionChoice: DisplayRepresentation] = [
        .play: "Play", .pause: "Pause", .toggle: "Play or Pause", .next: "Next Song", .previous: "Previous Song",
    ]

    var command: RemoteCommand {
        switch self {
        case .play: RemoteCommand(.play)
        case .pause: RemoteCommand(.pause)
        case .toggle: RemoteCommand(.toggle)
        case .next: RemoteCommand(.next)
        case .previous: RemoteCommand(.previous)
        }
    }
}

/// Play, pause or skip here or on another device, without moving anything.
struct ControlPlaybackIntent: AppIntent {
    static let title: LocalizedStringResource = "Control Playback"
    static let description = IntentDescription("Plays, pauses or skips on this iPhone or on one of your computers.")
    static let openAppWhenRun = false

    @Parameter(title: "Action", description: "Play, pause, play or pause, the next song, or the previous song.")
    var action: PlaybackActionChoice

    @Parameter(title: "Device", description: "The device to control, by its name; empty for wherever the music is playing.")
    var device: DeviceEntity?

    static var parameterSummary: some ParameterSummary {
        Summary("\(\.$action) on \(\.$device)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Control: \(action)\(device.map { " on \($0.name)" } ?? "")")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let player = appState.player
        guard let device, device.id != DeviceEntity.here.id,
              let players = appState.handoff?.players,
              let computer = players.paired.first(where: { $0.id == device.id })
        else {
            // Here, or wherever this iPhone is playing to: the player sends it there itself.
            switch action {
            case .play: player.play(handingOff: false)
            case .pause: player.pause()
            case .toggle: player.togglePlayPause()
            case .next: player.next()
            case .previous: player.previous()
            }
            return MusicIntentBridge.answer("Done.")
        }
        let done = await players.send(action.command, to: computer)
        return MusicIntentBridge.answer(done ? "Done on \(computer.name)." : "I couldn't reach \(computer.name).")
    }
}
