import Intents
import UIKit

/// "Hey Siri, play <something>": SiriKit's media intent, handled in the app.
///
/// What the App Shortcuts cannot do (`MusicShortcuts`): a bare "play X", without "in
/// Navidrome", which only an app with Siri's media capability can be offered -- the signing
/// profile has it. Siri still decides which app a bare request goes to, and learns from use;
/// "play X in Navidrome" always reaches this one.
///
/// Siri asks twice. First what the words mean (`resolveMediaItems`): a playlist, an artist,
/// an album or a song of that name, in that order unless it said which kind, as an item
/// with an id. Then to play it (`handle`), answered "in the app": the system wakes the app
/// in the background, with leave to start audio, and hands it the item
/// (`AppDelegate.application(_:handle:completionHandler:)`, then `play`).
final class SiriPlayMedia: NSObject, INPlayMediaIntentHandling {
    /// What a name was found to be, without any of Intents' classes, so it can cross from
    /// the main actor.
    struct Found: Sendable {
        let identifier: String
        let title: String
        let type: INMediaItemType
    }

    func resolveMediaItems(for intent: INPlayMediaIntent) async -> [INPlayMediaMediaItemResolutionResult] {
        let search = intent.mediaSearch
        let query = Query(
            name: search?.mediaName, artist: search?.artistName, album: search?.albumName,
            type: search?.mediaType ?? .unknown, current: search?.reference == .currentlyPlaying
        )
        let heard = [query.name.map { "“\($0)”" }, query.artist.map { "artist “\($0)”" }, query.album.map { "album “\($0)”" }]
            .compactMap { $0 }.joined(separator: ", ")
        MusicIntentBridge.log("SiriKit asked to play \(heard.isEmpty ? "something" : heard)\(Self.kind(query.type).map { " (\($0))" } ?? "")\(intent.playShuffled == true ? ", shuffled" : "")")
        guard let found = await Self.find(query) else {
            MusicIntentBridge.log("SiriKit: found nothing by that name")
            return [.unsupported()]
        }
        MusicIntentBridge.log("SiriKit: found “\(found.title)” (\(found.identifier))")
        let item = INMediaItem(identifier: found.identifier, title: found.title, type: found.type, artwork: nil)
        return INPlayMediaMediaItemResolutionResult.successes(with: [item])
    }

    func handle(intent: INPlayMediaIntent) async -> INPlayMediaIntentResponse {
        MusicIntentBridge.log("SiriKit: playing it in the app")
        return INPlayMediaIntentResponse(code: .handleInApp, userActivity: nil)
    }

    struct Query: Sendable {
        let name: String?
        let artist: String?
        let album: String?
        let type: INMediaItemType
        let current: Bool
    }

    @MainActor
    static func find(_ query: Query) async -> Found? {
        guard let appState = await MusicIntentBridge.state() else { return nil }
        if query.current { return Found(identifier: "resume", title: "Sonic", type: .music) }
        let name = (query.name ?? query.album ?? query.artist)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        // "Play some music": the library, shuffled.
        guard !name.isEmpty else { return Found(identifier: "library", title: "Your Library", type: .music) }

        func playlist() async -> Found? {
            await appState.findPlaylist(named: name).map { Found(identifier: "playlist:\($0.id)", title: $0.name, type: .playlist) }
        }
        func artist() async -> Found? {
            await appState.findArtist(named: query.artist ?? name).map { Found(identifier: "artist:\($0.id)", title: $0.name, type: .artist) }
        }
        func album() async -> Found? {
            await appState.findAlbum(named: query.album ?? name).map { Found(identifier: "album:\($0.id)", title: $0.name, type: .album) }
        }
        func song() async -> Found? {
            let found = try? await appState.client.search(query: name, artistCount: 0, albumCount: 0, songCount: 20,
                                                          scope: appState.scope.scope)
            let songs = (found?.songs ?? []).filter { song in
                query.artist.map { song.artist?.localizedCaseInsensitiveContains($0) == true } ?? true
            }
            return LibraryFacets.named(name, in: songs, by: \.title).map { Found(identifier: "song:\($0.id)", title: $0.title, type: .song) }
        }

        switch query.type {
        case .playlist: return await playlist()
        case .artist: return await artist()
        case .album: return await album()
        case .song: return await song()
        default:
            // Said without a kind: the likeliest meaning first.
            if let found = await playlist() { return found }
            if query.artist != nil, query.name == nil, let found = await artist() { return found }
            if let found = await artist() { return found }
            if let found = await album() { return found }
            return await song()
        }
    }

    /// What Siri found, played: from the app delegate once the app is awake.
    @MainActor
    static func play(_ identifier: String, shuffled: Bool) async -> Bool {
        guard let appState = await MusicIntentBridge.state() else { return false }
        let parts = identifier.split(separator: ":", maxSplits: 1).map(String.init)
        switch parts.first {
        case "resume":
            _ = await appState.quickPlay(.resume)
        case "library":
            _ = await appState.quickPlay(.shuffleLibrary)
        case "playlist" where parts.count == 2:
            await appState.playlistStore.loadIfNeeded()
            guard let playlist = appState.playlistStore.playlists.first(where: { $0.id == parts[1] }) else { return false }
            _ = await appState.play(playlist, shuffled: shuffled)
        case "artist" where parts.count == 2:
            guard let detail = try? await appState.client.artistDetail(id: parts[1]) else { return false }
            _ = await appState.play(Artist(id: detail.id, name: detail.name), shuffled: shuffled)
        case "album" where parts.count == 2:
            _ = await appState.play(Album(id: parts[1], name: ""), shuffled: shuffled)
        case "song" where parts.count == 2:
            guard let song = try? await appState.client.song(id: parts[1]) else { return false }
            appState.player.play(songs: [song], startingAt: 0, source: "Siri")
        default:
            return false
        }
        return true
    }

    /// Whether this build was signed with Siri. Without it `INPreferences` throws an
    /// Objective-C exception that kills the app at launch (the simulator, or any install
    /// whose signing profile lacks Siri), so nothing here touches it then.
    static let isSigned = SigningEntitlements.contains("com.apple.developer.siri")

    /// Asked once: without it Siri does not offer the app its media requests.
    @MainActor
    static func askForSiriIfNeeded() {
        guard isSigned else {
            MusicIntentBridge.log("this build isn't signed with Siri: only \"… in Navidrome\" works")
            return
        }
        let status = INPreferences.siriAuthorizationStatus()
        MusicIntentBridge.log("Siri for this app: \(Self.name(of: status))")
        guard status == .notDetermined else { return }
        INPreferences.requestSiriAuthorization { answer in
            MusicIntentBridge.log("asked for Siri: \(Self.name(of: answer))")
        }
    }

    nonisolated private static func kind(_ type: INMediaItemType) -> String? {
        switch type {
        case .song: "a song"
        case .album: "an album"
        case .artist: "an artist"
        case .playlist: "a playlist"
        case .music: "music"
        case .genre: "a genre"
        case .station: "a station"
        default: nil
        }
    }

    nonisolated private static func name(of status: INSiriAuthorizationStatus) -> String {
        switch status {
        case .authorized: "allowed"
        case .denied: "turned off in Settings"
        case .restricted: "restricted"
        case .notDetermined: "not asked yet"
        @unknown default: "unknown"
        }
    }

    /// What Siri needs to send a plain "play <something>" here, not only one that ends "in
    /// Navidrome" (12-04: without it, it went to another app): that this app has a library,
    /// and how big (`INMediaUserContext`); and, each time an album, a playlist or an artist is
    /// put on, that this app played it (an `INPlayMediaIntent` donated), which is what Siri
    /// learns which app to use from. Siri still decides; this is what it decides with.
    @MainActor
    static func tellSiri(libraryCount: Int) {
        guard isSigned else { return }
        let context = INMediaUserContext()
        context.subscriptionStatus = .subscribed
        context.numberOfLibraryItems = libraryCount
        context.becomeCurrent()
        MusicIntentBridge.log("told Siri the library: \(libraryCount) songs")
    }

    @MainActor
    static func donate(_ origin: PlayOrigin) {
        guard isSigned else { return }
        let item: INMediaItem
        switch origin {
        case let .playlist(id, name, _):
            item = INMediaItem(identifier: "playlist:\(id)", title: name, type: .playlist, artwork: nil)
        case let .album(id, name, artist, _):
            item = INMediaItem(identifier: "album:\(id)", title: name, type: .album, artwork: nil, artist: artist)
        case let .artist(id, name, _):
            item = INMediaItem(identifier: "artist:\(id)", title: name, type: .artist, artwork: nil)
        case .station:
            return
        }
        let intent = INPlayMediaIntent(mediaItems: [item], mediaContainer: item, playShuffled: nil,
                                       playbackRepeatMode: .unknown, resumePlayback: false)
        let interaction = INInteraction(intent: intent, response: INPlayMediaIntentResponse(code: .success, userActivity: nil))
        let title = item.title ?? ""
        interaction.donate { error in
            MusicIntentBridge.log(error.map { "couldn't tell Siri “\(title)” was played: \(Diagnostics.describe($0))" }
                ?? "told Siri “\(title)” was played here")
        }
    }
}
