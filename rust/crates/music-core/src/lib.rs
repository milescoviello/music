//! Models, server clients, library, playlists, downloads, lyrics, search and stores shared by both apps. See rust/PORT.md.

pub mod cache;
pub mod diagnostics;
pub mod download_catalog;
pub mod facets;
pub mod fetch_retry;
pub mod genre;
pub mod grab;
pub mod keychain;
pub mod log_report;
pub mod lyrics;
pub mod models;
pub mod navidrome;
pub mod outbox;
pub mod paths;
pub mod search;
pub mod server_date;
pub mod server_route;
pub mod server_text;
pub mod settings;
pub mod settings_log;
pub mod sonic;
pub mod stream_cache;
pub mod streaming;
pub mod subsonic;
pub mod video;
pub mod vocabulary;
