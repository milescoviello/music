import AppIntents
import Foundation

// MARK: - Asking about the music

enum MusicQuestionChoice: String, AppEnum {
    case whatsPlaying
    case topArtistsWeek, topSongsWeek, topArtistsMonth, topArtistsYear
    case timeWeek, timeMonth, timeYear

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Question"
    static let caseDisplayRepresentations: [MusicQuestionChoice: DisplayRepresentation] = [
        .whatsPlaying: DisplayRepresentation(title: "What's playing", synonyms: ["What song is this", "What is playing", "What's this song"]),
        .topArtistsWeek: DisplayRepresentation(title: "My top artists this week", synonyms: ["Who did I listen to most this week"]),
        .topSongsWeek: DisplayRepresentation(title: "My top songs this week", synonyms: ["What did I play most this week"]),
        .topArtistsMonth: DisplayRepresentation(title: "My top artists this month", synonyms: ["Who did I listen to most this month"]),
        .topArtistsYear: DisplayRepresentation(title: "My top artists this year", synonyms: ["Who did I listen to most this year"]),
        .timeWeek: DisplayRepresentation(title: "How much did I listen this week", synonyms: ["How much music did I play this week"]),
        .timeMonth: DisplayRepresentation(title: "How much did I listen this month", synonyms: ["How much music did I play this month"]),
        .timeYear: DisplayRepresentation(title: "How much did I listen this year", synonyms: ["How much music did I play this year"]),
    ]
}

/// What's playing, and the listening history, read out: from this iPhone's own copy of
/// every play, so it answers offline too.
struct AskMusicIntent: AppIntent {
    static let title: LocalizedStringResource = "Ask About My Music"
    static let description = IntentDescription("What's playing, your top artists and songs, and how much you've listened.")
    static let openAppWhenRun = false

    @Parameter(title: "Question", description: "What to tell: the song playing, the top artists or songs, or how much was listened, for a week, a month or a year.")
    var question: MusicQuestionChoice

    static var parameterSummary: some ParameterSummary {
        Summary("\(\.$question)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Ask: \(question)")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let history = appState.history
        func names(_ ranked: [ListeningHistory.Ranked]) -> String {
            let top = ranked.prefix(3).map { "\($0.name) (\($0.count))" }
            switch top.count {
            case 0: return "nothing yet"
            case 1: return top[0]
            default: return top.dropLast().joined(separator: ", ") + " and " + top.last!
            }
        }
        func time(_ seconds: Int) -> String {
            let hours = Double(seconds) / 3600
            return hours >= 1 ? String(format: "%.1f hours", hours) : "\(seconds / 60) minutes"
        }
        switch question {
        case .whatsPlaying:
            if let song = appState.player.currentSong {
                let artist = song.displayArtist ?? song.artist ?? "someone"
                let where_ = appState.handoff?.players?.session.map { " on \($0.computer.name)" } ?? ""
                return MusicIntentBridge.answer("\(song.title) by \(artist)\(where_).")
            }
            if let following = appState.handoff?.following { return MusicIntentBridge.answer("Sonic is playing on \(following).") }
            return MusicIntentBridge.answer("Nothing is playing.")
        case .topArtistsWeek: return MusicIntentBridge.answer("This week: \(names(history.topArtists(in: .week, limit: 3))).")
        case .topSongsWeek: return MusicIntentBridge.answer("This week: \(names(history.topSongs(in: .week, limit: 3))).")
        case .topArtistsMonth: return MusicIntentBridge.answer("This month: \(names(history.topArtists(in: .month, limit: 3))).")
        case .topArtistsYear: return MusicIntentBridge.answer("This year: \(names(history.topArtists(in: .year, limit: 3))).")
        case .timeWeek: return MusicIntentBridge.answer("\(time(history.totalSeconds(in: .week))) this week.")
        case .timeMonth: return MusicIntentBridge.answer("\(time(history.totalSeconds(in: .month))) this month.")
        case .timeYear: return MusicIntentBridge.answer("\(time(history.totalSeconds(in: .year))) this year.")
        }
    }
}

// MARK: - Getting music

enum GrabKindChoice: String, AppEnum {
    case album, song

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Kind"
    static let caseDisplayRepresentations: [GrabKindChoice: DisplayRepresentation] = [.album: "Album", .song: "Song"]
}

/// Asks the server to get an album or a song from Soulseek (lossless, checked, added), the way
/// Search's Soulseek side does.
struct GetMusicIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Music"
    static let description = IntentDescription("Asks the server to find an album or a song on Soulseek and add it to your library.")
    static let openAppWhenRun = false

    @Parameter(title: "Artist", description: "The artist of the album or song to get.")
    var artist: String

    @Parameter(title: "Title", description: "The name of the album or song to get.")
    var title: String

    @Parameter(title: "Kind", description: "Whether it is an album or a song.", default: .album)
    var kind: GrabKindChoice

    static var parameterSummary: some ParameterSummary {
        Summary("Get the \(\.$kind) \(\.$title) by \(\.$artist)")
    }

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        MusicIntentBridge.log("Get Music: \(kind) “\(title)” by \(artist)")
        guard let appState = await MusicIntentBridge.state() else {
            return MusicIntentBridge.answer("Sonic isn't signed in yet.")
        }
        let ask = SonicClient.GrabAsk(kind: kind == .album ? .album : .song, artist: artist, title: title, library: .myMusic)
        do {
            _ = try await appState.grab.ask(ask)
            return MusicIntentBridge.answer("Asked for \(title) by \(artist). It's in Requests.")
        } catch {
            return MusicIntentBridge.answer("The server couldn't take the request: \(error.localizedDescription)")
        }
    }
}
