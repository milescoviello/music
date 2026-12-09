import Foundation
import Observation

/// Search as both apps do it: what was typed and, when the library would spell it another
/// way, the correction too, merged and ranked.
///
/// The correction comes from `SearchVocabulary`, which is every word in every artist, album
/// and song name. That is fetched with `search3` and an empty query, which this server
/// answers with the whole library, paged -- 56 requests of 500 for 27,898 songs -- once a
/// day at most, on Wi-Fi, and kept on disk. A few hundred kilobytes of words, not songs.
@MainActor
@Observable
final class SearchService {
    struct Outcome: Sendable {
        let query: String
        let results: SearchResult3
        /// What was searched for as well as the query, when it found anything.
        let correction: String?
        /// The query found nothing by itself, so everything shown is the correction's.
        let isCorrectionOnly: Bool
        /// Songs with a line of lyrics like the query, from the sonic service.
        let lyrics: [SonicService.LyricMatch]
        /// No server answered, so these are the downloads on this device that match.
        var isOffline = false
        /// The one thing the search most probably meant, when the library on this phone
        /// answered; else the screen picks it from the server's results.
        var top: SearchRanking.TopResult?

        var isEmpty: Bool { results.isEmpty && lyrics.isEmpty }

        /// What the results are ranked against, and the top result chosen for.
        var rankedFor: String { isCorrectionOnly ? correction ?? query : query }
    }

    private(set) var vocabulary: SearchVocabulary?

    @ObservationIgnored private weak var appState: AppState?
    @ObservationIgnored private var building: Task<Void, Never>?
    @ObservationIgnored private var loading: Task<Void, Never>?
    private let freshFor: TimeInterval = 24 * 3_600
    private let pageSize = 500
    private let file = Paths.metadata.appendingPathComponent("search-vocabulary.json")

    func configure(appState: AppState) {
        self.appState = appState
        let file = file
        loading = Task { [weak self] in
            let stored = await Task.detached(priority: .utility) { () -> SearchVocabulary? in
                guard let data = try? Data(contentsOf: file) else { return nil }
                return try? JSONDecoder().decode(SearchVocabulary.self, from: data)
            }.value
            guard let self else { return }
            if vocabulary == nil { vocabulary = stored }
            loading = nil
        }
    }

    /// Builds the vocabulary if there is none or it is a day old. Cheap to call often.
    func prepare() {
        guard building == nil, loading == nil, let appState, appState.credentials != nil,
              appState.reachability.network != .offline, !appState.isServerSilent
        else { return }
        if let vocabulary, Date.now.timeIntervalSince(vocabulary.builtAt) < freshFor { return }

        let client = appState.client
        let pageSize = pageSize
        let file = file
        building = Task { [weak self] in
            defer { self?.building = nil }
            do {
                let names = try await Self.allNames(client: client, pageSize: pageSize)
                let built = await Task.detached(priority: .utility) { () -> SearchVocabulary in
                    let vocabulary = SearchVocabulary.build(names: names)
                    if let data = try? JSONEncoder().encode(vocabulary) {
                        try? data.write(to: file, options: .atomic)
                    }
                    return vocabulary
                }.value
                self?.vocabulary = built
                await Diagnostics.shared.record("search", "vocabulary: \(built.count) words from \(names.count) names")
            } catch {
                // Kept as it was; the next search tries again.
                if !(error is CancellationError) {
                    await Diagnostics.shared.record("search", "vocabulary not built: \(error.localizedDescription)")
                }
            }
        }
    }

    /// Every artist, album and song name, and every song's artist credit, which carries the
    /// featured artists the artist list does not.
    private nonisolated static func allNames(client: SubsonicClient, pageSize: Int) async throws -> [String] {
        var names: [String] = []
        var offsets = (artists: 0, albums: 0, songs: 0)
        var more = (artists: true, albums: true, songs: true)
        while more.artists || more.albums || more.songs {
            try Task.checkCancellation()
            let page = try await client.search(
                query: "",
                artistCount: more.artists ? pageSize : 0,
                albumCount: more.albums ? pageSize : 0,
                songCount: more.songs ? pageSize : 0,
                artistOffset: offsets.artists,
                albumOffset: offsets.albums,
                songOffset: offsets.songs
            )
            names += page.artists.map(\.name)
            names += page.albums.map(\.name)
            for song in page.songs {
                names.append(song.title)
                if let artist = song.artist { names.append(artist) }
            }
            if more.artists { more.artists = page.artists.count == pageSize; offsets.artists += pageSize }
            if more.albums { more.albums = page.albums.count == pageSize; offsets.albums += pageSize }
            if more.songs { more.songs = page.songs.count == pageSize; offsets.songs += pageSize }
        }
        return names
    }

    /// With no server, the songs downloaded here that match, marked `isOffline`. Nil only
    /// before the app is set up.
    ///
    /// `early` is given what was typed found, as soon as it has, while the correction and the
    /// lyrics are still being asked for: a phrase waited on all three, and the lyric search
    /// fetches every song it finds, so a song plainly in the library took seconds to show.
    func search(_ text: String, scope: LibraryScope, early: ((Outcome) -> Void)? = nil) async -> Outcome? {
        let query = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty, let appState else { return nil }
        // Known to be offline, or the server answering nothing: straight to the downloads,
        // rather than waiting for two requests to time out first.
        if appState.isServerUnreachable { return await downloaded(matching: query) }
        prepare()

        // The whole library, searched on this phone by the Rust core: a misspelt word, the
        // start of one, a name in another script, ranked by plays. A folder of the library,
        // or a song added since its listing, is the server's to find.
        let isPhrase = query.split(whereSeparator: \.isWhitespace).count >= 2
        if scope == .all, let found = await Self.onThisPhone(query) {
            let lyrics = isPhrase ? await appState.sonic.lyricMatches(for: query) ?? [] : []
            return Outcome(query: query, results: found.results, correction: nil, isCorrectionOnly: false,
                           lyrics: lyrics, top: found.top)
        }

        let client = appState.client
        let correction = vocabulary?.correction(for: query)
        // This server answers a bare single character with nothing at all -- "k", "a",
        // "x" -- but the same character in quotes as a whole word. Verified: `"k"` finds
        // the songs called "K" and "K.".
        let sent = query.count == 1 ? "\"\(query)\"" : query
        async let typed = Self.fetch(client, sent, scope)
        async let corrected = Self.fetch(client, correction, scope)
        // Lyrics too, from the sonic service: instant, and only from the lyrics stored with
        // the files (about 8% of this library). Alongside the search for a phrase; for one
        // word only once nothing else has matched, below -- "hello" is in the lyrics of
        // hundreds of songs and would bury what the search was for, and each answer costs
        // a request per song to make it playable.
        let sonic = appState.sonic
        async let phraseMatches = isPhrase ? sonic.lyricMatches(for: query) : nil
        let typedResults = await typed
        if let early, let first = typedResults, !first.isEmpty, correction != nil || isPhrase {
            early(Outcome(
                query: query,
                results: SearchRanking.arranged(first, for: query),
                correction: nil,
                isCorrectionOnly: false,
                lyrics: []
            ))
        }
        let (correctedResults, lyricsForPhrase) = await (corrected, phraseMatches)
        guard typedResults != nil || correctedResults != nil else { return await downloaded(matching: query) }

        let found = typedResults ?? SearchResult3()
        let foundByCorrection = correctedResults.map { !$0.isEmpty } ?? false
        let isCorrectionOnly = found.isEmpty && foundByCorrection
        let merged = correctedResults.map { found.adding($0) } ?? found
        let rankedFor = isCorrectionOnly ? correction ?? query : query
        var lyrics = lyricsForPhrase ?? []
        if !isPhrase, query.count >= 3, found.isEmpty, !foundByCorrection {
            lyrics = await sonic.lyricMatches(for: query) ?? []
        }
        return Outcome(
            query: query,
            results: SearchRanking.arranged(merged, for: rankedFor),
            correction: foundByCorrection ? correction : nil,
            isCorrectionOnly: isCorrectionOnly,
            lyrics: lyrics
        )
    }

    /// Offline, the songs on this device: every word somewhere in the title, artist or
    /// album, as the Downloads screen's own search does. Songs only, because a downloaded
    /// song always plays here, while an album's page may need the server to open. And the
    /// downloaded songs with a line of their kept lyrics like the query, as the sonic
    /// service's lyric search would find them online.
    private func downloaded(matching query: String) async -> Outcome? {
        guard let appState else { return nil }
        let store = appState.downloadFolders
        store.activate()
        var results = SearchResult3()
        results.song = store.folders.search(query).songs
        var kept: [(song: Song, lyrics: [StructuredLyrics])] = []
        for entry in appState.downloads.catalog.entries.values {
            if let sets = await LyricsStore.shared.load(songID: entry.song.id) { kept.append((entry.song, sets)) }
        }
        let lyrics = KeptLyricsSearch.matches(query, in: kept).map { SonicService.LyricMatch(song: $0.song, line: $0.line) }
        return Outcome(
            query: query,
            results: SearchRanking.arranged(results, for: query),
            correction: nil,
            isCorrectionOnly: false,
            lyrics: lyrics,
            isOffline: true
        )
    }

    /// What the library on this phone found, or nil while its listing is still on the way or
    /// nothing matched.
    private nonisolated static func onThisPhone(_ query: String) async -> (results: SearchResult3, top: SearchRanking.TopResult?)? {
        await Task.detached(priority: .userInitiated) {
            guard let json = searchLibraryJson(query: query) else { return nil }
            let found: OnThisPhone
            do {
                found = try JSONDecoder().decode(OnThisPhone.self, from: Data(json.utf8))
            } catch {
                await Diagnostics.shared.record("search", "the library on this phone answered unreadably: \(error)")
                return nil
            }
            guard !(found.artist.isEmpty && found.album.isEmpty && found.song.isEmpty) else { return nil }
            let top: SearchRanking.TopResult? = switch found.top?.kind {
            case "artist": found.artist.first { $0.id == found.top?.id }.map { .artist($0) }
            case "album": found.album.first { $0.id == found.top?.id }.map { .album($0) }
            case "song": found.song.first { $0.id == found.top?.id }.map { .song($0) }
            default: nil
            }
            return (SearchResult3(artist: found.artist, album: found.album, song: found.song), top)
        }.value
    }

    private struct OnThisPhone: Decodable {
        struct Top: Decodable {
            let kind: String
            let id: String
        }

        let artist: [Artist]
        let album: [Album]
        let song: [Song]
        let top: Top?
    }

    private nonisolated static func fetch(_ client: SubsonicClient, _ query: String?, _ scope: LibraryScope) async -> SearchResult3? {
        guard let query else { return nil }
        return try? await client.search(query: query, scope: scope)
    }
}
