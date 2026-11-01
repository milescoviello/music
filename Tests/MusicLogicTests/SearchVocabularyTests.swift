import Foundation
import Testing

@testable import MusicLogic

/// The searches that found nothing on this server, put right before they are sent.
struct SearchVocabularyTests {
    private let vocabulary = SearchVocabulary.build(names: [
        "K.", "Test Band Three", "Apocalypse", "Greg K.", "AB/CD", "CAFÉ BAND",
        "Test Band Eight", "Test Band Nine", "Test Band Eleven", "Album A", "Don’t Stop", "Test Band Sixteen",
    ])

    /// The one that was reported: "k" finds nothing on the server, "K." finds the song.
    @Test func aSingleLetterTakesTheLibrarysSpelling() {
        #expect(vocabulary.correction(for: "k") == "K.")
        #expect(vocabulary.correction(for: "K") == "K.")
    }

    @Test func punctuationAndAccentsTakeTheLibrarysSpelling() {
        #expect(vocabulary.correction(for: "acdc") == "AB/CD")
        #expect(vocabulary.correction(for: "cafe band") == "CAFÉ BAND")
        #expect(vocabulary.correction(for: "dont stop") == "Don’t stop")
    }

    @Test func misspelledWordsTakeTheClosestOne() {
        #expect(vocabulary.correction(for: "cigarets after sex") == "test band three")
        #expect(vocabulary.correction(for: "radiohed") == "Test Band Eleven")
        // Two neighbours swapped is one edit.
        #expect(vocabulary.correction(for: "tame imapla") == "test band eight")
    }

    @Test func wordsRunTogetherAreSplit() {
        #expect(vocabulary.correction(for: "test band eight") == "Test Band Eight")
        #expect(vocabulary.correction(for: "pinkfloyd") == "Test Band Nine")
    }

    /// The start of a word is left alone: it is still being typed, and the server matches
    /// starts. A slip is put right once the word is whole.
    @Test func theWordBeingTypedIsLeftAlone() {
        #expect(vocabulary.correction(for: "radioh") == nil)
        #expect(vocabulary.correction(for: "cigarettes aft") == nil)
        #expect(vocabulary.correction(for: "radoihead") == "Test Band Eleven")
    }

    /// Each of these went wrong on the real library before the order was changed.
    @Test func theCasesTheRealLibraryGotWrong() {
        let library = SearchVocabulary.build(names: [
            "Test Band Eleven", "Radio", "Hed", "test band ten", "(KE", "Soku", "Billie Eilish",
            "Elise", "Elise", "Elise", "Frank Ocean", "Oceans", "Oceans", "Taylor Swift",
            "Switch", "Switch", "Clairvoyants", "Test Band Seven", "Park", "Perk",
        ])
        #expect(library.correction(for: "radiohed") == "Test Band Eleven")
        #expect(library.correction(for: "kesoku band") == "test band ten")
        #expect(library.correction(for: "billie elish") == "billie Eilish")
        #expect(library.correction(for: "frank ocena") == "frank Ocean")
        #expect(library.correction(for: "taylor swfit") == "taylor Swift")
        #expect(library.correction(for: "clairo") == nil)
        #expect(library.correction(for: "test band seven") == "test band seven")
        // Brackets round a word are not searched for: "(K.)" is searched as "K.".
        #expect(SearchVocabulary.build(names: ["Song (K.)"]).correction(for: "k") == "K.")
    }

    @Test func whatTheLibraryAlreadySaysIsNotTouched() {
        #expect(vocabulary.correction(for: "Test Band Eleven") == nil)
        #expect(vocabulary.correction(for: "test band eleven") == nil)
        #expect(vocabulary.correction(for: "kid a") == nil)
    }

    /// Too short to guess from, and words nowhere in the library -- a half-remembered
    /// lyric -- are sent as they are.
    @Test func shortOrUnknownWordsAreNotGuessed() {
        #expect(vocabulary.correction(for: "xyz") == nil)
        #expect(vocabulary.correction(for: "zzzzzzzzzz") == nil)
        #expect(SearchVocabulary().correction(for: "radiohed") == nil)
    }

    @Test func editDistance() {
        func d(_ a: String, _ b: String, _ limit: Int = 2) -> Int? {
            SearchVocabulary.distance(Array(a.unicodeScalars), Array(b.unicodeScalars), limit: limit)
        }
        #expect(d("harbor", "harbor") == 0)
        #expect(d("imapla", "harbor") == 1)
        #expect(d("cigarets", "cigarettes") == 2)
        #expect(d("abc", "xyz") == nil)
        #expect(d("radoih", "test band eleven") == nil)
    }

    @Test func survivesBeingSaved() throws {
        let data = try JSONEncoder().encode(vocabulary)
        let decoded = try JSONDecoder().decode(SearchVocabulary.self, from: data)
        #expect(decoded == vocabulary)
        #expect(decoded.correction(for: "k") == "K.")
    }
}

struct SearchArrangingTests {
    /// `search3` listed "S.O.N.G." and "It's O.K." above the song actually called "K.".
    @Test func theExactTitleComesFirst() {
        var results = SearchResult3()
        results.song = [
            Song(id: "1", title: "S.O.N.G."), Song(id: "2", title: "It's O.K."),
            Song(id: "3", title: "S.T. Girl"), Song(id: "4", title: "K."),
        ]
        let arranged = SearchRanking.arranged(results, for: "k")
        #expect(arranged.songs.map(\.id) == ["4", "3", "1", "2"])
        guard case let .song(top) = SearchRanking.topResult(for: "k", in: arranged) else {
            Issue.record("expected a song"); return
        }
        #expect(top.id == "4")
    }

    /// The library's two folders overlap, so "All" found most songs twice.
    @Test func oneCopyOfEachRecording() {
        var first = Song(id: "a", title: "Nineteen Candles")
        first.artist = "Test Band Sixteen"
        var second = Song(id: "b", title: "Nineteen Candles")
        second.artist = "Test Band Sixteen"
        var other = Song(id: "c", title: "Nineteen Candles")
        other.artist = "Someone Else"
        var results = SearchResult3()
        results.song = [first, second, other]
        #expect(SearchRanking.arranged(results, for: "cigarettes").songs.map(\.id) == ["a", "c"])
    }

    /// The two folders hold many albums twice; every album list shows one of each, the
    /// first kept, and keeps different artists' albums of the same name apart.
    @Test func oneOfEachAlbum() {
        var a1 = Album(id: "1", name: "Album Q"); a1.artist = "Test Band Eight"
        var a2 = Album(id: "2", name: "Album Q"); a2.artist = "Test Band Eight"
        var other = Album(id: "3", name: "Album Q"); other.artist = "Someone Else"
        var singles = Album(id: "4", name: "Singles"); singles.artist = "A"
        var singles2 = Album(id: "5", name: "Singles"); singles2.artist = "B"
        #expect(SearchRanking.oneOfEach([a1, a2, other, singles, singles2]).map(\.id) == ["1", "3", "4", "5"])
    }

    @Test func addingKeepsTheTypedResultsFirstAndDropsRepeats() {
        var typed = SearchResult3()
        typed.song = [Song(id: "1", title: "One")]
        var corrected = SearchResult3()
        corrected.song = [Song(id: "2", title: "Two"), Song(id: "1", title: "One")]
        #expect(typed.adding(corrected).songs.map(\.id) == ["1", "2"])
    }
}
