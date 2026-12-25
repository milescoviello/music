use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use serde_json::Value;
use tokio::sync::mpsc;

const MOST_BYTES: u64 = 64 << 20;
pub const AGENT: &str = "sonic/1 ( https://github.com/milescoviello/music )";
pub const PROJECT: &str = "sonic (https://github.com/milescoviello/music)";

#[derive(Debug, Clone)]
pub struct Failed {
    pub status: Option<u16>,
    pub message: String,
}

pub type Fetch = Arc<dyn Fn(&str) -> Result<Value, Failed> + Send + Sync>;
pub type Bytes = Arc<dyn Fn(&str) -> Result<(String, Vec<u8>), Failed> + Send + Sync>;

const PIECE: usize = 64 << 10;
/// Held for a slow player, before the other end is made to wait.
const PIECES_AHEAD: usize = 8;

pub fn streamed(body: ureq::Body) -> Body {
    let (send, mut pieces) = mpsc::channel::<std::io::Result<axum::body::Bytes>>(PIECES_AHEAD);
    std::thread::spawn(move || {
        let mut body = body.into_reader();
        loop {
            let mut piece = vec![0; PIECE];
            let piece = match body.read(&mut piece) {
                Ok(0) => return,
                Ok(read) => {
                    piece.truncate(read);
                    Ok(piece.into())
                }
                Err(error) => Err(error),
            };
            let is_over = piece.is_err();
            if send.blocking_send(piece).is_err() || is_over {
                return;
            }
        }
    });
    Body::from_stream(futures_util::stream::poll_fn(move |context| pieces.poll_recv(context)))
}

fn unanswered(error: impl std::fmt::Display) -> Failed {
    Failed {
        status: None,
        message: error.to_string(),
    }
}

pub fn bytes(agent: &str, patience: Duration) -> Bytes {
    up_to(MOST_BYTES, agent, patience)
}

pub fn large(agent: &str, patience: Duration) -> Bytes {
    up_to(8 * MOST_BYTES, agent, patience)
}

fn up_to(most: u64, agent: &str, patience: Duration) -> Bytes {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(patience))
        .user_agent(agent)
        .build()
        .into();
    Arc::new(move |url| {
        let answer = agent.get(url).header("Accept", "application/json, */*").call();
        let mut answer = answer.map_err(|error| Failed {
            status: match error {
                ureq::Error::StatusCode(status) => Some(status),
                _ => None,
            },
            message: error.to_string(),
        })?;
        let kind = answer.headers().get("content-type").and_then(|kind| kind.to_str().ok());
        let kind = kind.unwrap_or("").to_string();
        let body = answer
            .body_mut()
            .with_config()
            .limit(most)
            .read_to_vec()
            .map_err(unanswered)?;
        Ok((kind, body))
    })
}

pub fn client(agent: &str, patience: Duration) -> Fetch {
    let bytes = bytes(agent, patience);
    Arc::new(move |url| {
        let (_, body) = bytes(url)?;
        serde_json::from_slice(&body).map_err(unanswered)
    })
}
