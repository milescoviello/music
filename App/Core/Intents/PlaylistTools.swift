import AppIntents
import Foundation

/// What Siri says when a tool that hands back music can't: a tool that returns a value has no
/// answer to give instead, so it throws, and Siri reads the message.
enum SiriToolError: Error, CustomLocalizedStringResourceConvertible {
    case notSignedIn
    case nothingPlayed(from: Date, to: Date)
    case playlistNotMade(String)

    var localizedStringResource: LocalizedStringResource {
        switch self {
        case .notSignedIn:
            "Sonic isn't signed in yet."
        case let .nothingPlayed(from, to):
            "Nothing was played between \(from.formatted(date: .abbreviated, time: .omitted)) and \(to.formatted(date: .abbreviated, time: .omitted))."
        case let .playlistNotMade(why):
            "The playlist wasn't made: \(why)"
        }
    }
}

/// The songs played most between two dates, from the listening history kept on the phone, as
/// songs Siri can hand on, to Create Playlist or to play.
struct MostPlayedSongsIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Most Played Songs"
    static let description = IntentDescription(
        "Gives the songs you played most between two dates, most played first, from your listening history. Use it for questions about your top songs of a week, a month or a year, and to make a playlist of them.",
        searchKeywords: ["top songs", "most played", "favourite songs", "listening history", "stats"]
    )
    static let openAppWhenRun = false

    @Parameter(title: "From", description: "The first day counted, in the phone's time zone, such as the first of a month.")
    var start: Date

    @Parameter(title: "To", description: "The last moment counted; now when it is left out.")
    var end: Date?

    @Parameter(title: "Count", description: "How many songs, from 1 to 100.", default: 25, inclusiveRange: (1, 100))
    var count: Int

    static var parameterSummary: some ParameterSummary {
        Summary("Get the \(\.$count) most played songs from \(\.$start)") {
            \.$end
        }
    }

    @MainActor
    func perform() async throws -> some ReturnsValue<[LibraryItemEntity]> & ProvidesDialog {
        let until = end ?? .now
        MusicIntentBridge.log("Most Played: \(count) from \(start.formatted(.iso8601)) to \(until.formatted(.iso8601))")
        guard let appState = await MusicIntentBridge.state() else { throw SiriToolError.notSignedIn }
        let top = appState.history.mostPlayedSongs(from: start, to: until, limit: count)
        var songs: [LibraryItemEntity] = []
        for entry in top {
            if let listed = await LibraryListingStore.shared.song(entry.songID) {
                songs.append(LibraryItemEntity(listed))
            } else if let song = try? await appState.client.song(id: entry.songID) {
                songs.append(LibraryItemEntity(song))
            }
        }
        guard !songs.isEmpty else { throw SiriToolError.nothingPlayed(from: start, to: until) }
        let first = top.prefix(3).map { "\($0.title) by \($0.artist) (\($0.count))" }.joined(separator: ", ")
        let said = "\(songs.count == 1 ? "1 song" : "\(songs.count) songs"), most played first: \(first)."
        MusicIntentBridge.log("said: \(said)")
        return .result(value: songs, dialog: "\(said)")
    }
}

/// A new playlist of the music given, in its order: songs as they are, and an album, an artist
/// or another playlist as its songs.
struct CreatePlaylistIntent: AppIntent {
    static let title: LocalizedStringResource = "Create Playlist"
    static let description = IntentDescription(
        "Makes a new playlist in your library with the songs given, in their order. An album, an artist or a playlist given adds its songs.",
        searchKeywords: ["new playlist", "make a playlist", "save as playlist"]
    )
    static let openAppWhenRun = false

    @Parameter(title: "Name", description: "The new playlist's name.")
    var name: String

    @Parameter(title: "Music", description: "The songs to put on it, in order; an album, an artist or a playlist adds its songs.")
    var music: [LibraryItemEntity]

    static var parameterSummary: some ParameterSummary {
        Summary("Create the playlist \(\.$name) with \(\.$music)")
    }

    @MainActor
    func perform() async throws -> some ReturnsValue<LibraryItemEntity> & ProvidesDialog {
        MusicIntentBridge.log("Create Playlist: “\(name)”, \(music.count) items")
        guard let appState = await MusicIntentBridge.state() else { throw SiriToolError.notSignedIn }
        var songIDs: [String] = []
        for item in music {
            if item.kind == .song {
                songIDs.append(item.serverID)
                continue
            }
            switch await item.songs(in: appState) {
            case let .found(songs, _): songIDs += songs.map(\.id)
            case let .missing(said): throw SiriToolError.playlistNotMade(said)
            }
        }
        guard let made = await appState.playlistStore.create(name: name, songIDs: songIDs) else {
            throw SiriToolError.playlistNotMade(appState.playlistStore.lastMessage ?? "the server refused it.")
        }
        let said = appState.playlistStore.lastMessage.map { "\($0)." } ?? "Created \(made.name)."
        MusicIntentBridge.log("said: \(said)")
        return .result(value: LibraryItemEntity(made), dialog: "\(said)")
    }
}
