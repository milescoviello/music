//! The library server: the Subsonic API and the web API the apps use, answered from the
//! music server's own library database (Navidrome's schema).
//!
//!     music-library copy
//!
//! copies Navidrome's database (`LIBRARY_NAVIDROME_DB`) and its kept artwork into
//! `LIBRARY_DATA`, and uses the copy only if every row of every table that matters is in it.
//!
//!     music-library serve
//!
//! answers on `LIBRARY_PORT`, and keeps a dated backup of the database every day.
//!
//!     music-library backup
//!
//! makes one now.

#![recursion_limit = "256"]

mod annotations;
mod auth;
mod browse;
mod catalogue;
mod database;
mod envelope;
mod lists;
mod lyrics;
mod media;
mod native;
mod playlists;
mod queue;
mod routes;
mod scan;
mod shapes;
mod smart;
mod state;
mod times;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use crate::database::Library;
use crate::state::{Config, State};

const BACKUP_EVERY: Duration = Duration::from_secs(24 * 3600);

fn stamp() -> String {
    chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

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
    library.backup(&config.data.join("backups"), &stamp())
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
    });
    let keeper = server.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(BACKUP_EVERY).await;
            let worker = keeper.clone();
            let done = tokio::task::spawn_blocking(move || backup(&worker.library, &worker.state.config)).await;
            match done {
                Ok(Ok(path)) => eprintln!("music-library: backed up to {}", path.display()),
                Ok(Err(error)) => eprintln!("music-library: the daily backup failed: {error}"),
                Err(error) => eprintln!("music-library: the daily backup failed: {error}"),
            }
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
            eprintln!("usage: music-library copy | serve | backup");
            ExitCode::from(2)
        }
    }
}
