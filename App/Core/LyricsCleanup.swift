import Foundation

/// What a lyrics site's page leaves in a file's lyrics tag when a tagger copies all of it:
/// "9 ContributorsMiss Ann Lyrics" before the first line, "You might also like" and
/// "12Embed" through and after them -- and, for an instrumental, the site's whole album page
/// ("Album History", "Discographies: will.i.am, Kekra, …") saved as its words. Found 12-01:
/// 34 songs with the header, 6 instrumentals with a page; the files are left as they are,
/// and this is how every screen reads them.
enum LyricsCleanup {
    /// The lines with the page taken out; empty when there were no lyrics in it at all.
    static func clean(_ lines: [LyricLine]) -> [LyricLine] {
        let text = lines.map(\.value).joined(separator: "\n")
        if isPage(text) { return [] }
        var kept: [LyricLine] = []
        for (index, line) in lines.enumerated() {
            var value = line.value
            if index == 0 { value = withoutHeader(value) }
            value = withoutFooter(value)
            // A line that was nothing but a header or a footer goes.
            if value.trimmingCharacters(in: .whitespaces).isEmpty, !line.value.trimmingCharacters(in: .whitespaces).isEmpty {
                continue
            }
            kept.append(LyricLine(start: line.start, value: value))
        }
        return kept
    }

    /// "9 ContributorsMiss Ann Lyrics" (and what such a header runs into), at the start.
    static func withoutHeader(_ line: String) -> String {
        guard let contributors = line.range(of: #"^\s*\d+\s*Contributors?"#, options: .regularExpression) else { return line }
        let rest = line[contributors.upperBound...]
        // The page title ends at its first "Lyrics"; what follows on the same line is the song.
        if let title = rest.range(of: "Lyrics") {
            return String(rest[title.upperBound...]).trimmingCharacters(in: .whitespaces)
        }
        return ""
    }

    /// "You might also like" run into a line, and "12Embed" at the very end.
    static func withoutFooter(_ line: String) -> String {
        var value = line.replacingOccurrences(of: "You might also like", with: "")
        if let embed = value.range(of: #"(\d+Embed|^Embed)\s*$"#, options: .regularExpression) {
            value.removeSubrange(embed)
        }
        return value
    }

    /// A site's album or artist page rather than a song's words.
    static func isPage(_ text: String) -> Bool {
        let markers = ["Discographies:", "Album History", "Don't hesitate and leave EP/album suggestions"]
        return markers.contains { text.contains($0) }
    }
}

extension StructuredLyrics {
    /// This set as it should be shown (`LyricsCleanup`); nil when nothing in it is lyrics.
    var cleaned: StructuredLyrics? {
        var copy = self
        copy.line = LyricsCleanup.clean(lines)
        return copy.lines.isEmpty ? nil : copy
    }
}
