//! Read-only calls against a real server, to check every answer decodes. Prints counts only.
//! `MUSIC_URL=... MUSIC_USER=... MUSIC_PASS=... cargo run --example live_reads`
use music_core::cache::LibraryScope;
use music_core::subsonic::{Credentials, SubsonicClient};

#[tokio::main]
async fn main() {
    let url = std::env::var("MUSIC_URL").expect("MUSIC_URL");
    let credentials = Credentials {
        base_url: url.parse().expect("an address"),
        username: std::env::var("MUSIC_USER").expect("MUSIC_USER"),
        password: std::env::var("MUSIC_PASS").expect("MUSIC_PASS"),
    };
    let mut client = SubsonicClient::new();
    client.configure(Some(credentials));
    let all = LibraryScope::All;
    let report = |what: &str, r: Result<String, String>| match r {
        Ok(s) => println!("ok   {what}: {s}"),
        Err(e) => println!("FAIL {what}: {e}"),
    };
    report(
        "music folders",
        client
            .music_folders()
            .await
            .map(|v| format!("{}", v.len()))
            .map_err(|e| e.to_string()),
    );
    let playlists = client.playlists().await;
    report(
        "playlists",
        playlists
            .as_ref()
            .map(|v| format!("{}", v.len()))
            .map_err(|e| e.to_string()),
    );
    report(
        "artists",
        client
            .artists(&all)
            .await
            .map(|v| {
                format!(
                    "{} index groups, {} artists",
                    v.len(),
                    v.iter()
                        .map(|i| i.artist.as_ref().map(|a| a.len()).unwrap_or(0))
                        .sum::<usize>()
                )
            })
            .map_err(|e| e.to_string()),
    );
    report(
        "genres",
        client
            .genres(&all)
            .await
            .map(|v| format!("{}", v.len()))
            .map_err(|e| e.to_string()),
    );
    report(
        "starred",
        client
            .starred(&all)
            .await
            .map(|s| format!("{} songs, {} albums", s.songs().len(), s.albums().len()))
            .map_err(|e| e.to_string()),
    );
    let albums = client.albums_in("newest", 5, 0, &all, None).await;
    report(
        "newest albums",
        albums
            .as_ref()
            .map(|v| format!("{}", v.len()))
            .map_err(|e| e.to_string()),
    );
    report(
        "random songs",
        client
            .random_songs(5, None, None, None, &all)
            .await
            .map(|v| format!("{}", v.len()))
            .map_err(|e| e.to_string()),
    );
    if let Ok(list) = &playlists {
        if let Some(p) = list.first() {
            report(
                "a playlist",
                client
                    .playlist_detail(&p.id)
                    .await
                    .map(|d| format!("{} songs", d.songs().len()))
                    .map_err(|e| e.to_string()),
            );
        }
    }
    if let Ok(list) = &albums {
        if let Some(a) = list.first() {
            match client.album_detail(&a.id).await {
                Ok(detail) => {
                    let songs = detail.songs();
                    println!("ok   an album: {} songs", songs.len());
                    if let Some(s) = songs.first() {
                        report(
                            "its first song's lyrics",
                            client
                                .lyrics(&s.id)
                                .await
                                .map(|l| format!("{} sets", l.len()))
                                .map_err(|e| e.to_string()),
                        );
                        report(
                            "similar songs",
                            client
                                .similar_songs(&s.id, 5)
                                .await
                                .map(|v| format!("{}", v.len()))
                                .map_err(|e| e.to_string()),
                        );
                    }
                }
                Err(e) => println!("FAIL an album: {e}"),
            }
        }
    }
}
