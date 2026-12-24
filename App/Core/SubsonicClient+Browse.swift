import Foundation

extension SubsonicClient {
    func albums(
        type: AlbumSort = .newest,
        size: Int = 100,
        offset: Int = 0,
        scope: LibraryScope = .all,
        genre: String? = nil
    ) async throws -> [Album] {
        try await get(
            "getAlbumList2.view",
            query: [
                "genre": genre,
                "musicFolderId": scope.queryValue,
                "offset": String(offset),
                "size": String(size),
                "type": genre == nil ? type.rawValue : "byGenre",
            ],
            as: AlbumList2.self
        ).album ?? []
    }

    /// Three times as many are asked for, since an album's other copy can sit well down the
    /// server's list.
    func mostPlayedAlbums(size: Int, scope: LibraryScope = .all) async throws -> [Album] {
        let frequent = try await self.albums(type: .frequent, size: min(size * 3, 500), scope: scope)
        return Array(Charts.mergingCopies(frequent).prefix(size))
    }

    /// The server filters on the release year while the `year` each row carries is the original
    /// one, so a 1979 record reissued in 1995 comes back under the 1990s with "1979" on it: filtering
    /// again on `year` would drop it. `from < to` gives oldest first, reversed newest first.
    func albums(
        fromYear: Int,
        toYear: Int,
        size: Int = 100,
        offset: Int = 0,
        scope: LibraryScope = .all
    ) async throws -> [Album] {
        try await get(
            "getAlbumList2.view",
            query: [
                "fromYear": String(fromYear),
                "musicFolderId": scope.queryValue,
                "offset": String(offset),
                "size": String(size),
                "toYear": String(toYear),
                "type": "byYear",
            ],
            as: AlbumList2.self
        ).album ?? []
    }

    func albumDetail(id: String) async throws -> AlbumDetail {
        try await get("getAlbum.view", query: ["id": id], as: AlbumDetail.self)
    }

    func artists(scope: LibraryScope = .all) async throws -> [ArtistIndex] {
        try await get(
            "getArtists.view",
            query: ["musicFolderId": scope.queryValue],
            as: ArtistsRoot.self
        ).index ?? []
    }

    func folderIndexes(scope: LibraryScope = .all) async throws -> [ArtistIndex] {
        try await get(
            "getIndexes.view",
            query: ["musicFolderId": scope.queryValue],
            as: FolderIndexes.self
        ).index ?? []
    }

    func musicDirectory(id: String) async throws -> MusicDirectory {
        try await get("getMusicDirectory.view", query: ["id": id], as: MusicDirectory.self)
    }

    func artistDetail(id: String) async throws -> ArtistDetail {
        try await get("getArtist.view", query: ["id": id], as: ArtistDetail.self)
    }

    /// Subsonic has no "all songs by artist" call, and `getTopSongs` is Last.fm's global chart matched
    /// to local files by title: for one artist it found one of 67 tracks.
    func artistSongs(id: String) async throws -> [Song] {
        let detail = try await artistDetail(id: id)
        let ordered = detail.albums.sorted { ($0.year ?? 0) < ($1.year ?? 0) }
        guard !ordered.isEmpty else { return [] }

        var byAlbum: [String: [Song]] = [:]
        await withTaskGroup(of: (String, [Song]).self) { group in
            for album in ordered {
                group.addTask { [weak self] in
                    guard let self else { return (album.id, []) }
                    return (album.id, (try? await albumDetail(id: album.id))?.songs ?? [])
                }
            }
            for await (albumID, songs) in group {
                byAlbum[albumID] = songs
            }
        }

        return ordered.flatMap { byAlbum[$0.id] ?? [] }
    }

    func song(id: String) async throws -> Song {
        try await get("getSong.view", query: ["id": id], as: FetchedSong.self).song
    }

    /// The ids go in the address, and common proxies refuse one past 8 KiB: a hundred take up to 3.6.
    static let songsPerRequest = 100

    func songs(ids: [String]) async throws -> [Song] {
        try await ids.inBatches(of: Self.songsPerRequest) { batch in
            try await self.get(
                "getSongs.view",
                repeated: batch.map { URLQueryItem(name: "id", value: $0) },
                as: FetchedSongs.self
            ).song
        }
    }

    func topSongs(artist: String, count: Int = 5) async throws -> [Song] {
        try await get(
            "getTopSongs.view",
            query: ["artist": artist, "count": String(count)],
            as: TopSongs.self
        ).song ?? []
    }

    /// Playlists are not folder-scoped by the server, so this takes no scope.
    func playlists() async throws -> [Playlist] {
        try await get("getPlaylists.view", as: Playlists.self).playlist ?? []
    }

    func playlistDetail(id: String) async throws -> PlaylistDetail {
        try await get("getPlaylist.view", query: ["id": id], as: PlaylistDetail.self)
    }

    func genres(scope: LibraryScope = .all) async throws -> [Genre] {
        try await get(
            "getGenres.view",
            query: ["musicFolderId": scope.queryValue],
            as: Genres.self
        ).genre ?? []
    }

    func songsByGenre(
        _ genre: String,
        count: Int = 100,
        offset: Int = 0,
        scope: LibraryScope = .all
    ) async throws -> [Song] {
        try await get(
            "getSongsByGenre.view",
            query: [
                "count": String(count),
                "genre": genre,
                "musicFolderId": scope.queryValue,
                "offset": String(offset),
            ],
            as: SongsByGenre.self
        ).song ?? []
    }

    func starred(scope: LibraryScope = .all) async throws -> Starred2 {
        try await get(
            "getStarred2.view",
            query: ["musicFolderId": scope.queryValue],
            as: Starred2.self
        )
    }

    func randomSongs(
        size: Int = 50,
        genre: String? = nil,
        fromYear: Int? = nil,
        toYear: Int? = nil,
        scope: LibraryScope = .all
    ) async throws -> [Song] {
        try await get(
            "getRandomSongs.view",
            query: [
                "fromYear": fromYear.map(String.init),
                "genre": genre,
                "musicFolderId": scope.queryValue,
                "size": String(size),
                "toYear": toYear.map(String.init),
            ],
            as: RandomSongs.self
        ).song ?? []
    }

    func artistInfo(id: String, similarCount: Int = 20) async throws -> ArtistInfo {
        try await get(
            "getArtistInfo2.view",
            query: ["count": String(similarCount), "id": id],
            as: ArtistInfo.self
        )
    }

    func albumInfo(id: String) async throws -> AlbumInfo {
        try await get("getAlbumInfo2.view", query: ["id": id], as: AlbumInfo.self)
    }

    func search(
        query: String,
        artistCount: Int = 8,
        albumCount: Int = 12,
        songCount: Int = 30,
        artistOffset: Int = 0,
        albumOffset: Int = 0,
        songOffset: Int = 0,
        scope: LibraryScope = .all
    ) async throws -> SearchResult3 {
        try await get(
            "search3.view",
            query: [
                "albumCount": String(albumCount),
                "albumOffset": String(albumOffset),
                "artistCount": String(artistCount),
                "artistOffset": String(artistOffset),
                "musicFolderId": scope.queryValue,
                "query": query,
                "songCount": String(songCount),
                "songOffset": String(songOffset),
            ],
            as: SearchResult3.self
        )
    }

    func lyrics(songID: String) async throws -> [StructuredLyrics] {
        try await get(
            "getLyricsBySongId.view",
            query: ["id": songID],
            as: LyricsList.self
        ).structuredLyrics ?? []
    }

    /// Navidrome computes this itself -- no Last.fm key needed, unlike `getTopSongs`.
    /// Verified: a **song** id returns results, an **artist** id returns none, so this
    /// is seeded from a track rather than from an artist.
    func similarSongs(toSongID id: String, count: Int = 50) async throws -> [Song] {
        // A play with no song of its own (imported history, a video) has no id, which the server refuses.
        guard !id.isEmpty else { return [] }
        return try await get(
            "getSimilarSongs2.view",
            query: ["count": String(count), "id": id],
            as: SimilarSongs.self
        ).song ?? []
    }
}
