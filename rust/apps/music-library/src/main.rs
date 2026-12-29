#![recursion_limit = "256"]

mod annotations;
mod artist_info;
mod auth;
mod backups;
mod browse;
mod catalogue;
mod database;
mod deezer;
mod envelope;
mod lists;
mod lyrics;
mod media;
mod native;
mod playlists;
mod queue;
mod routes;
mod scan;
mod scanner;
mod shapes;
mod smart;
mod songs_answer;
mod spectrum;
mod state;
mod times;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use crate::database::Library;
use crate::state::{Config, State};

const BACKUP_LOOKS_EVERY: Duration = Duration::from_secs(5 * 60);
const SCAN_EVERY: Duration = Duration::from_secs(15 * 60);
const LOOK_UP_EVERY: Duration = Duration::from_secs(30);

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<u64> {
    let mut copied = 0;
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copied += copy_tree(&entry.path(), &target)?;
        } else if !target.exists() {
            std::fs::copy(entry.path(), &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn copy(config: &Config) -> ExitCode {
    let scratch = config.data.join("copy-scratch");
    if let Err(error) = std::fs::create_dir_all(&scratch) {
        eprintln!("music-library: {error}");
        return ExitCode::FAILURE;
    }
    let result = database::copy_from(&config.navidrome_db, &config.database(), &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    match result {
        Ok(found) if found.is_empty() => {
            println!(
                "copied {} into {}, every row the same",
                config.navidrome_db.display(),
                config.database().display()
            );
        }
        Ok(found) => {
            for difference in found {
                eprintln!(
                    "music-library: {}: {} rows only in Navidrome's, {} only in the copy",
                    difference.table, difference.only_source, difference.only_copy
                );
            }
            eprintln!("music-library: the copy was not used");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("music-library: {error}");
            return ExitCode::FAILURE;
        }
    }
    let artwork = config.navidrome_db.parent().map(|p| p.join("artwork"));
    if let Some(artwork) = artwork.filter(|a| a.is_dir()) {
        match copy_tree(&artwork, &config.data.join("artwork")) {
            Ok(count) => println!("copied {count} artwork files"),
            Err(error) => {
                eprintln!("music-library: the artwork: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

fn backup(library: &Library, config: &Config) -> std::io::Result<std::path::PathBuf> {
    backups::make(library, &config.backups(), &backups::stamp(chrono::Utc::now()))
}

fn restore(config: &Config) -> ExitCode {
    let (Some(file), Some(playlist)) = (std::env::args().nth(2), std::env::args().nth(3)) else {
        eprintln!("usage: music-library restore FILE PLAYLIST");
        return ExitCode::from(2);
    };
    let restored = Library::open(&config.database())
        .map_err(std::io::Error::other)
        .and_then(|library| backups::restore(&library, &config.backups(), Path::new(&file), &playlist, times::now()));
    match restored {
        Ok(restored) => {
            println!("{}: {} songs put back", restored.name, restored.songs);
            println!("the playlists as they were are in {}", restored.as_it_was.display());
            for song in restored.gone {
                eprintln!("music-library: no longer in the library: {song}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("music-library: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(config: Config) -> ExitCode {
    let library = match Library::open(&config.database()) {
        Ok(library) => library,
        Err(error) => {
            eprintln!("music-library: {}: {error}", config.database().display());
            return ExitCode::FAILURE;
        }
    };
    let port = config.port;
    let server = Arc::new(routes::Server {
        library,
        state: State::new(config.clone()),
        handle: std::sync::OnceLock::new(),
    });
    let _ = server.handle.set(Arc::downgrade(&server));
    let keeper = server.clone();
    tokio::spawn(async move {
        let folder = keeper.state.config.backups();
        loop {
            if !backups::is_due(&folder, chrono::Utc::now()) {
                tokio::time::sleep(BACKUP_LOOKS_EVERY).await;
                continue;
            }
            let worker = keeper.clone();
            let done = tokio::task::spawn_blocking(move || backup(&worker.library, &worker.state.config)).await;
            let is_made = matches!(done, Ok(Ok(_)));
            match done {
                Ok(Ok(path)) => eprintln!("music-library: backed up to {}", path.display()),
                Ok(Err(error)) => eprintln!("music-library: the nightly backup failed: {error}"),
                Err(error) => eprintln!("music-library: the nightly backup failed: {error}"),
            }
            if !is_made {
                tokio::time::sleep(BACKUP_LOOKS_EVERY).await;
            }
        }
    });
    let scanner = server.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(SCAN_EVERY).await;
            let worker = scanner.clone();
            let _ = tokio::task::spawn_blocking(move || routes::scan_now(&worker, false)).await;
        }
    });
    let looker = server.clone();
    looker.state.info.want_pictures();
    tokio::spawn(async move {
        loop {
            let worker = looker.clone();
            let _ = tokio::task::spawn_blocking(move || artist_info::work(&worker.library, &worker.state)).await;
            tokio::time::sleep(LOOK_UP_EVERY).await;
        }
    });
    let listener = match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("music-library: port {port}: {error}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!("music-library: answering on port {port}");
    let web = &server.state.config.web;
    if web.join("index.html").is_file() {
        eprintln!("music-library: the web player from {}", web.display());
    } else {
        eprintln!("music-library: no web player at {} (LIBRARY_WEB)", web.display());
    }
    match axum::serve(listener, routes::router(server)).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("music-library: {error}");
            ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let config = Config::from_env();
    match std::env::args().nth(1).as_deref() {
        Some("copy") => copy(&config),
        Some("serve") => serve(config).await,
        Some("tags") => match std::env::args().nth(2) {
            Some(path) => match scanner::tags::raw_tags(Path::new(&path)) {
                Ok(listed) => {
                    for (key, name, value) in listed {
                        println!("{key}\t{}\t{value}", name.unwrap_or("-"));
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("music-library: {error}");
                    ExitCode::FAILURE
                }
            },
            None => {
                eprintln!("usage: music-library tags FILE");
                ExitCode::from(2)
            }
        },
        Some("scan") => {
            let full = std::env::args().nth(2).as_deref() == Some("full");
            match Library::open(&config.database()) {
                Ok(library) => match scanner::scan(&library, &State::new(config.clone()), full) {
                    Ok(report) => {
                        println!(
                            "{} added, {} changed, {} moved, {} missing, {} unreadable",
                            report.added,
                            report.changed,
                            report.moved,
                            report.missing,
                            report.unreadable.len()
                        );
                        for line in report.unreadable {
                            eprintln!("music-library: unreadable: {line}");
                        }
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("music-library: {error}");
                        ExitCode::FAILURE
                    }
                },
                Err(error) => {
                    eprintln!("music-library: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("restore") => restore(&config),
        Some("backup") => match Library::open(&config.database())
            .map_err(std::io::Error::other)
            .and_then(|l| backup(&l, &config))
        {
            Ok(path) => {
                println!("{}", path.display());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("music-library: {error}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("usage: music-library copy | serve | backup | restore FILE PLAYLIST | scan [full] | tags FILE");
            ExitCode::from(2)
        }
    }
}
