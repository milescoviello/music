//! The library's listing as an earlier launch saved it is searched on this device at once,
//! before any server answers. Synthetic fixtures only (AGENTS.md: the repository is public).

use music_core::download_catalog::SwiftDate;
use music_core::library_search::Listing;
use music_core::models::{Artist, Song};
use music_core::paths::Paths;
use music_core::search::TopResult;
use music_core::settings::Settings;
use music_engine::app::App;
use music_engine::search_service::SearchService;

fn song(id: &str, title: &str, artist: &str) -> Song {
    Song {
        id: id.into(),
        title: title.into(),
        artist: Some(artist.into()),
        album: Some("Tidewater".into()),
        ..Default::default()
    }
}

#[test]
fn a_saved_listing_is_searched_on_this_device_misspelt_or_not() {
    let dir = std::env::temp_dir().join(format!("library-search-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir)), Settings::memory());
    std::fs::create_dir_all(&app.paths.metadata).unwrap();
    let listing = Listing {
        songs: vec![
            song("1", "Low Tide", "Glass Harbor"),
            song("2", "Pale Orchid", "Mira Vale"),
        ],
        albums: Vec::new(),
        artists: vec![Artist {
            id: "ar1".into(),
            name: "Glass Harbor".into(),
            ..Default::default()
        }],
        built_at: SwiftDate::now(),
    };
    std::fs::write(
        app.paths.metadata.join("search-library.json"),
        serde_json::to_vec(&listing).unwrap(),
    )
    .unwrap();

    assert!(
        app.search.search_library("low tide").is_none(),
        "nothing before it is read"
    );
    SearchService::prepare(&app);
    let found = app.search.search_library("pale orhcid").expect("the saved listing");
    let songs = found.results.song.unwrap_or_default();
    assert_eq!(songs.first().map(|s| s.title.as_str()), Some("Pale Orchid"));
    let found = app.search.search_library("glass harbor").expect("the saved listing");
    assert!(matches!(found.top, Some(TopResult::Artist(ref a)) if a.name == "Glass Harbor"));
}
