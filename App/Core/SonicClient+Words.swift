import Foundation

extension SonicClient {
    private struct WordsSave: Encodable {
        var id: String
        var lines: [WordTimingSession.SavedLine]
        var auth: SignIn
    }

    private struct SaveRefusal: Decodable {
        var error: String?
    }

    /// Words timed by hand, kept by the service before any it found (`wordsync.py`), marked
    /// as timed by hand. Throws `LyricsSaveError` with the service's reason.
    func saveWords(songID: String, lines: [WordTimingSession.SavedLine], signIn: SignIn) async throws {
        guard !lines.isEmpty else { throw LyricsSaveError(message: "Time at least one word first.") }
        let (data, status) = try await post("v1/lyrics/words/save", WordsSave(id: songID, lines: lines, auth: signIn), timeout: 30)
        guard status == 200 else {
            let reason = try? JSONDecoder().decode(SaveRefusal.self, from: data).error
            if status == 404, reason == "no such endpoint" {
                throw LyricsSaveError(message: "The sonic service is too old to save word timing. Update it on the server.")
            }
            throw LyricsSaveError(message: reason ?? "The sonic service answered \(status).")
        }
    }
}

extension WordTimingSession.SavedLine {
    /// As the read-along takes word timing.
    var wordLine: SonicClient.WordLine {
        SonicClient.WordLine(start: start, end: end, text: text, words: words.map { .init(start: $0.start, text: $0.text) })
    }
}
