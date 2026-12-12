//! An album, an artist and a playlist, as the terminal draws them.

use super::*;

pub(super) async fn album(app: &Arc<App>, id: &str) -> Value {
    let client = app.tasks_client();
    let route = Route::of(&["album", id], &[]).text();
    let key = format!("album/{id}");
    let fetch_id = id.to_string();
    let cached_client = client.clone();
    let Some(detail) = app
        .cached(&key, move || {
            let client = cached_client.clone();
            let id = fetch_id.clone();
            async move { client.album_detail(&id).await.map_err(|error| error.message()) }
        })
        .await
    else {
        return empty(
            page(&route, "Couldn't Load This Album"),
            "It could not be loaded, and there is no saved copy.",
        );
    };
    let songs = detail.songs();
    local_play::remember(songs.clone(), &key);
    let mut subtitle = Vec::new();
    if let Some(artist) = &detail.artist {
        subtitle.push(artist.clone());
    }
    if let Some(year) = detail.year.filter(|year| *year > 0) {
        subtitle.push(year.to_string());
    }
    if let Some(count) = detail.song_count {
        subtitle.push(if count == 1 {
            "1 song".to_string()
        } else {
            format!("{count} songs")
        });
    }
    if let Some(seconds) = duration(detail.duration) {
        subtitle.push(seconds);
    }
    let mut page = page(&route, &detail.name);
    if !subtitle.is_empty() {
        set(&mut page, "subtitle", json!(subtitle.join(" · ")));
    }
    set(&mut page, "art", json!(detail.cover_art.clone().unwrap_or_default()));
    page["item"] = json!({
        "kind": "album", "id": id, "title": detail.name, "artist": detail.artist,
        "artistID": detail.artist_id, "albumID": id, "art": detail.cover_art,
    });
    let starred = app.user_state.is_starred_id(id, detail.starred.is_some());
    let mut favourite = action(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "album", "id": id, "on": !starred }),
    );
    favourite["checked"] = json!(starred);
    let mut actions = vec![
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action("Start Radio", "albumRadio", json!({ "album": id })),
        favourite,
    ];
    actions.extend(crate::local_menus::download_actions(app, &songs, id, &detail.name));
    actions.push(action(
        "Rate and Note",
        "open",
        json!({ "route": Route::of(&["rate", "album", id], &[]).text() }),
    ));
    actions.push(action(
        "Rank Its Songs",
        "open",
        json!({ "route": Route::of(&["rank"], &[("album", id)]).text() }),
    ));
    if let (Some(artist_id), Some(artist)) = (&detail.artist_id, &detail.artist) {
        let mut go = action(
            "Go to Artist",
            "open",
            json!({ "route": Route::of(&["artist", artist_id], &[]).text() }),
        );
        go["prompt"] = json!(artist);
        actions.push(go);
    }
    page["actions"] = json!(actions);

    // The songs, by disc when there is more than one.
    let shows_artist = songs
        .iter()
        .any(|song| song.artist.as_deref() != detail.artist.as_deref());
    let rows = song_rows(app, &songs, &key, true, false, shows_artist);
    let mut discs: Vec<(i64, Vec<Value>)> = Vec::new();
    for (index, song) in songs.iter().enumerate() {
        let disc = song.disc_number.unwrap_or(1);
        match discs.last_mut() {
            Some((number, disc_rows)) if *number == disc => disc_rows.push(rows[index].clone()),
            _ => discs.push((disc, vec![rows[index].clone()])),
        }
    }
    let mut sections = Vec::new();
    if discs.len() > 1 {
        for (number, rows) in discs {
            sections.push(json!({ "title": format!("Disc {number}"), "rows": rows }));
        }
    } else {
        sections.push(json!({ "rows": rows }));
    }

    // The side panels: details, the score, sonically similar, about.
    let mut facts = Vec::new();
    if let Some(first) = songs.first()
        && let Some(suffix) = first.suffix.as_ref().map(|suffix| suffix.to_uppercase())
    {
        let mut format = suffix;
        if let (Some(depth), Some(rate)) = (first.bit_depth, first.sampling_rate) {
            if depth > 0 && rate > 0 {
                let thousandths = rate % 1000;
                format += &format!(
                    " · {}{}/{}",
                    rate / 1000,
                    if thousandths == 0 {
                        String::new()
                    } else {
                        format!(".{}", thousandths / 100)
                    },
                    depth
                );
            }
        } else if let Some(bit_rate) = first.bit_rate {
            format += &format!(" · {bit_rate} kbps");
        }
        facts.push(json!({ "title": "Format", "detail": format }));
    }
    if let Some(genre) = &detail.genre {
        facts.push(json!({ "title": "Genre", "detail": genre, "open": Route::of(&["genre", genre], &[]).text() }));
    }
    if let Some(labels) = &detail.record_labels {
        let names: Vec<&str> = labels.iter().map(|label| label.name.as_str()).collect();
        if !names.is_empty() {
            facts.push(json!({ "title": "Label", "detail": names.join(", ") }));
        }
    }
    if let Some(date) = detail
        .original_release_date
        .as_ref()
        .and_then(|date| date.spelled_out())
        .or_else(|| detail.release_date.as_ref().and_then(|date| date.spelled_out()))
    {
        facts.push(json!({ "title": "Released", "detail": date }));
    }
    let plays = crate::play_counts::album_named(&detail.name, detail.artist.as_deref(), detail.play_count);
    if plays > 0 {
        facts.push(json!({ "title": "Plays", "detail": plays.to_string() }));
    }
    let item =
        crate::opinions::Item::album_ref(id, &detail.name, detail.artist.as_deref(), detail.cover_art.as_deref());
    if let Some(score) = app.opinions.score_of(app, &item, detail.user_rating.unwrap_or(0)) {
        let mut row = json!({
            "title": "Your Score",
            "detail": score.text(),
            "open": Route::of(&["rate", "album", id], &[]).text(),
        });
        row["marks"] = json!([if score.basis == crate::opinions::Basis::Yours {
            "yours"
        } else {
            "guess"
        }]);
        facts.push(row);
    } else {
        facts.push(
            json!({ "title": "Your Score", "detail": "Rate", "open": Route::of(&["rate", "album", id], &[]).text() }),
        );
    }
    if let Some(note) = app.opinions.note(&item) {
        facts.push(json!({ "title": "Your Note", "subtitle": note }));
    }
    sections.push(json!({ "title": "Details", "style": "facts", "rows": facts }));

    if let Some(artist_id) = &detail.artist_id
        && let Ok(artist) = client.artist_detail(artist_id).await
    {
        let artist = crate::station_service::artist_in_scope(app, artist, &app.library_scope()).await;
        let here = Album {
            id: id.to_string(),
            name: detail.name.clone(),
            ..Default::default()
        };
        let more = music_core::search::SearchRanking::more_by(&artist.album.unwrap_or_default(), &here);
        if !more.is_empty() {
            sections.push(json!({
                "title": format!("More by {}", detail.artist.as_deref().unwrap_or("")),
                "style": "shelf",
                "rows": more.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
            }));
        }
    }
    // The album's other copies in the other library, as the service's one answer says.
    if let Some(list) = duplicates(app).await
        && let Some(pair) = list
            .iter()
            .find(|pair| pair.copies.iter().any(|copy| copy.album_id == id))
    {
        let others: Vec<Album> = pair
            .copies
            .iter()
            .filter(|copy| copy.album_id != id)
            .map(|copy| Album {
                id: copy.album_id.clone(),
                name: copy.name.clone(),
                artist: Some(copy.artist.clone()),
                ..Default::default()
            })
            .collect();
        if !others.is_empty() {
            sections.push(json!({ "title": "Other Copies", "rows": others.iter().map(|album| album_row(app, album)).collect::<Vec<_>>() }));
        }
    }
    if let Some(similar) = app.sonic.similar_albums_with_singles(app, id, 6).await
        && !similar.is_empty()
    {
        let singles: Vec<Song> = similar.iter().filter_map(|(_, single)| single.clone()).collect();
        let similar_key = format!("{key}/similar");
        local_play::remember(singles.clone(), &similar_key);
        let rows: Vec<Value> = similar
            .iter()
            .take(5)
            .map(|(album, single)| {
                let mut row = album_row(app, album);
                if let Some(single) = single
                    && let Some(index) = singles.iter().position(|song| song.id == single.id)
                {
                    row.as_object_mut().unwrap().remove("open");
                    row["do"] = action(
                        "Play",
                        "playList",
                        json!({ "list": similar_key, "index": index, "only": true }),
                    );
                }
                row
            })
            .collect();
        sections.push(json!({ "title": "Sonically Similar", "rows": rows }));
    }
    if let Ok(info) = client.album_info(id).await
        && let Some(notes) = info.plain_notes()
        && !notes.is_empty()
    {
        sections.push(json!({ "title": "About This Album", "style": "text", "text": notes }));
    }
    page["sections"] = json!(sections);
    page
}

pub(super) async fn artist(app: &Arc<App>, id: &str, all: bool) -> Value {
    let client = app.tasks_client();
    let route = Route::of(&["artist", id], &[]).text();
    let key = format!("artist/{id}");
    let fetch_id = id.to_string();
    let songs_key = format!("artist-songs/{id}");
    let fetch_id2 = id.to_string();
    let detail_client = client.clone();
    let Some(detail) = app
        .cached(&key, move || {
            let client = detail_client.clone();
            let id = fetch_id.clone();
            async move { client.artist_detail(&id).await.map_err(|error| error.message()) }
        })
        .await
    else {
        return empty(
            page(&route, "Artist"),
            "It could not be loaded, and there is no saved copy.",
        );
    };
    let songs_client = client.clone();
    let catalogue: Vec<Song> = app
        .cached(&songs_key, move || {
            let client = songs_client.clone();
            let id = fetch_id2.clone();
            async move { client.artist_songs(&id).await.map_err(|error| error.message()) }
        })
        .await
        .unwrap_or_default();
    // An artist in both libraries: their page as the library chosen holds it.
    let scope = app.library_scope();
    let catalogue = crate::station_service::keeping(app, catalogue, &scope).await;
    let detail = crate::station_service::artist_in_scope(app, detail, &scope).await;
    local_play::remember(catalogue.clone(), &key);
    let chart = crate::station_service::keeping(
        app,
        client.top_songs(&detail.name, 50).await.unwrap_or_default(),
        &scope,
    )
    .await;
    let info = client.artist_info(id, 15).await.ok();
    let sonically = app.sonic.similar_artists(app, id, 10).await.unwrap_or_default();
    let albums = detail.album.unwrap_or_default();
    let mut page = page(&route, &detail.name);
    if let Some(count) = detail.album_count {
        set(
            &mut page,
            "subtitle",
            json!(if count == 1 {
                "1 album".to_string()
            } else {
                format!("{count} albums")
            }),
        );
    }
    set(&mut page, "art", json!(detail.cover_art.clone().unwrap_or_default()));
    page["item"] = json!({ "kind": "artist", "id": id, "title": detail.name, "artistID": id, "art": detail.cover_art });
    let starred = app.user_state.is_starred_id(id, detail.starred.is_some());
    let mut favourite = action(
        if starred { "Remove Favourite" } else { "Favourite" },
        "favourite",
        json!({ "kind": "artist", "id": id, "on": !starred }),
    );
    favourite["checked"] = json!(starred);
    page["actions"] = json!([
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action(
            "Start Artist Radio",
            "artistRadio",
            json!({ "artist": id, "name": detail.name })
        ),
        favourite,
        action(
            "Rate and Note",
            "open",
            json!({ "route": Route::of(&["rate", "artist", id], &[]).text() })
        ),
        action(
            "Rank Their Songs",
            "open",
            json!({ "route": Route::of(&["rank"], &[("artist", id)]).text() })
        ),
    ]);
    let mut sections = Vec::new();
    let top = LibraryFacets::popular(&chart, &catalogue);
    if !top.is_empty() {
        let shown: Vec<Song> = if all {
            top.clone()
        } else {
            top.iter().take(5).cloned().collect()
        };
        let mut section =
            json!({ "title": "Top Songs", "rows": song_rows(app, &shown, &format!("{key}/top"), false, true, true) });
        if top.len() > shown.len() {
            section["more"] = json!(Route::of(&["artist", id], &[("songs", "all")]).text());
        }
        sections.push(section);
    }
    for (kind, group) in LibraryFacets::by_release_kind(&albums) {
        sections.push(json!({
            "title": kind.title(),
            "style": "shelf",
            "rows": group.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
        }));
    }
    if let Ok(found) = client.search(&detail.name).await {
        let excluding: HashSet<String> = albums.iter().map(|album| album.id.clone()).collect();
        let appears = LibraryFacets::appears_on(&found.song.unwrap_or_default(), id, &excluding);
        if !appears.is_empty() {
            sections.push(json!({
                "title": "Appears On",
                "style": "shelf",
                "rows": appears.iter().map(|album| album_row(app, album)).collect::<Vec<_>>(),
            }));
        }
    }
    let item = crate::opinions::Item::artist(id, &detail.name, detail.cover_art.as_deref());
    if let Some(score) = app.opinions.score_of(app, &item, 0) {
        let mut row = json!({
            "title": "Your Score",
            "detail": score.text(),
            "open": Route::of(&["rate", "artist", id], &[]).text(),
        });
        row["marks"] = json!([if score.basis == crate::opinions::Basis::Yours {
            "yours"
        } else {
            "guess"
        }]);
        sections.push(json!({ "title": "Your Score", "style": "facts", "rows": [row] }));
    }
    if let Some(info) = &info {
        let similar: Vec<Artist> = info
            .similar_artists()
            .iter()
            .filter(|artist| !artist.id.is_empty())
            .cloned()
            .collect();
        if !similar.is_empty() {
            sections.push(json!({ "title": "Similar Artists", "rows": similar.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>() }));
        }
        if let Some(biography) = info.plain_biography()
            && !biography.is_empty()
        {
            sections.push(json!({ "title": "About", "style": "text", "text": biography }));
        }
    }
    if !sonically.is_empty() {
        sections.push(json!({ "title": "Sonically Similar", "rows": sonically.iter().map(|artist| artist_row(app, artist)).collect::<Vec<_>>() }));
    }
    page["sections"] = json!(sections);
    page
}

pub(super) async fn playlist(app: &Arc<App>, id: &str) -> Value {
    let client = app.tasks_client();
    let route = Route::of(&["playlist", id], &[]).text();
    let Ok(detail) = client.playlist_detail(id).await else {
        return empty(
            page(&route, "Playlist"),
            "It could not be loaded, and there is no saved copy.",
        );
    };
    let songs = detail.entry.unwrap_or_default();
    let key = format!("playlist/{id}");
    local_play::remember(songs.clone(), &key);
    let mut subtitle = Vec::new();
    if let Some(comment) = detail.comment.filter(|comment| !comment.is_empty()) {
        subtitle.push(comment);
    }
    subtitle.push(if songs.len() == 1 {
        "1 song".to_string()
    } else {
        format!("{} songs", songs.len())
    });
    if let Some(seconds) = duration(detail.duration) {
        subtitle.push(seconds);
    }
    let mut page = page(&route, &detail.name);
    if !subtitle.is_empty() {
        set(&mut page, "subtitle", json!(subtitle.join(" · ")));
    }
    set(&mut page, "art", json!(detail.cover_art.clone().unwrap_or_default()));
    page["item"] = json!({ "kind": "playlist", "id": id, "title": detail.name, "art": detail.cover_art });
    let pinned = app.pinned_playlists().contains(&id.to_string());
    let mut actions = vec![
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action("Start Radio", "listRadio", json!({ "list": key, "name": detail.name })),
    ];
    actions.extend(crate::local_menus::download_actions(
        app,
        &songs,
        &format!("playlist-{id}"),
        &detail.name,
    ));
    actions.push(action(
        if pinned { "Unpin" } else { "Pin to Top" },
        "pinPlaylist",
        json!({ "id": id, "on": !pinned }),
    ));
    actions.push(action_asked(
        "Rename",
        "renamePlaylist",
        json!({ "id": id }),
        "text",
        "Name",
    ));
    actions.push(action_asked(
        "Description",
        "describePlaylist",
        json!({ "id": id }),
        "text",
        "Description",
    ));
    actions.push(action_asked(
        "Choose Cover",
        "playlistCover",
        json!({ "id": id }),
        "path",
        "Image file",
    ));
    actions.push(action(
        "Remove Cover",
        "playlistCover",
        json!({ "id": id, "remove": true }),
    ));
    actions.push(action_confirmed(
        "Delete Playlist",
        "deletePlaylist",
        json!({ "id": id }),
        &format!("Delete {}? The songs stay in your library.", detail.name),
        true,
    ));
    page["actions"] = json!(actions);
    let mut rows = song_rows(app, &songs, &key, false, true, true);
    for (index, song) in songs.iter().enumerate() {
        if let Some(row) = rows.get_mut(index)
            && let Some(item) = row.get_mut("item").and_then(|item| item.as_object_mut())
        {
            item.insert("albumID".into(), json!(song.album_id));
        }
    }
    page["sections"] = json!([{ "rows": rows }]);
    if songs.is_empty() {
        page = empty(page, "This playlist is empty.");
    }
    page
}
