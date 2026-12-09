//! The day's mixes built against the live server, as the app does: ids, sizes, timing.
fn main() {
    let app = music_engine::app::App::new();
    let scope = app.scope.mix_scope();
    let began = std::time::Instant::now();
    // A fresh build, not the day's saved copy.
    app.cache
        .store(&serde_json::json!({}), &format!("daily-mixes-2-{}", scope.cache_key()));
    music_engine::daily_mixes::DailyMixes::load(&app, scope.clone());
    loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let building = app.mixes.is_building();
        if !building && began.elapsed().as_secs() > 2 {
            break;
        }
        if began.elapsed().as_secs() > 120 {
            println!("still building after 120 s");
            break;
        }
    }
    for m in app.mixes.mixes() {
        println!("{:>10} {:>3} songs, {} covers", m.id, m.songs.len(), m.covers().len());
    }
    println!(
        "built {} mixes in {:.1}s",
        app.mixes.mixes().len(),
        began.elapsed().as_secs_f64()
    );
    for l in app.diagnostics.recent().iter().take(14).rev() {
        if l.area == "mixes" {
            let m: String = l
                .message
                .chars()
                .map(|c| if c.is_alphabetic() && !c.is_ascii() { '?' } else { c })
                .collect();
            let shape: String = m.split('“').next().unwrap_or("").to_string();
            println!(
                "log: {shape}{}",
                m.rsplit(':').next().map(|t| format!(":{t}")).unwrap_or_default()
            );
        }
    }
}
