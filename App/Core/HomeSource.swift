import Foundation

@MainActor
struct HomeSource {
    struct Saved {
        var played: [Album]?
        var added: [Album]?
        var frequent: [Album]?
        var starred: [Song]?
    }

    var saved: @MainActor () async -> Saved
    var played: @MainActor () async -> [Album]?
    var added: @MainActor () async -> [Album]?
    var frequent: @MainActor () async -> [Album]?
    var starred: @MainActor () async -> [Song]?
    var lastPlays: @MainActor () async -> [LastPlay]?
    var month: @MainActor () async -> [Album]
    var genre: @MainActor (String) async -> [Album]?
    var savedLibrary: @MainActor () async -> [Album]?
    var library: @MainActor () async -> [Album]?
    var filter: @MainActor () -> LibraryFilter?
}
