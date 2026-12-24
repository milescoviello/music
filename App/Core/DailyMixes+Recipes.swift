import Foundation

extension DailyMixes {
    /// `getTopSongs` returns only played songs, so this searches by artist name instead.
    func deepCuts(
        appState: AppState,
        artists: [String],
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        var pool: [Song] = []
        await withTaskGroup(of: [Song].self) { group in
            for artist in artists.prefix(4) {
                group.addTask { [client = appState.client] in
                    let found = try? await client.search(
                        query: artist, artistCount: 0, albumCount: 0, songCount: 60, scope: scope
                    )
                    return (found?.songs ?? []).filter {
                        $0.allTimePlays == 0
                            && $0.artist?.localizedCaseInsensitiveContains(artist) == true
                    }
                }
            }
            for await songs in group { pool += songs }
        }
        guard !pool.isEmpty else { return nil }

        var generator = MixEngine.DayRandom(day: day, salt: 4)
        let chosen = MixEngine.choose(
            from: pool, limit: 25, perArtist: 4,
            excluding: used, usedIdentities: identities, using: &generator
        )
        await Diagnostics.shared.record(
            "mixes", "deep cuts: \(pool.count) candidates, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "deep",
            title: "Deep Cuts",
            subtitle: "Unplayed, by artists you know",
            songs: chosen
        )
    }

    /// `getSimilarSongs2` needs a song id: for an artist id it returns nothing.
    func artistRadio(
        appState: AppState,
        artist: String,
        index: Int,
        context: Context,
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        let seeds = context.played
            .filter { MixEngine.artistKey($0.artist) == MixEngine.artistKey(artist) }
            .prefix(3)
            .compactMap(\.ids.first)
        if !seeds.isEmpty, let sonic = await appState.sonic.radio(seeds: Array(seeds), limit: 150, inBackground: true) {
            let pool = await appState.radio.keeping(sonic, in: scope)
            var generator = MixEngine.DayRandom(day: day, salt: UInt64(400 + index))
            let chosen = MixEngine.pickRadio(
                pool, affinity: context.affinity, limit: 25, perArtist: 3,
                excluding: used, usedIdentities: identities, using: &generator
            )
            await Diagnostics.shared.record(
                "mixes", "radio “\(artist)”: sonic, \(pool.count) candidates, \(chosen.count) chosen"
            )
            if chosen.count >= Self.minimumTracks {
                return Mix(
                    id: "radio-\(index)",
                    title: "\(artist) Radio",
                    subtitle: "Sounds like them, from what you play",
                    songs: chosen
                )
            }
        }

        let top = (try? await appState.client.topSongs(artist: artist, count: 4)) ?? []
        guard let seed = top.first else { return nil }

        // Neither call takes a folder: the seed may be the other library's copy, which is
        // fine for finding what sounds like it, but nothing from there goes in the mix.
        var pool = top
        pool += (try? await appState.client.similarSongs(toSongID: seed.id, count: 60)) ?? []
        pool = await appState.radio.keeping(pool, in: scope)
        guard pool.count > 4 else { return nil }

        var generator = MixEngine.DayRandom(day: day, salt: UInt64(400 + index))
        let chosen = MixEngine.choose(
            from: pool, limit: 25, perArtist: 3,
            excluding: used, usedIdentities: identities, using: &generator
        )
        await Diagnostics.shared.record(
            "mixes", "radio “\(artist)”: \(pool.count) candidates, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "radio-\(index)",
            title: "\(artist) Radio",
            subtitle: "And artists like them",
            songs: chosen
        )
    }

    /// Subsonic has no song-level year filter, so albums first. The server filters on the release
    /// year while rows print the original one, so a reissue can look out of place.
    func decadeMix(
        appState: AppState,
        decade: Int,
        index: Int,
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        let albums = (try? await appState.client.albums(
            fromYear: decade, toYear: decade + 9, size: 40, scope: scope
        )) ?? []
        guard !albums.isEmpty else { return nil }

        var generator = MixEngine.DayRandom(day: day, salt: UInt64(600 + index))
        var pool: [Song] = []
        let chosenAlbums = albums.shuffled(using: &generator).prefix(8)
        await withTaskGroup(of: [Song].self) { group in
            for album in chosenAlbums {
                group.addTask { [client = appState.client] in
                    (try? await client.albumDetail(id: album.id))?.songs ?? []
                }
            }
            for await songs in group {
                pool += songs
            }
        }
        guard !pool.isEmpty else { return nil }

        let chosen = MixEngine.choose(
            from: pool, limit: 25, perArtist: 2,
            excluding: used, usedIdentities: identities, using: &generator
        )
        await Diagnostics.shared.record(
            "mixes", "decade \(decade)s: \(albums.count) albums, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "decade-\(index)",
            title: "\(decade)s Mix",
            subtitle: "From your \(decade)s records",
            songs: chosen
        )
    }

    func freshAdditions(
        appState: AppState,
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        let albums = (try? await appState.client.albums(type: .newest, size: 10, scope: scope)) ?? []
        var pool: [Song] = []
        await withTaskGroup(of: [Song].self) { group in
            for album in albums.prefix(6) {
                group.addTask { [client = appState.client] in
                    (try? await client.albumDetail(id: album.id))?.songs ?? []
                }
            }
            for await songs in group {
                pool += songs.filter { $0.allTimePlays == 0 }
            }
        }
        guard !pool.isEmpty else { return nil }

        var generator = MixEngine.DayRandom(day: day, salt: 5)
        let chosen = MixEngine.choose(
            from: pool, limit: 25, perArtist: 6,
            excluding: used, usedIdentities: identities, using: &generator
        )
        await Diagnostics.shared.record(
            "mixes", "fresh: \(albums.count) new albums, \(pool.count) unplayed, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "fresh",
            title: "Fresh Additions",
            subtitle: "Recently added, not yet played",
            songs: chosen
        )
    }

    static let playedForHeavy = 40

    func heavyRotation(
        appState: AppState,
        played: [MixEngine.Played],
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        var generator = MixEngine.DayRandom(day: day, salt: 1)
        // A few spare: a copy may be missing from this library, or fail to load.
        let picked = MixEngine.pickPlayed(
            played, limit: 30, reach: 60, perArtist: 3,
            excludingIDs: used, excludingIdentities: identities, using: &generator
        )
        let chosen = Array(await songs(for: picked, in: scope, appState: appState).prefix(25))

        await Diagnostics.shared.record(
            "mixes", "heavy: \(played.count) played songs ranked, \(picked.count) picked, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks || (!used.isEmpty && !chosen.isEmpty) else { return nil }

        var artists: [String] = []
        for artist in chosen.compactMap(\.artist) where !artists.contains(artist) {
            artists.append(artist)
        }
        return Mix(
            id: "heavy",
            title: "Heavy Rotation",
            subtitle: artists.prefix(3).joined(separator: ", "),
            songs: chosen
        )
    }

    /// The plays may all be on the other library's copy, so in one library the copy is looked up:
    /// first among the copies already known, then by name.
    private func songs(
        for picked: [MixEngine.Played], in scope: LibraryScope, appState: AppState
    ) async -> [Song] {
        var copies: [String?] = picked.map { $0.ids.first }
        if let libraryID = scope.folderID {
            let inside = (try? await appState.native.songIDs(picked.flatMap(\.ids), inLibrary: libraryID)) ?? []
            copies = picked.map { entry in entry.ids.first(where: inside.contains) }
        }
        let ids = copies
        let client = appState.client
        let copied = await RequestLane.background.run { try? await client.songs(ids: ids.compactMap { $0 }) } ?? []
        let byID = Dictionary(copied.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })

        var found: [Int: Song] = [:]
        await withTaskGroup(of: (Int, Song?).self) { group in
            for (index, entry) in picked.enumerated() where ids[index] == nil {
                group.addTask {
                    await RequestLane.background.run {
                        let query = [entry.title, entry.artist ?? ""].joined(separator: " ")
                        let results = try? await client.search(
                            query: query, artistCount: 0, albumCount: 0, songCount: 8, scope: scope
                        )
                        let match = results?.songs.first { MixEngine.identity($0) == entry.identity }
                        return (index, match)
                    }
                }
            }
            for await (index, song) in group { found[index] = song }
        }
        return picked.indices.compactMap { index in ids[index].flatMap { byID[$0] } ?? found[index] }
    }

    func chartRotation(
        appState: AppState,
        artists: [String],
        recent: Set<String>,
        candidates: [Song],
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        guard !artists.isEmpty, !candidates.isEmpty else { return nil }

        var generator = MixEngine.DayRandom(day: day, salt: 1)
        // This week's listening goes to the back rather than being thrown out. Filtering
        // it out was the bug: the top artists are precisely the ones just played, so on an
        // active week the filter could take the pool below the minimum and the mix
        // vanished entirely — worse than showing a track heard on Tuesday.
        let ordered = candidates.filter { !recent.contains($0.id) }
            + candidates.filter { recent.contains($0.id) }
        let chosen = MixEngine.choose(
            from: ordered,
            limit: 25,
            perArtist: 3,
            excluding: used,
            usedIdentities: identities,
            using: &generator
        )

        await Diagnostics.shared.record(
            "mixes",
            "heavy: \(artists.count) artists, \(candidates.count) candidates, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "heavy",
            title: "Heavy Rotation",
            subtitle: artists.prefix(3).joined(separator: ", "),
            songs: chosen
        )
    }

    func genreMix(
        appState: AppState,
        genre: String,
        index: Int,
        unplayedOnly: Bool,
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        var pool = (try? await appState.client.songsByGenre(genre, count: 300, scope: scope)) ?? []
        guard !pool.isEmpty else {
            await Diagnostics.shared.record("mixes", "genre: “\(genre)” returned nothing")
            return nil
        }
        if unplayedOnly {
            pool = pool.filter { $0.allTimePlays == 0 }
        }

        var generator = MixEngine.DayRandom(day: day, salt: UInt64(200 + index))
        let chosen = MixEngine.choose(
            from: pool,
            limit: 25,
            perArtist: 2,
            excluding: used,
            usedIdentities: identities,
            using: &generator
        )
        await Diagnostics.shared.record(
            "mixes",
            "genre “\(genre)”\(unplayedOnly ? " (unheard)" : ""): \(pool.count) candidates, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "genre-\(index)",
            title: "\(genre) Mix",
            subtitle: "From your \(genre.lowercased()) corner",
            songs: chosen
        )
    }

    func newToYou(
        appState: AppState,
        samples: [MixEngine.Sample],
        scope: LibraryScope,
        day: Date,
        used: Set<String>,
        identities: Set<String>
    ) async -> Mix? {
        var pool: [Song] = []

        let seedIDs = await Task.detached(priority: .userInitiated) { Self.seeds(from: samples) }.value
        for seed in seedIDs {
            let similar = (try? await appState.client.similarSongs(toSongID: seed, count: 50)) ?? []
            pool += similar
        }
        pool = await appState.radio.keeping(pool.filter { $0.allTimePlays == 0 }, in: scope)

        // `getSimilarSongs2` gave 19 rows for a seed here, eleven of them unplayed, so
        // three seeds do not fill a mix on their own. Random songs do, and with 95% of the
        // library never played the filter barely costs anything.
        if pool.count < 25 {
            let random = (try? await appState.client.randomSongs(size: 200, scope: scope)) ?? []
            pool += random.filter { $0.allTimePlays == 0 }
        }
        guard !pool.isEmpty else {
            await Diagnostics.shared.record("mixes", "new: no never-played candidates came back")
            return nil
        }

        var generator = MixEngine.DayRandom(day: day, salt: 3)
        let chosen = MixEngine.choose(
            from: pool,
            limit: 25,
            perArtist: 2,
            excluding: used,
            usedIdentities: identities,
            using: &generator
        )
        await Diagnostics.shared.record(
            "mixes", "new: \(pool.count) unplayed candidates, \(chosen.count) chosen"
        )
        guard chosen.count >= Self.minimumTracks else { return nil }

        return Mix(
            id: "new",
            title: "New to You",
            subtitle: "Never played, from your own library",
            songs: chosen
        )
    }

    /// Song ids, not artist ids: `getSimilarSongs2` returns nothing for an artist id.
    nonisolated private static func seeds(from samples: [MixEngine.Sample]) -> [String] {
        var weights: [String: Double] = [:]
        for sample in samples where !sample.songID.isEmpty { weights[sample.songID, default: 0] += sample.weight }
        return MixEngine.ranked(weights, limit: 3)
    }
}
