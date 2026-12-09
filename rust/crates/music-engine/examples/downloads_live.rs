//! A download against the live server, into the test copy: an album's songs fetched and
//! kept, checked on disk, then removed. Counts and sizes only.
use music_engine::downloads::{DownloadCenter, Status};

fn main() {
    let app = music_engine::app::App::new();
    let client = app.client.read().unwrap().clone_for_tasks();
    let album = app.runtime.block_on(async {
        for _ in 0..10 {
            let pick = client
                .albums_in("random", 5, 0, &music_core::cache::LibraryScope::All, None)
                .await
                .unwrap_or_default();
            for a in pick {
                if a.song_count.unwrap_or(99) <= 4 {
                    return Some(a);
                }
            }
        }
        None
    });
    let Some(album) = album else {
        println!("no small album found");
        return;
    };
    let songs = app
        .runtime
        .block_on(client.album_detail(&album.id))
        .ok()
        .and_then(|d| d.song)
        .unwrap_or_default();
    let began = std::time::Instant::now();
    DownloadCenter::download(
        &app,
        &songs,
        Some((&album.id, "test album")),
        music_core::download_catalog::DownloadQuality::Original,
    );
    loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let done = songs.iter().all(|s| {
            matches!(
                app.downloads_center.status(&app, &s.id),
                Status::Downloaded | Status::None
            )
        });
        if done || began.elapsed().as_secs() > 180 {
            break;
        }
    }
    let mut bytes = 0u64;
    let mut ok = 0;
    for s in &songs {
        if let Some(path) = app.download_path_of(&s.id) {
            bytes += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            ok += 1;
        }
    }
    println!(
        "{} of {} songs downloaded in {:.1}s, {:.1} MB, group kept: {}",
        ok,
        songs.len(),
        began.elapsed().as_secs_f64(),
        bytes as f64 / 1e6,
        app.downloads_center.has_download(&app, &album.id)
    );
    DownloadCenter::remove_group(&app, &album.id, None);
    let left = songs.iter().filter(|s| app.download_path_of(&s.id).is_some()).count();
    println!(
        "after removing: {left} files left, group kept: {}",
        app.downloads_center.has_download(&app, &album.id)
    );
    app.downloads.lock().unwrap().flush(true);
}
