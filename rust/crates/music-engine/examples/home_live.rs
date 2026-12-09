//! Home loaded against the live server, as the app does: counts and timings only.
use std::sync::Arc;

fn main() {
    let app = music_engine::app::App::new();
    let scope = app.library_scope();
    let began = std::time::Instant::now();
    let a: Arc<_> = app.clone();
    app.runtime.block_on(async move {
        music_engine::home::HomeModel::load(&a, &scope, |m| {
            println!(
                "{:.2}s: played {} added {} most {} favs {} forgotten {} month {} genre {} onThisDay {} bestOf {} notPlayed {}",
                began.elapsed().as_secs_f64(),
                m.recently_played.len(),
                m.recently_added.len(),
                m.most_played.len(),
                m.favorite_songs.len(),
                m.forgotten.songs.len(),
                m.most_played_this_month.len(),
                m.more_in_genre.as_ref().map(|g| g.1.len()).unwrap_or(0),
                m.on_this_day.len(),
                m.best_of_last_year.len(),
                m.not_played_lately.len()
            );
        })
        .await;
    });
    println!(
        "recent plays: {}; cached data shown: {}",
        app.recent_plays.lock().unwrap().origins.len(),
        app.is_showing_cached_data()
    );
    let lines: Vec<String> = app
        .diagnostics
        .recent()
        .iter()
        .take(3)
        .map(|l| format!("{} {}", l.area, l.message))
        .collect();
    for l in lines {
        if l.starts_with("home") {
            println!("log: {l}");
        }
    }
}
