import Foundation

/// The lyrics of the song playing, for the terminal: the window's lyrics pane's own
/// sources (kept lyrics, then the server's), its romanization and its translation from the
/// sonic service, each line with its start so the terminal can follow the song; and Fix
/// Lyrics, with the same `LyricsTiming` the window edits with.
@MainActor
enum LocalLyrics {
    /// Bumped when something new is ready (lyrics loaded, a translation in), so the
    /// terminal is told to ask again (`LocalEvents`).
    static var generation = 0 { didSet { LocalEvents.changed("lyrics") } }

    private final class Shown {
        let songID: String
        var keptID: String
        var lyrics: StructuredLyrics?
        var unanswered = false
        var romanized: [String?]?
        var translations: [String?]?
        var notes: [String?]?
        var note: String?
        var timing: LyricsTiming?
        var translating: Task<Void, Never>?
        var missing: String?
        init(songID: String) {
            self.songID = songID
            keptID = songID
        }
    }

    private static var shown: Shown?

    static func page(_ route: Route, app: AppState) async -> LocalPage? {
        guard route.head == "lyrics" else { return nil }
        guard let song = app.player.currentSong else {
            return LocalPage(route: "lyrics", title: "Lyrics", empty: "Nothing playing.")
        }
        let state = await load(app, song)
        let settings = app.playerSettings
        var page = LocalPage(route: "lyrics", title: "Lyrics", subtitle: [song.title, song.artist].compactMap { $0 }.joined(separator: " · "),
                             art: song.coverArt, item: LocalRows.item(song))
        if let timing = state.timing {
            page.title = "Fix Lyrics"
            page.banner = timing.isTimed && !timing.isComplete ? "\(timing.timedCount) of \(timing.lines.count) timed" : "Click a line to time it"
            page.sections = [LocalSection(style: .lyrics, rows: timing.lines.enumerated().map { index, line in
                LocalRow(title: line.value.isEmpty ? "♪" : line.value,
                         detail: line.start.map { stamp($0) } ?? "Not timed",
                         do: LocalAction("Time It Here", "lyricsTime", ["index": .of(index)]),
                         marks: timing.next == index ? ["next"] : nil,
                         time: line.start.map { Double($0) / 1000 })
            })]
            page.actions = [
                LocalAction(timing.next == nil ? "Every Line Timed" : "Line Starts Now", "lyricsNow"),
                LocalAction("Edit Line", "lyricsEdit", ask: "text", prompt: "Line number, a space, and its words"),
                LocalAction("Delete Line", "lyricsDelete", ask: "number", prompt: "Line number"),
                LocalAction("Every Line 0.1 s Sooner", "lyricsShift", ["value": -100]),
                LocalAction("Every Line 0.1 s Later", "lyricsShift", ["value": 100]),
                LocalAction("Undo", "lyricsUndo"),
                LocalAction("Save", "lyricsSave"),
                LocalAction("Cancel", "lyricsCancel"),
            ]
            return page
        }
        page.actions = [
            LocalAction("Romanize", "set", ["key": "lyrics.romanize", "value": .bool(!settings.romanizesLyrics)], checked: settings.romanizesLyrics),
            LocalAction("Translate to English", "set", ["key": "lyrics.translate", "value": .bool(!settings.translatesLyrics)],
                        checked: settings.translatesLyrics),
        ]
        guard let lyrics = state.lyrics, !lyrics.lines.isEmpty else {
            if state.unanswered {
                page.empty = "Can't Reach the Music Server."
            } else {
                page.empty = state.missing ?? "No Lyrics. There are no lyrics for this track."
                page.actions.append(LocalAction("Find Lyrics", "lyricsFind"))
            }
            return page
        }
        page.actions.append(LocalAction("Fix Lyrics", "lyricsFix"))
        if !lyrics.synced { page.banner = "Lyrics not timed" }
        if let note = state.note { page.banner = note }
        let offset = lyrics.offset ?? 0
        page.sections = [LocalSection(style: .lyrics, rows: lyrics.lines.enumerated().map { index, line in
            var under: [String] = []
            if settings.romanizesLyrics, let value = state.romanized?[safe: index] ?? nil { under.append(value) }
            if settings.translatesLyrics, let value = state.translations?[safe: index] ?? nil {
                under.append(value)
                if let note = state.notes?[safe: index] ?? nil { under.append(note) }
            }
            let start = line.start.map { Double($0 + offset) / 1000 }
            return LocalRow(title: line.value.isEmpty ? "♪" : line.value,
                            do: start.map { LocalAction("Play from Here", "transport", ["what": "seek", "value": .number($0)]) },
                            time: start, lines: under.isEmpty ? nil : under)
        })]
        return page
    }

    private static func stamp(_ milliseconds: Int) -> String {
        String(format: "%d:%02d.%d", milliseconds / 60_000, milliseconds / 1000 % 60, milliseconds / 100 % 10)
    }

    /// The song's lyrics, loaded once per song, then its romanization and translation.
    private static func load(_ app: AppState, _ song: Song) async -> Shown {
        if let shown, shown.songID == song.id { return shown }
        shown?.translating?.cancel()
        let state = Shown(songID: song.id)
        shown = state
        var sets = await LyricsStore.shared.load(songID: song.id) ?? []
        let copyID = app.downloads.lyricsID(for: song)
        if sets.isEmpty, copyID != song.id, let copy = await LyricsStore.shared.load(songID: copyID), !copy.isEmpty {
            sets = copy
            state.keptID = copyID
        }
        if sets.isEmpty {
            do {
                sets = try await app.client.lyrics(songID: song.id)
                await LyricsStore.shared.save(sets, for: song.id, in: app.downloads.isDownloaded(song.id) ? .download : .cache)
            } catch {
                state.unanswered = true
            }
        }
        state.lyrics = StructuredLyrics.shown(from: sets)
        if let lyrics = state.lyrics, !lyrics.lines.isEmpty { decorate(app, state, lyrics) }
        return state
    }

    /// Romanization at once (the local romanizer; Japanese read by the server where it
    /// can be), the translation in the background, as the pane does it.
    private static func decorate(_ app: AppState, _ state: Shown, _ lyrics: StructuredLyrics) {
        let text = lyrics.lines.map(\.value)
        let language = LyricsLanguage.detect(text, tag: lyrics.lang)
        let keptID = state.keptID
        let keep = app.downloads.isDownloaded(keptID)
        let sonic = SonicClient(configuration: app.sonic.configuration)
        let place: LyricsStore.Place = keep ? .download : .cache
        state.translating = Task { @MainActor in
            do {
                var romanized: [String?]?
                if LyricsLanguage.readsOnServer(language), text.contains(where: Romanizer.needsRomanization) {
                    var tokens = await LyricsStore.shared.readings(songID: keptID, lines: text)
                    if tokens == nil, let read = try? await sonic.readings(text) {
                        tokens = read
                        await LyricsStore.shared.saveReadings(read, of: text, for: keptID, in: place)
                    }
                    if let tokens, tokens.count == text.count {
                        romanized = zip(text, tokens).map { line, tokens in
                            Romanizer.needsRomanization(line) ? Romanizer.romanize(tokens: tokens, line: line) : nil
                        }
                    }
                }
                if romanized == nil {
                    romanized = await Task.detached(priority: .userInitiated) { Romanizer.romanize(text, language: language) }.value
                }
                state.romanized = romanized
                generation += 1
            }
            let wanted = LyricsLanguage.linesToTranslate(text)
            guard !LyricsLanguage.isEnglish(language), !wanted.isEmpty else { return }
            let source = wanted.map { text[$0] }
            func placed(_ answer: SonicClient.Translated) -> (lines: [String?], notes: [String?]) {
                LyricTranslationStore.placed(answer.lines, notes: answer.notes, asked: wanted, of: text)
            }
            if let kept = await LyricTranslationStore.shared.kept(songID: keptID, lines: text) {
                state.translations = kept.translations
                state.notes = kept.notes
                generation += 1
                return
            }
            guard !app.isServerSilent else {
                state.note = "Translations come from the music server, which isn't answering."
                generation += 1
                return
            }
            state.note = "Translating…"
            generation += 1
            for _ in 0..<75 {
                guard !Task.isCancelled else { return }
                switch try? await sonic.translate(source, language: language ?? "", songID: keptID) {
                case let .done(answer)?:
                    let made = placed(answer)
                    state.translations = made.lines
                    state.notes = made.notes
                    state.note = nil
                    await LyricTranslationStore.shared.save(made.lines, notes: made.notes, engine: answer.engine, of: text,
                                                            songID: keptID, keep: keep)
                    generation += 1
                    return
                case .translating?:
                    try? await Task.sleep(nanoseconds: 4_000_000_000)
                case let .failed(why)?:
                    state.note = why
                    generation += 1
                    return
                case nil:
                    state.note = "Couldn't reach the translator."
                    generation += 1
                    return
                }
            }
            state.note = "The translation is taking too long. Try again later."
            generation += 1
        }
    }

    static func perform(_ name: String, _ ask: JSON, app: AppState) async -> LocalDone? {
        guard name.hasPrefix("lyrics") else { return nil }
        guard let song = app.player.currentSong else { return .failed("Nothing playing") }
        let state = await load(app, song)
        let now = Int(app.player.elapsedNow * 1000)
        switch name {
        case "lyricsFind":
            do {
                switch try await app.findLyrics(songID: song.id) {
                case let .found(lyrics):
                    state.lyrics = lyrics
                    state.missing = nil
                    decorate(app, state, lyrics)
                    generation += 1
                    return .said("Found lyrics on LRCLIB")
                case .notFound:
                    state.missing = "LRCLIB has no lyrics for this recording."
                case .instrumental:
                    state.missing = "LRCLIB lists this song as instrumental."
                }
                generation += 1
                return .said(state.missing ?? "")
            } catch {
                return .failed("Can't reach the music server")
            }
        case "lyricsFix":
            guard let lyrics = state.lyrics else { return .failed("No lyrics to fix") }
            var made = LyricsTiming(lyrics)
            if made.wasSynced {
                let current = LyricsTiming.current(at: now, in: made.lines)
                made.mark(made.lines.indices.first { $0 > (current ?? -1) && !made.lines[$0].value.isEmpty })
            }
            state.timing = made
        case "lyricsCancel":
            state.timing = nil
        case "lyricsTime":
            guard let index = ask["index"]?.int else { return .failed("Which line?") }
            state.timing?.mark(index)
        case "lyricsNow":
            state.timing?.timeNext(at: now)
        case "lyricsShift":
            state.timing?.nudge(by: ask["value"]?.int ?? 0)
        case "lyricsEdit":
            let text = ask["text"]?.string ?? ""
            let parts = text.split(separator: " ", maxSplits: 1).map(String.init)
            guard let number = parts.first.flatMap(Int.init), let count = state.timing?.lines.count, (1...count).contains(number) else {
                return .failed("Line number, a space, and its words")
            }
            state.timing?.edit(number - 1, to: parts.count > 1 ? parts[1] : "")
        case "lyricsDelete":
            guard let number = ask["value"]?.int ?? ask["text"]?.int, let count = state.timing?.lines.count, (1...count).contains(number), count > 1 else {
                return .failed("Which line?")
            }
            state.timing?.delete(number - 1)
        case "lyricsUndo":
            state.timing?.undo()
        case "lyricsSave":
            guard let timing = state.timing, let lyrics = state.lyrics, timing.canSave else {
                return .failed("Time every line first")
            }
            do {
                state.lyrics = try await app.saveLyrics(timing, from: lyrics, songID: state.keptID)
                state.timing = nil
                generation += 1
                return .said("Saved")
            } catch {
                return .failed("Can't reach the music server")
            }
        default:
            return .failed("No such action: \(name)")
        }
        generation += 1
        return .done
    }
}

extension Array {
    subscript(safe index: Int) -> Element? { indices.contains(index) ? self[index] : nil }
}
