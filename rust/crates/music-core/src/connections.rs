use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::server_route::ServerRoute;

/// A connection kept from before the network changed leads nowhere, and a request sent on it waits out
/// its whole timeout, so none is kept across a change.
#[derive(Clone)]
pub struct Connections {
    timeout: Option<Duration>,
    route: Option<Arc<ServerRoute>>,
    kept: Arc<Mutex<(u64, reqwest::Client)>>,
}

impl Connections {
    pub fn new(timeout: Option<Duration>, route: Option<Arc<ServerRoute>>) -> Self {
        let change = route.as_ref().map_or(0, |r| r.change());
        Self {
            timeout,
            route,
            kept: Arc::new(Mutex::new((change, Self::build(timeout)))),
        }
    }

    pub fn client(&self) -> reqwest::Client {
        let change = self.route.as_ref().map_or(0, |r| r.change());
        let mut kept = self.kept.lock().unwrap();
        if kept.0 != change {
            *kept = (change, Self::build(self.timeout));
        }
        kept.1.clone()
    }

    pub async fn read<T, F: Future<Output = T>>(&self, ask: impl Fn() -> F) -> T {
        match &self.route {
            Some(route) => route.read(ask).await,
            None => ask().await,
        }
    }

    fn build(timeout: Option<Duration>) -> reqwest::Client {
        let builder = reqwest::Client::builder();
        match timeout {
            Some(timeout) => builder.timeout(timeout),
            None => builder,
        }
        .build()
        .expect("an HTTP client")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server_route::MemoryStore;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn a_connection_is_kept_until_the_network_changes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let opened = Arc::new(AtomicUsize::new(0));
        let count = opened.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut asked = [0u8; 4096];
                    while socket.read(&mut asked).await.is_ok_and(|n| n > 0) {
                        let _ = socket
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                            .await;
                    }
                });
            }
        });
        let route = Arc::new(ServerRoute::new(Arc::new(MemoryStore::default())));
        let connections = Connections::new(None, Some(route.clone()));
        let ask = || async {
            connections
                .client()
                .get(&url)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        };
        ask().await;
        ask().await;
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        route.changed();
        ask().await;
        assert_eq!(opened.load(Ordering::SeqCst), 2);
    }
}
