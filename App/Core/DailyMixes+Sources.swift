import Foundation

extension DailyMixes {
    func samples(appState: AppState) async -> [MixEngine.Sample] {
        // The mixes are built once a day and kept, so they must not be built from a log
        // that, just after launch, has not been read yet.
        await appState.history.loaded()
        let plays = appState.history.plays
        var samples = await Task.detached(priority: .userInitiated) {
            plays.map { MixEngine.Sample(songID: $0.songID, artist: $0.artist, genre: $0.genre, at: $0.at) }
        }.value

        guard samples.count < 40 else { return samples }

        let counted = (try? await appState.native.mostPlayed(limit: 200)) ?? []
        samples += counted.compactMap { song in
            guard let artist = song.artist, let count = song.playCount, count > 0 else { return nil }
            return MixEngine.Sample(
                songID: song.id,
                artist: artist,
                genre: nil,
                // No play *events* to place, so the last play stands in for all of them.
                at: song.playDate ?? .now,
                weight: Double(count)
            )
        }
        return samples
    }

    func artistCandidates(appState: AppState, artists: [String], scope: LibraryScope) async -> [Song] {
        var candidates: [Song] = []
        await withTaskGroup(of: [Song].self) { group in
            for artist in artists {
                group.addTask { [client = appState.client, radio = appState.radio] in
                    // `getTopSongs` takes no folder, so the chart is cut to the library here.
                    var songs = await radio.keeping(
                        (try? await client.topSongs(artist: artist, count: 8)) ?? [], in: scope
                    )
                    // `getTopSongs` is Last.fm's global chart, and Navidrome matches it to
                    // local files by title — badly. One artist with 67 tracks here had one
                    // matched. A thin answer means poor matching, not an unknown artist.
                    if songs.count < 3 {
                        let extra = try? await client.search(query: artist, songCount: 12, scope: scope)
                        songs += (extra?.songs ?? []).filter { $0.artist == artist }
                    }
                    return songs
                }
            }
            for await songs in group { candidates += songs }
        }
        return candidates
    }

    func topGenres(
        appState: AppState,
        samples: [MixEngine.Sample],
        candidates: [Song],
        scope: LibraryScope,
        limit: Int
    ) async -> [String] {
        let scored = await Task.detached(priority: .userInitiated) {
            MixEngine.ranked(MixEngine.genreScores(samples), limit: limit)
        }.value
        if !scored.isEmpty { return scored }

        var counts: [String: Int] = [:]
        for genre in candidates.compactMap(\.mainGenre) where !genre.isEmpty {
            counts[genre, default: 0] += 1
        }
        let fromCandidates = counts
            .sorted { ($0.value, $1.key) > ($1.value, $0.key) }
            .prefix(limit)
            .map(\.key)
        if !fromCandidates.isEmpty { return fromCandidates }

        let genres = (try? await appState.client.genres(scope: scope)) ?? []
        return genres
            .sorted { ($0.songCount ?? 0) > ($1.songCount ?? 0) }
            .prefix(limit)
            .map(\.value)
    }
}
