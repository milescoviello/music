mod about;
mod addresses;
mod alike;
mod batch;
mod catalog;
mod config;
mod damage;
mod draft;
mod duplicate_albums;
mod event_log;
mod fetch;
mod history;
mod history_links;
mod imports;
mod index;
mod japanese;
mod kept;
mod latin;
mod library;
mod lyrics;
mod names;
mod numbers;
mod passes;
mod python_random;
mod query;
mod radar;
mod ratings;
mod refreshed;
mod reply;
mod requests;
mod routes;
mod search_meanings;
mod server_plays;
mod service;
mod shows;
mod smooth;
mod spectrograms;
mod standing;
mod store;
#[cfg(test)]
mod testing;
mod times;
mod translation;
mod twin;
mod v1;
mod videos;
mod worker;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use crate::config::Config;
use crate::service::Service;
use crate::store::Store;

const USAGE: &str = "usage: music-server serve | requeue-unreadable-levels | scan-damage | fill-lyrics [--limit SONGS] [--delay SECONDS]";

async fn serve(config: Config) -> Result<(), String> {
    let address = format!("{}:{}", config.host, config.port);
    let service = Arc::new(Service::open(config)?);
    let passes = service.clone();
    std::thread::spawn(move || passes.run_forever());
    service.videos.keep_current();
    let meanings = service.search_meanings.clone();
    std::thread::spawn(move || meanings.run_forever());
    let filling = service.clone();
    std::thread::spawn(move || {
        if let Err(why) = filling.fill_in() {
            eprintln!("music-server: could not fill in older analyses: {why}");
        }
    });
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .map_err(|e| format!("{address}: {e}"))?;
    eprintln!("music-server: answering on {address}");
    axum::serve(listener, routes::router(service))
        .with_graceful_shutdown(asked_to_stop())
        .await
        .map_err(|e| e.to_string())
}

async fn asked_to_stop() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut asked) => {
            asked.recv().await;
        }
        Err(_) => std::future::pending().await,
    }
}

fn requeue(config: &Config) -> Result<(), String> {
    let store = Store::open(&config.database()).map_err(|e| e.to_string())?;
    let queued = store.requeue_unreadable_levels().map_err(|e| e.to_string())?;
    println!("{queued} tracks will be analysed again");
    Ok(())
}

fn fill_lyrics(config: &Config, options: &[String]) -> Result<(), String> {
    let option = |name: &str| {
        let at = options.iter().position(|option| option == name)?;
        Some(options.get(at + 1).map_or("", String::as_str))
    };
    fn number<T: std::str::FromStr>(name: &str, given: Option<&str>) -> Result<Option<T>, String> {
        given
            .map(|given| given.parse().map_err(|_| format!("{name} takes a number")))
            .transpose()
    }
    let limit = number("--limit", option("--limit"))?;
    let delay: f64 = number("--delay", option("--delay"))?.unwrap_or(1.0);
    let lrclib = fetch::client(fetch::PROJECT, Duration::from_secs(15));
    lyrics::filling::fill(config, lrclib, limit, Duration::from_secs_f64(delay.max(0.0)))
}

#[tokio::main]
async fn main() -> ExitCode {
    let options: Vec<String> = std::env::args().skip(1).collect();
    let done = match (Config::from_env(), options.first().map(String::as_str)) {
        (Err(why), _) => Err(why),
        (Ok(config), Some("serve")) => serve(config).await,
        (Ok(config), Some("requeue-unreadable-levels")) => requeue(&config),
        (_, Some(draft::COMMAND)) if options.len() == 2 => draft::run(Path::new(&options[1])),
        (Ok(config), Some("scan-damage")) => damage::scan(&config),
        (Ok(config), Some("fill-lyrics")) => fill_lyrics(&config, &options[1..]),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("music-server: {why}");
            ExitCode::FAILURE
        }
    }
}
