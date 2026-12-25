mod addresses;
mod alike;
mod batch;
mod config;
mod event_log;
mod fetch;
mod history;
mod history_links;
mod imports;
mod index;
mod kept;
mod library;
mod names;
mod numbers;
mod passes;
mod python_random;
mod query;
mod ratings;
mod reply;
mod routes;
mod server_plays;
mod service;
mod smooth;
mod spectrograms;
mod standing;
mod store;
#[cfg(test)]
mod testing;
mod times;
mod twin;
mod v1;
mod worker;

use std::process::ExitCode;
use std::sync::Arc;

use crate::config::Config;
use crate::service::Service;
use crate::store::Store;

const USAGE: &str = "usage: music-server serve | requeue-unreadable-levels";

async fn serve(config: Config) -> Result<(), String> {
    let address = format!("{}:{}", config.host, config.port);
    let service = Arc::new(Service::open(config)?);
    let passes = service.clone();
    std::thread::spawn(move || passes.run_forever());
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

#[tokio::main]
async fn main() -> ExitCode {
    let done = match (Config::from_env(), std::env::args().nth(1).as_deref()) {
        (Err(why), _) => Err(why),
        (Ok(config), Some("serve")) => serve(config).await,
        (Ok(config), Some("requeue-unreadable-levels")) => requeue(&config),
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
