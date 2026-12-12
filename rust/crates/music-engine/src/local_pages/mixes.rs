//! Similar songs and the daily mixes, as the terminal draws them.

use super::*;

pub(super) async fn similar(app: &Arc<App>, song_id: &str) -> Value {
    let client = app.tasks_client();
    let mut page = page(&Route::of(&["similar", song_id], &[]).text(), "Similar Tracks");
    let Ok(song) = client.song(song_id).await else {
        return empty(page, "Couldn't find that song.");
    };
    set(
        &mut page,
        "subtitle",
        json!(joined(&[Some(song.title.clone()), song.artist.clone()])),
    );
    let lists = crate::similar_lists::lists(app, &song, 50).await;
    let mut sections = Vec::new();
    for (index, (kind, songs)) in lists.iter().enumerate() {
        if songs.is_empty() {
            continue;
        }
        let key = format!("similar/{song_id}/{index}");
        sections.push(json!({
            "title": kind.heading(),
            "rows": song_rows(app, songs, &key, false, true, true),
            "footer": kind.footer(&song),
            "actions": [action("Play All", "playList", json!({ "list": key, "index": 0 }))],
        }));
    }
    page["sections"] = json!(sections);
    if sections.is_empty() {
        page = empty(page, "There isn't another like it. This track is a snowflake.");
    }
    page
}

// MARK: - Mixes

pub(super) async fn mixes(app: &Arc<App>) -> Value {
    let scope = app.scope.mix_scope();
    crate::daily_mixes::DailyMixes::load(app, scope);
    let mixes = app.mixes.mixes();
    let mut page = page("mixes", "Made for You");
    page["sections"] = json!([{ "rows": mixes.iter().map(mix_row).collect::<Vec<_>>() }]);
    let mut actions = Vec::new();
    if app.mixes.can_load_more() {
        actions.push(action("Build More", "moreMixes", json!({})));
    }
    actions.extend(scope_actions(app));
    page["actions"] = json!(actions);
    if mixes.is_empty() {
        page = empty(
            page,
            if app.mixes.is_building() {
                "Building today's mixes…"
            } else {
                "Play a few things and these build themselves."
            },
        );
    }
    page
}

pub(super) fn mix_row(mix: &crate::daily_mixes::Mix) -> Value {
    let covers = mix.covers();
    json!({
        "title": mix.title,
        "subtitle": format!("{} songs · {}", mix.songs.len(), mix.subtitle),
        "art": covers.first().cloned().unwrap_or_default(),
        "open": Route::of(&["mix", &mix.id], &[]).text(),
        "item": { "kind": "mix", "id": mix.id, "title": mix.title, "art": covers.first() },
    })
}

pub(super) async fn mix(app: &Arc<App>, id: &str) -> Value {
    let Some(mix) = app.mixes.mix(id) else {
        return empty(
            page(&Route::of(&["mix", id], &[]).text(), "Mix Not Available"),
            "This mix has been replaced by today's.",
        );
    };
    let key = format!("mix/{id}");
    local_play::remember(mix.songs.clone(), &key);
    let covers = mix.covers();
    let mut page = page(&Route::of(&["mix", id], &[]).text(), &mix.title);
    set(
        &mut page,
        "subtitle",
        json!(format!("{} songs · {}", mix.songs.len(), mix.subtitle)),
    );
    set(&mut page, "art", json!(covers.first().cloned().unwrap_or_default()));
    let mut actions = vec![
        action("Play", "playList", json!({ "list": key, "index": 0 })),
        action("Shuffle", "playList", json!({ "list": key, "shuffled": true })),
        action(
            "Download",
            "downloadList",
            json!({ "list": key, "group": format!("mix-{id}"), "name": mix.title }),
        ),
    ];
    if mix.is_exhausted != Some(true) {
        actions.push(action("Add More", "extendMix", json!({ "id": id })));
    }
    page["actions"] = json!(actions);
    page["sections"] = json!([{ "rows": song_rows(app, &mix.songs, &key, false, true, true) }]);
    page
}
