import Foundation

/// The part of the player's codec line after the format and the score, said the same way by
/// the player and the Now Playing widget.
enum PlayerDetails {
    /// "Downloaded · 12 plays · 3 of 40", each part only when it says something.
    static func line(downloaded: Bool, plays: Int, position: Int, queued: Int) -> [String] {
        var parts: [String] = []
        if downloaded { parts.append("Downloaded") }
        if plays > 0 { parts.append("\(plays) \(plays == 1 ? "play" : "plays")") }
        if queued > 1 { parts.append("\(position + 1) of \(queued)") }
        return parts
    }
}
