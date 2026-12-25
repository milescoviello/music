mod about;
mod addresses;
mod alike;
mod api;
mod app_logs;
mod batch;
mod catalog;
mod config;
mod damage;
mod devices;
mod draft;
mod duplicate_albums;
mod event_log;
mod events;
mod fetch;
mod history;
mod history_links;
mod imports;
mod index;
mod japanese;
mod kept;
mod keys;
mod latin;
mod library;
mod listening;
mod lyrics;
mod mcp;
mod names;
mod numbers;
mod passes;
mod plex;
mod python_random;
mod query;
mod radar;
mod ratings;
mod recaps;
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
mod sse;
mod standing;
mod store;
mod subsonic;
#[cfg(test)]
mod testing;
mod times;
mod translation;
mod twin;
mod v1;
mod videos;
mod watch;
mod webhooks;
mod worker;

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use crate::api::Api;
use crate::config::Config;
use crate::keys::{Key, KeyStore};
use crate::plex::Plex;
use crate::service::Service;
use crate::store::Store;

const USAGE: &str = "usage: music-server serve | requeue-unreadable-levels | scan-damage \
| fill-lyrics [--limit SONGS] [--delay SECONDS] \
| keys create --name NAME [--scopes SCOPES] [--kind KIND] | keys list | keys revoke --id ID \
| compare-plex --plex-db DATABASE --analysis FOLDER... --local-root FOLDER [--plex-root FOLDER]";

fn start_analysis(service: &Arc<Service>) {
    let passes = service.clone();
    std::thread::spawn(move || passes.run_forever());
    let filling = service.clone();
    std::thread::spawn(move || {
        if let Err(why) = filling.fill_in() {
            eprintln!("music-server: could not fill in older analyses: {why}");
        }
    });
}

async fn serve(config: Config) -> Result<(), String> {
    let address = format!("{}:{}", config.host, config.port);
    let service = Arc::new(Service::open(config)?);
    let api = Arc::new(Api::open(service.clone())?);
    start_analysis(&service);
    service.videos.keep_current();
    let meanings = service.search_meanings.clone();
    std::thread::spawn(move || meanings.run_forever());
    api.watch();
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .map_err(|e| format!("{address}: {e}"))?;
    eprintln!("music-server: answering on {address}");
    let answering = axum::serve(listener, routes::all(&api)).with_graceful_shutdown(asked_to_stop());
    tokio::select! {
        ended = answering => ended.map_err(|e| e.to_string()),
        () = time_to_finish() => Ok(()),
    }
}

/// The devices' links stay open for as long as the server is up, so the last answers get a moment
/// and the links are cut.
async fn time_to_finish() {
    asked_to_stop().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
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

struct Options<'a>(&'a [String]);

impl<'a> Options<'a> {
    fn all(&self, name: &str) -> Vec<&'a str> {
        let after = self.0.iter().skip_while(|option| *option != name).skip(1);
        after
            .take_while(|option| !option.starts_with("--"))
            .map(String::as_str)
            .collect()
    }

    fn one(&self, name: &str) -> Option<&'a str> {
        self.all(name).first().copied()
    }

    fn needed(&self, name: &str) -> Result<&'a str, String> {
        self.one(name).ok_or_else(|| format!("{name} is needed"))
    }

    fn number<T: std::str::FromStr>(&self, name: &str) -> Result<Option<T>, String> {
        let given = self
            .0
            .iter()
            .any(|option| option == name)
            .then(|| self.one(name).unwrap_or(""));
        given
            .map(|given| given.parse().map_err(|_| format!("{name} takes a number")))
            .transpose()
    }
}

fn fill_lyrics(config: &Config, options: &Options) -> Result<(), String> {
    let limit = options.number("--limit")?;
    let delay: f64 = options.number("--delay")?.unwrap_or(1.0);
    let lrclib = fetch::client(fetch::PROJECT, Duration::from_secs(15));
    lyrics::filling::fill(config, lrclib, limit, Duration::from_secs_f64(delay.max(0.0)))
}

fn keys(config: &Config, action: &str, options: &Options) -> Result<(), String> {
    let store = KeyStore::open(&config.data.join("keys.db")).map_err(|e| format!("keys.db: {e}"))?;
    let scopes = |key: &Key| {
        key.scopes
            .iter()
            .map(|scope| scope.name())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match action {
        "create" => {
            let chosen = keys::scopes_in(options.one("--scopes").unwrap_or("read")).map_err(|why| why.message)?;
            let kind = options.one("--kind").unwrap_or("integration");
            let made = store.create(options.needed("--name")?, chosen, kind, None);
            let (key, token) = made.map_err(|why| why.message)?;
            println!("{}  {}  [{}]\n{token}", key.id, key.name, scopes(&key));
        }
        "list" => {
            for key in store.all(false).map_err(|e| e.to_string())? {
                println!("{}  {}  [{}]  {}", key.id, key.name, scopes(&key), key.kind);
            }
        }
        "revoke" => {
            let is_revoked = store.revoke(options.needed("--id")?).map_err(|e| e.to_string())?;
            println!("{}", if is_revoked { "revoked" } else { "no such key" });
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn compare_plex(config: &Config, options: &Options) -> Result<(), String> {
    options.needed("--analysis")?;
    let plex = Plex {
        database: Path::new(options.needed("--plex-db")?),
        analysis: options.all("--analysis").into_iter().map(Path::new).collect(),
        root: options.one("--plex-root").unwrap_or("/media"),
        local_root: options.needed("--local-root")?,
    };
    plex::compare(config, &plex)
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
        (Ok(config), Some("fill-lyrics")) => fill_lyrics(&config, &Options(&options[1..])),
        (Ok(config), Some("compare-plex")) => compare_plex(&config, &Options(&options[1..])),
        (Ok(config), Some("keys")) if options.len() > 1 => keys(&config, &options[1], &Options(&options[2..])),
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
