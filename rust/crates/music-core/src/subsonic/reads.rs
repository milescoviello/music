use super::*;

/// The ids go in the address, and common proxies refuse one past 8 KiB: a hundred take up to 3.6.
const SONGS_PER_REQUEST: usize = 100;

impl SubsonicClient {
    pub async fn albums(
        &self,
        sort: &str,
        size: i64,
        offset: i64,
        genre: Option<&str>,
    ) -> Result<Vec<crate::models::Album>, ClientError> {
        let type_ = if genre.is_some() { "byGenre" } else { sort };
        let result = self
            .get::<crate::models::AlbumList2>(
                "getAlbumList2.view",
                &[
                    ("genre".into(), genre.map(String::from)),
                    ("offset".into(), Some(offset.to_string())),
                    ("size".into(), Some(size.to_string())),
                    ("type".into(), Some(type_.to_string())),
                ],
                &[],
            )
            .await?;
        Ok(result.album.unwrap_or_default())
    }

    pub async fn album_detail(&self, id: &str) -> Result<crate::models::AlbumDetail, ClientError> {
        self.get("getAlbum.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    fn scoped(query: &mut Vec<(String, Option<String>)>, scope: &crate::cache::LibraryScope) {
        query.push(("musicFolderId".into(), scope.query_value()));
    }

    pub async fn music_folders(&self) -> Result<Vec<crate::models::MusicFolder>, ClientError> {
        Ok(self
            .get::<crate::models::MusicFolders>("getMusicFolders.view", &[], &[])
            .await?
            .music_folder
            .unwrap_or_default())
    }

    pub async fn albums_in(
        &self,
        sort: &str,
        size: i64,
        offset: i64,
        scope: &crate::cache::LibraryScope,
        genre: Option<&str>,
    ) -> Result<Vec<crate::models::Album>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("genre".into(), genre.map(String::from)),
            ("offset".into(), Some(offset.to_string())),
            ("size".into(), Some(size.to_string())),
            (
                "type".into(),
                Some(if genre.is_some() {
                    "byGenre".into()
                } else {
                    sort.to_string()
                }),
            ),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::AlbumList2>("getAlbumList2.view", &query, &[])
            .await?
            .album
            .unwrap_or_default())
    }

    pub async fn albums_by_year(
        &self,
        from: i64,
        to: i64,
        size: i64,
        offset: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::Album>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("fromYear".into(), Some(from.to_string())),
            ("offset".into(), Some(offset.to_string())),
            ("size".into(), Some(size.to_string())),
            ("toYear".into(), Some(to.to_string())),
            ("type".into(), Some("byYear".into())),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::AlbumList2>("getAlbumList2.view", &query, &[])
            .await?
            .album
            .unwrap_or_default())
    }

    pub async fn artists(
        &self,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::ArtistIndex>, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::ArtistsRoot>("getArtists.view", &query, &[])
            .await?
            .index
            .unwrap_or_default())
    }

    pub async fn folder_indexes(
        &self,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::ArtistIndex>, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::FolderIndexes>("getIndexes.view", &query, &[])
            .await?
            .index
            .unwrap_or_default())
    }

    pub async fn music_directory(&self, id: &str) -> Result<crate::models::MusicDirectory, ClientError> {
        self.get("getMusicDirectory.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn artist_detail(&self, id: &str) -> Result<crate::models::ArtistDetail, ClientError> {
        self.get("getArtist.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn artist_songs(&self, id: &str) -> Result<Vec<crate::models::Song>, ClientError> {
        let detail = self.artist_detail(id).await?;
        let mut albums = detail.albums().to_vec();
        albums.sort_by_key(|a| a.year.unwrap_or(0));
        let details = futures_util::future::join_all(albums.iter().map(|a| self.album_detail(&a.id))).await;
        Ok(details
            .into_iter()
            .flat_map(|d| d.map(|d| d.songs().to_vec()).unwrap_or_default())
            .collect())
    }

    pub async fn top_songs(&self, artist: &str, count: i64) -> Result<Vec<crate::models::Song>, ClientError> {
        let query = vec![
            ("artist".into(), Some(artist.to_string())),
            ("count".into(), Some(count.to_string())),
        ];
        Ok(self
            .get::<crate::models::TopSongs>("getTopSongs.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn playlists(&self) -> Result<Vec<crate::models::Playlist>, ClientError> {
        Ok(self
            .get::<crate::models::Playlists>("getPlaylists.view", &[], &[])
            .await?
            .playlist
            .unwrap_or_default())
    }

    pub async fn playlist_detail(&self, id: &str) -> Result<crate::models::PlaylistDetail, ClientError> {
        self.get("getPlaylist.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn genres(&self, scope: &crate::cache::LibraryScope) -> Result<Vec<crate::models::Genre>, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::Genres>("getGenres.view", &query, &[])
            .await?
            .genre
            .unwrap_or_default())
    }

    pub async fn songs_by_genre(
        &self,
        genre: &str,
        count: i64,
        offset: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::Song>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("count".into(), Some(count.to_string())),
            ("genre".into(), Some(genre.to_string())),
            ("offset".into(), Some(offset.to_string())),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::SongsByGenre>("getSongsByGenre.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn starred(&self, scope: &crate::cache::LibraryScope) -> Result<crate::models::Starred2, ClientError> {
        let mut query = Vec::new();
        Self::scoped(&mut query, scope);
        self.get("getStarred2.view", &query, &[]).await
    }

    pub async fn random_songs(
        &self,
        size: i64,
        genre: Option<&str>,
        from_year: Option<i64>,
        to_year: Option<i64>,
        scope: &crate::cache::LibraryScope,
    ) -> Result<Vec<crate::models::Song>, ClientError> {
        let mut query: Vec<(String, Option<String>)> = vec![
            ("fromYear".into(), from_year.map(|y| y.to_string())),
            ("genre".into(), genre.map(String::from)),
            ("size".into(), Some(size.to_string())),
            ("toYear".into(), to_year.map(|y| y.to_string())),
        ];
        Self::scoped(&mut query, scope);
        Ok(self
            .get::<crate::models::RandomSongs>("getRandomSongs.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn artist_info(&self, id: &str, similar_count: i64) -> Result<crate::models::ArtistInfo, ClientError> {
        let query = vec![
            ("count".into(), Some(similar_count.to_string())),
            ("id".into(), Some(id.to_string())),
        ];
        self.get("getArtistInfo2.view", &query, &[]).await
    }

    pub async fn album_info(&self, id: &str) -> Result<crate::models::AlbumInfo, ClientError> {
        self.get("getAlbumInfo2.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn lyrics(&self, song_id: &str) -> Result<Vec<crate::models::StructuredLyrics>, ClientError> {
        Ok(self
            .get::<crate::models::LyricsList>(
                "getLyricsBySongId.view",
                &[("id".into(), Some(song_id.to_string()))],
                &[],
            )
            .await?
            .structured_lyrics
            .unwrap_or_default())
    }

    pub async fn similar_songs(&self, id: &str, count: i64) -> Result<Vec<crate::models::Song>, ClientError> {
        if id.is_empty() {
            return Ok(Vec::new());
        }
        let query = vec![
            ("count".into(), Some(count.to_string())),
            ("id".into(), Some(id.to_string())),
        ];
        Ok(self
            .get::<crate::models::SimilarSongs>("getSimilarSongs2.view", &query, &[])
            .await?
            .song
            .unwrap_or_default())
    }

    pub async fn search(&self, query: &str) -> Result<crate::models::SearchResult3, ClientError> {
        self.search_in(query, 8, 12, 30, &crate::cache::LibraryScope::All).await
    }

    pub async fn search_in(
        &self,
        query: &str,
        artist_count: i64,
        album_count: i64,
        song_count: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<crate::models::SearchResult3, ClientError> {
        self.search_page(query, artist_count, album_count, song_count, 0, 0, 0, scope)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn search_page(
        &self,
        query: &str,
        artist_count: i64,
        album_count: i64,
        song_count: i64,
        artist_offset: i64,
        album_offset: i64,
        song_offset: i64,
        scope: &crate::cache::LibraryScope,
    ) -> Result<crate::models::SearchResult3, ClientError> {
        let mut q: Vec<(String, Option<String>)> = vec![
            ("albumCount".into(), Some(album_count.to_string())),
            ("albumOffset".into(), Some(album_offset.to_string())),
            ("artistCount".into(), Some(artist_count.to_string())),
            ("artistOffset".into(), Some(artist_offset.to_string())),
            ("query".into(), Some(query.to_string())),
            ("songCount".into(), Some(song_count.to_string())),
            ("songOffset".into(), Some(song_offset.to_string())),
        ];
        Self::scoped(&mut q, scope);
        self.get("search3.view", &q, &[]).await
    }

    pub async fn song(&self, id: &str) -> Result<crate::models::Song, ClientError> {
        let fetched = self
            .get::<FetchedSong>("getSong.view", &[("id".into(), Some(id.to_string()))], &[])
            .await?;
        Ok(fetched.song)
    }

    pub async fn songs(&self, ids: &[String]) -> Result<Vec<crate::models::Song>, ClientError> {
        let batches = ids.chunks(SONGS_PER_REQUEST).map(|batch| async move {
            let repeated: Vec<(String, String)> = batch.iter().map(|id| ("id".into(), id.clone())).collect();
            self.get::<FetchedSongs>("getSongs.view", &[], &repeated).await
        });
        let fetched = futures_util::future::try_join_all(batches).await?;
        Ok(fetched.into_iter().flat_map(|songs| songs.song).collect())
    }
}
