//! Autoplay's carousel worked out against the live server, as the app does: after an
//! album, and after a mixed queue; then what it adds.
use std::time::{Duration, Instant};

use music_engine::autoplay::{AutoplayService, QueueAbout};
use music_engine::queue::PlaybackQueue;

fn queue_of(songs: Vec<music_core::models::Song>, source: &str) -> PlaybackQueue {
    let order: Vec<usize> = (0..songs.len()).collect();
    let position = songs.len().saturating_sub(1);
    PlaybackQueue {
        base_count: Some(songs.len()),
        tracks: songs,
        order,
        position,
        source_description: source.into(),
        ..Default::default()
    }
}

fn wait(app: &std::sync::Arc<music_engine::app::App>, began: Instant) {
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let view = app.autoplay.view();
        if !view.options.is_empty() && (view.upcoming_option.is_some() || began.elapsed().as_secs() > 40) {
            break;
        }
        if began.elapsed().as_secs() > 60 {
            println!("nothing after 60 s");
            break;
        }
    }
}

fn show(app: &std::sync::Arc<music_engine::app::App>, began: Instant) {
    let view = app.autoplay.view();
    println!(
        "  active {}, ended with album {}, after {:.1}s",
        view.is_active,
        view.ended_with_album,
        began.elapsed().as_secs_f64()
    );
    for option in &view.options {
        let mark = if Some(option.choice) == view.selected { "*" } else { " " };
        println!(
            "  {mark} {:<16} cover {}",
            option.choice.title(),
            option.cover_art.is_some()
        );
    }
    if let Some(option) = &view.upcoming_option {
        println!(
            "  upcoming: {} songs from {}",
            view.upcoming.len(),
            option.choice.title()
        );
    }
}

fn main() {
    let app = music_engine::app::App::new();
    let client = app.client.read().unwrap().clone_for_tasks();
    let scope = app.library_scope();
    let (album_songs, mixed) = app.runtime.block_on(async {
        let albums = client
            .albums_in("frequent", 5, 0, &scope, None)
            .await
            .unwrap_or_default();
        let mut album_songs = Vec::new();
        for album in albums {
            let songs = client
                .album_detail(&album.id)
                .await
                .ok()
                .and_then(|d| d.song)
                .unwrap_or_default();
            if songs.len() >= 4 {
                album_songs = songs;
                break;
            }
        }
        let mixed = client
            .random_songs(8, None, None, None, &scope)
            .await
            .unwrap_or_default();
        (album_songs, mixed)
    });

    println!("after an album of {} songs:", album_songs.len());
    let began = Instant::now();
    let q = queue_of(album_songs, "An Album");
    AutoplayService::queue_changed(&app, &q, QueueAbout::default());
    wait(&app, began);
    show(&app, began);

    println!("after a mixed queue of {} songs:", mixed.len());
    let began = Instant::now();
    let q = queue_of(mixed, "A Playlist");
    AutoplayService::queue_changed(&app, &q, QueueAbout::default());
    wait(&app, began);
    show(&app, began);

    let began = Instant::now();
    let added = app.runtime.block_on(AutoplayService::extend(&app, 0));
    let queued: std::collections::HashSet<&str> = q.tracks.iter().map(|s| s.id.as_str()).collect();
    println!(
        "extend: {} songs in {:.1}s, {} already queued",
        added.len(),
        began.elapsed().as_secs_f64(),
        added.iter().filter(|s| queued.contains(s.id.as_str())).count()
    );
    for line in app.diagnostics.recent().iter().take(8).rev() {
        if line.area == "autoplay" {
            let shape: String = line.message.split('“').next().unwrap_or("").to_string();
            println!("log: {shape}");
        }
    }
}
