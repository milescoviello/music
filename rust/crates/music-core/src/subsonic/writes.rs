use super::*;

impl SubsonicClient {
    pub async fn scrobble(&self, id: &str, submission: bool, listened_at_ms: Option<i64>) -> Result<(), ClientError> {
        self.perform(
            "scrobble.view",
            &[
                ("id".into(), Some(id.to_string())),
                ("submission".into(), Some(submission.to_string())),
                ("time".into(), listened_at_ms.map(|t| t.to_string())),
            ],
            &[],
        )
        .await
    }

    pub async fn star(&self, id: &str, kind: StarKind) -> Result<(), ClientError> {
        self.perform(
            "star.view",
            &[(kind.parameter().to_string(), Some(id.to_string()))],
            &[],
        )
        .await
    }

    pub async fn unstar(&self, id: &str, kind: StarKind) -> Result<(), ClientError> {
        self.perform_unstar(&[(kind.parameter().to_string(), Some(id.to_string()))])
            .await
    }

    async fn perform_unstar(&self, query: &[(String, Option<String>)]) -> Result<(), ClientError> {
        self.perform("unstar.view", query, &[]).await
    }

    pub async fn set_rating(&self, id: &str, rating: i64) -> Result<(), ClientError> {
        self.perform(
            "setRating.view",
            &[
                ("id".into(), Some(id.to_string())),
                ("rating".into(), Some(rating.to_string())),
            ],
            &[],
        )
        .await
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        song_ids: &[String],
    ) -> Result<crate::models::Playlist, ClientError> {
        let repeated: Vec<(String, String)> = song_ids.iter().map(|id| ("songId".to_string(), id.clone())).collect();
        let created = self
            .get::<CreatedPlaylist>(
                "createPlaylist.view",
                &[("name".into(), Some(name.to_string()))],
                &repeated,
            )
            .await?;
        Ok(created.playlist)
    }

    pub async fn add_to_playlist(&self, id: &str, song_ids: &[String]) -> Result<(), ClientError> {
        if song_ids.is_empty() {
            return Ok(());
        }
        let repeated: Vec<(String, String)> = song_ids
            .iter()
            .map(|song| ("songIdToAdd".to_string(), song.clone()))
            .collect();
        self.perform(
            "updatePlaylist.view",
            &[("playlistId".into(), Some(id.to_string()))],
            &repeated,
        )
        .await
    }

    pub async fn remove_from_playlist(&self, id: &str, indices: &[i64]) -> Result<(), ClientError> {
        if indices.is_empty() {
            return Ok(());
        }
        let repeated: Vec<(String, String)> = indices
            .iter()
            .map(|i| ("songIndexToRemove".to_string(), i.to_string()))
            .collect();
        self.perform(
            "updatePlaylist.view",
            &[("playlistId".into(), Some(id.to_string()))],
            &repeated,
        )
        .await
    }

    pub async fn rename_playlist(&self, id: &str, name: &str, comment: Option<&str>) -> Result<(), ClientError> {
        self.perform(
            "updatePlaylist.view",
            &[
                ("playlistId".into(), Some(id.to_string())),
                ("name".into(), Some(name.to_string())),
                ("comment".into(), comment.map(String::from)),
            ],
            &[],
        )
        .await
    }

    pub async fn delete_playlist(&self, id: &str) -> Result<(), ClientError> {
        self.perform("deletePlaylist.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn saved_queue(&self) -> Result<crate::models::SavedQueue, ClientError> {
        self.get("getPlayQueue.view", &[], &[]).await
    }

    pub async fn save_queue(
        &self,
        song_ids: &[String],
        current_id: Option<&str>,
        position_milliseconds: i64,
        client: &str,
    ) -> Result<(), ClientError> {
        if song_ids.is_empty() {
            return Ok(());
        }
        let repeated: Vec<(String, String)> = song_ids.iter().map(|id| ("id".to_string(), id.clone())).collect();
        let data = self
            .post(
                "savePlayQueue.view",
                &[
                    ("current".into(), current_id.map(String::from)),
                    ("position".into(), Some(position_milliseconds.max(0).to_string())),
                ],
                &repeated,
                client,
            )
            .await?;
        self.status(&data, "savePlayQueue.view").await?;
        Ok(())
    }

    pub async fn bookmarks(&self) -> Result<Vec<crate::models::Bookmark>, ClientError> {
        Ok(self
            .get::<crate::models::BookmarkList>("getBookmarks.view", &[], &[])
            .await?
            .bookmark
            .unwrap_or_default())
    }

    pub async fn create_bookmark(
        &self,
        id: &str,
        position_milliseconds: i64,
        comment: Option<&str>,
    ) -> Result<(), ClientError> {
        self.perform(
            "createBookmark.view",
            &[
                ("comment".into(), comment.map(String::from)),
                ("id".into(), Some(id.to_string())),
                ("position".into(), Some(position_milliseconds.max(0).to_string())),
            ],
            &[],
        )
        .await
    }

    pub async fn delete_bookmark(&self, id: &str) -> Result<(), ClientError> {
        self.perform("deleteBookmark.view", &[("id".into(), Some(id.to_string()))], &[])
            .await
    }

    pub async fn now_playing(&self) -> Result<Vec<crate::models::NowPlayingEntry>, ClientError> {
        Ok(self
            .get::<crate::models::NowPlayingList>("getNowPlaying.view", &[], &[])
            .await?
            .entry
            .unwrap_or_default())
    }

    pub async fn scan_status(&self) -> Result<crate::models::ScanStatus, ClientError> {
        self.get("getScanStatus.view", &[], &[]).await
    }

    pub async fn start_scan(&self) -> Result<crate::models::ScanStatus, ClientError> {
        self.get("startScan.view", &[], &[]).await
    }
}

#[derive(serde::Deserialize)]
pub struct CreatedPlaylist {
    #[serde(flatten)]
    pub playlist: crate::models::Playlist,
}

impl crate::models::PayloadKeyed for CreatedPlaylist {
    const PAYLOAD_KEY: &'static str = "playlist";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarKind {
    Song,
    Album,
    Artist,
}

impl StarKind {
    pub fn parameter_name(&self) -> &'static str {
        match self {
            StarKind::Song => "song",
            StarKind::Album => "album",
            StarKind::Artist => "artist",
        }
    }

    pub fn parameter(&self) -> &'static str {
        match self {
            StarKind::Song => "id",
            StarKind::Album => "albumId",
            StarKind::Artist => "artistId",
        }
    }
}
