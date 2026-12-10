import AppIntents
import Foundation

enum QueuePlacementChoice: String, AppEnum {
    case next, upNext, end

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Place in the Queue"
    static let caseDisplayRepresentations: [QueuePlacementChoice: DisplayRepresentation] = [
        .next: DisplayRepresentation(title: "Play next", synonyms: ["Right after this song"]),
        .upNext: DisplayRepresentation(title: "Add to Up Next", synonyms: ["After the songs already added"]),
        .end: DisplayRepresentation(title: "Add to the end of the queue", synonyms: ["Play later", "Play last"]),
    ]

    var said: String {
        switch self {
        case .next: "to play next"
        case .upNext: "to Up Next"
        case .end: "to the end of the queue"
        }
    }
}

/// A playlist, an artist or an album into the queue while the music goes on: right after the
/// song playing, after what was added before it (Up Next), or at the very end.
struct QueueLibraryItemIntent: AppIntent {
    static let title: LocalizedStringResource = "Add to the Queue"
    static let description = IntentDescription(
        "Adds a song, a playlist, an artist's songs or an album to the queue, to play next, after the songs already added, or at the end. What is playing goes on."
    )

    @Parameter(title: "Music", description: "The song, playlist, artist or album in the library.")
    var item: LibraryItemEntity

    @Parameter(
        title: "Where",
        description: "Play next, add to Up Next (after the songs already added), or add to the end of the queue.",
        default: .upNext
    )
    var placement: QueuePlacementChoice

    static var parameterSummary: some ParameterSummary {
        Summary("Add \(\.$item) to the queue") {
            \.$placement
        }
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Queue: “\(item.name)” (\(item.id)), \(placement)")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        switch await item.songs(in: appState) {
        case let .missing(said):
            return MusicIntentBridge.answer(said)
        case let .found(songs, name):
            switch placement {
            case .next: appState.player.playNext(songs)
            case .upNext: appState.player.addToUpNext(songs)
            case .end: appState.player.append(songs)
            }
            let count = songs.count == 1 ? "1 song" : "\(songs.count) songs"
            return MusicIntentBridge.answer("Added \(name), \(count), \(placement.said).")
        }
    }
}
