import AppIntents
import Foundation

// Siri's own music actions (the audio schema, iOS 27): play, shuffle, play next or last, love,
// add to a playlist and start a station go to these in any build, with or without Apple's
// preview of Siri AI, and Siri fills them from its own understanding of a music request. A
// schema action can't also be a tool (`SiriTools`): Siri already knows what it does.

@available(iOS 27.0, *)
@AppEnum(schema: .audio.playbackAttributes)
enum AudioPlaybackAttribute: String {
    case shuffle
    case `repeat`

    static let caseDisplayRepresentations: [AudioPlaybackAttribute: DisplayRepresentation] = [
        .shuffle: "Shuffle",
        .repeat: "Repeat",
    ]
}

@available(iOS 27.0, *)
@AppEnum(schema: .audio.queueInsertionLocation)
enum AudioQueueLocation: String {
    case next
    case tail

    static let caseDisplayRepresentations: [AudioQueueLocation: DisplayRepresentation] = [
        .next: "Play Next",
        .tail: "Play Last",
    ]
}

@available(iOS 27.0, *)
@AppEnum(schema: .audio.affinityState)
enum AudioAffinity: String {
    case like
    case dislike
    case unset

    static let caseDisplayRepresentations: [AudioAffinity: DisplayRepresentation] = [
        .like: "Love",
        .dislike: "Dislike",
        .unset: "No Longer Love",
    ]
}

/// The schema's sign that the queue was made ready ahead of a play. Sonic starts music on the
/// spot and has no such step, so it is never sent.
@available(iOS 27.0, *)
@AppEntity(schema: .audio.warmupAudioQueueResult)
struct AudioQueueWarmup: TransientAppEntity {
    var displayRepresentation: DisplayRepresentation { "Queue Ready" }

    init() {}
}

@available(iOS 27.0, *)
@AppIntent(schema: .audio.playAudio)
struct PlayAudioIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Play Audio Item"
    static let description = IntentDescription(
        "Plays a song, an album, an artist or a playlist from your library, shuffled or on repeat when asked, or puts it next or last in the queue."
    )

    var audioEntity: AudioItem

    @Parameter(default: [])
    var playbackAttributes: Set<AudioPlaybackAttribute>

    var queueLocation: AudioQueueLocation?

    var warmupAudioQueueResult: AudioQueueWarmup?

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let item = audioEntity.libraryItem
        let shuffled = playbackAttributes.contains(.shuffle)
        let repeating = playbackAttributes.contains(.repeat)
        let options = [shuffled ? "shuffled" : nil, repeating ? "on repeat" : nil, queueLocation.map { "\($0.rawValue) in the queue" }]
            .compactMap { $0 }
        MusicIntentBridge.log("Play (Siri's music): “\(item.name)” (\(item.id))\(options.isEmpty ? "" : ", " + options.joined(separator: ", "))")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        switch queueLocation {
        case .next, .tail:
            switch await item.songs(in: appState) {
            case let .missing(said):
                return MusicIntentBridge.answer(said)
            case let .found(songs, name) where queueLocation == .next:
                appState.player.playNext(songs)
                return MusicIntentBridge.answer("\(name) plays next.")
            case let .found(songs, name):
                appState.player.append(songs)
                return MusicIntentBridge.answer("Added \(name) to the end of the queue.")
            }
        case nil:
            let said = await MusicIntentBridge.said(afterStarting: appState) {
                let said = await item.play(in: appState, shuffled: shuffled)
                if repeating {
                    for _ in RepeatMode.allCases where appState.player.queue.repeatMode != .all {
                        appState.player.cycleRepeat()
                    }
                }
                return said
            }
            return MusicIntentBridge.answer(said)
        }
    }
}

@available(iOS 27.0, *)
@AppIntent(schema: .audio.updateAudioAffinity)
struct UpdateAudioAffinityIntent {
    static let title: LocalizedStringResource = "Love Music"
    static let description = IntentDescription(
        "Loves a song, an album or an artist (a star in your library), or stops loving it."
    )

    var affinityState: AudioAffinity

    var target: AudioItem

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Love (Siri's music): \(affinityState.rawValue) “\(target.name)” (\(target.libraryItem.id))")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        guard affinityState != .dislike else {
            return MusicIntentBridge.answer("Sonic has no dislikes. I can stop loving \(target.name), or rate it out of 10.")
        }
        let love = affinityState == .like
        let star: (id: String, kind: SubsonicClient.StarKind, starred: Bool)
        switch target {
        case let .song(song):
            guard let found = try? await appState.client.song(id: song.id) else {
                return MusicIntentBridge.answer("I couldn't reach your library for \(song.title).")
            }
            star = (found.id, .song, appState.userState.isStarred(found))
        case let .album(album):
            guard let found = try? await appState.client.albumDetail(id: album.id) else {
                return MusicIntentBridge.answer("I couldn't reach your library for \(album.title).")
            }
            star = (found.id, .album, appState.userState.isStarred(id: found.id, serverValue: found.starred != nil))
        case let .artist(artist):
            guard let found = try? await appState.client.artistDetail(id: artist.id) else {
                return MusicIntentBridge.answer("I couldn't reach your library for \(artist.name).")
            }
            star = (found.id, .artist, appState.userState.isStarred(id: found.id, serverValue: found.isFavorite))
        case let .playlist(playlist):
            return MusicIntentBridge.answer("Only songs, albums and artists can be loved in Sonic, not playlists. \(playlist.title) is unchanged.")
        }
        guard star.starred != love else {
            return MusicIntentBridge.answer(love ? "You already love \(target.name)." : "You don't love \(target.name).")
        }
        appState.userState.toggleStar(id: star.id, kind: star.kind, currentlyStarred: star.starred)
        return MusicIntentBridge.answer(love ? "Loved \(target.name)." : "No longer loving \(target.name).")
    }
}

@available(iOS 27.0, *)
@AppIntent(schema: .audio.addToPlaylist)
struct AddAudioToPlaylistIntent {
    static let title: LocalizedStringResource = "Add to Playlist"
    static let description = IntentDescription(
        "Adds a song, an album, an artist's songs or another playlist to one of your playlists, leaving out songs already on it."
    )

    var audioEntity: AudioItem

    var playlist: AudioPlaylist

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        let item = audioEntity.libraryItem
        MusicIntentBridge.log("Add to Playlist (Siri's music): “\(item.name)” (\(item.id)) to “\(playlist.title)” (\(playlist.id))")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        await appState.playlistStore.loadIfNeeded()
        guard let target = appState.playlistStore.playlists.first(where: { $0.id == playlist.id }) else {
            return MusicIntentBridge.answer("I couldn't find the playlist \(playlist.title).")
        }
        switch await item.songs(in: appState) {
        case let .missing(said):
            return MusicIntentBridge.answer(said)
        case let .found(songs, _):
            appState.playlistStore.lastMessage = nil
            await appState.playlistStore.add(songs, to: target)
            let said = appState.playlistStore.lastMessage ?? "Could not add to “\(target.name)”"
            return MusicIntentBridge.answer("\(said).")
        }
    }
}

/// A station is a radio from the song playing: songs like it, from the library.
@available(iOS 27.0, *)
@AppIntent(schema: .audio.createStation)
struct CreateStationIntent: AudioPlaybackIntent {
    static let title: LocalizedStringResource = "Start a Radio"
    static let description = IntentDescription("Starts a radio of songs like the one playing, from your library.")

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Station (Siri's music)")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        guard appState.player.currentSong != nil else {
            return MusicIntentBridge.answer("Play a song first, then ask for a radio from it.")
        }
        let said = await MusicIntentBridge.said(afterStarting: appState) { await appState.songAction(.radio) }
        return MusicIntentBridge.answer(said)
    }
}
