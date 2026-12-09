//! Times a search's parts against the live server: the typed words, the correction, lyrics.
fn main() {
    let app = music_engine::app::App::new();
    let a = app.clone();
    app.runtime.block_on(async move {
        let t = std::time::Instant::now();
        a.sonic.refresh_status(&a, true).await;
        println!(
            "sonic status: available {} after {:.2}s ({:?})",
            a.sonic.is_available(),
            t.elapsed().as_secs_f64(),
            a.sonic.last_error()
        );
        let client = a.client.read().unwrap().clone_for_tasks();
        let t = std::time::Instant::now();
        let r = client
            .search_in("tame impla", 8, 12, 30, &music_core::cache::LibraryScope::All)
            .await;
        println!("typed: {:.2}s ok {}", t.elapsed().as_secs_f64(), r.is_ok());
        let t = std::time::Instant::now();
        let l = a.sonic.lyric_matches(&a, "tame impla", 5).await;
        println!(
            "lyrics: {:.2}s found {:?}",
            t.elapsed().as_secs_f64(),
            l.map(|v| v.len())
        );
        let t = std::time::Instant::now();
        let scope = a.library_scope();
        let out = music_engine::search_service::SearchService::search(&a, "tame impla", &scope, |_| {}).await;
        println!(
            "whole search: {:.2}s, correction {:?}",
            t.elapsed().as_secs_f64(),
            out.and_then(|o| o.correction)
        );
    });
}
