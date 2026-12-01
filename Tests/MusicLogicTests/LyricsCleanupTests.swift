import Foundation
import Testing

@testable import MusicLogic

struct LyricsCleanupTests {
    private func lines(_ values: String...) -> [LyricLine] {
        values.map { LyricLine(start: nil, value: $0) }
    }

    @Test func theSitesHeaderGoes() {
        let cleaned = LyricsCleanup.clean(lines("9 ContributorsPaper Moons Lyrics", "walkin' home slow", "under paper moons"))
        #expect(cleaned.map(\.value) == ["walkin' home slow", "under paper moons"])
    }

    @Test func aHeaderRunIntoTheFirstLineLeavesTheLine() {
        let cleaned = LyricsCleanup.clean(lines("3 ContributorsPaper Moons LyricsWalkin' home slow", "under paper moons"))
        #expect(cleaned.first?.value == "Walkin' home slow")
    }

    @Test func footersGo() {
        let cleaned = LyricsCleanup.clean(lines("first line", "You might also like", "last line12Embed"))
        #expect(cleaned.map(\.value) == ["first line", "last line"])
    }

    @Test func anAlbumPageIsNoLyrics() {
        let page = lines("7 ContributorsAlbum History LyricsDon't hesitate and leave EP/album suggestions",
                         "Discographies: will.i.am, Kekra, Eason Chan")
        #expect(LyricsCleanup.clean(page).isEmpty)
        let set = StructuredLyrics(synced: false, line: page)
        #expect(set.cleaned == nil)
        #expect(StructuredLyrics.shown(from: [set]) == nil)
    }

    @Test func ordinaryLyricsAreLeftAlone() {
        let words = lines("Contributors to the cause", "we embed it in our hearts", "Embedded")
        #expect(LyricsCleanup.clean(words) == words)
    }

    @Test func timingIsKept() {
        let timed = [LyricLine(start: 0, value: "5 ContributorsSong Lyrics"), LyricLine(start: 1200, value: "the first words")]
        #expect(LyricsCleanup.clean(timed) == [LyricLine(start: 1200, value: "the first words")])
    }
}
