import Foundation

/// What Stats works out from the play log past its own figures: lately (On Repeat, On the Rise,
/// Cooling Off, New to You) and the years side by side. Worked out once per log, off the main
/// thread, by `StatsView`, which is always on screen; a section that is empty has nothing to run on.
struct StatsInsights: Sendable {
    var onRepeat: [ChartRow] = []
    var rising: [ListeningInsights.Mover] = []
    var cooling: [ListeningInsights.Mover] = []
    var discoveries: [ListeningInsights.Discovery] = []
    var discoveryCount = 0
    var eras: [ListeningInsights.Era] = []

    static func of(_ plays: [ListeningHistory.Play]) -> StatsInsights {
        let chart = plays.map(\.chartPlay)
        let movers = ListeningInsights.movers(chart)
        let found = ListeningInsights.newArtists(chart)
        return StatsInsights(onRepeat: ListeningInsights.onRepeat(chart), rising: movers.rising, cooling: movers.cooling,
                             discoveries: found.artists, discoveryCount: found.count, eras: ListeningInsights.eras(chart))
    }
}

/// The same against the library's album list: the decades, and how much of it has been heard.
struct LibraryInsights: Sendable {
    var decades: [ListeningInsights.Decade] = []
    var undated = 0
    var explored = ListeningInsights.Explored()

    static func of(_ plays: [ListeningHistory.Play], albums: [Album]) -> LibraryInsights {
        let chart = plays.map(\.chartPlay)
        let decades = ListeningInsights.decades(chart, albums: albums)
        return LibraryInsights(decades: decades.decades, undated: decades.unknown, explored: ListeningInsights.explored(chart, albums: albums))
    }
}
