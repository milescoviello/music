use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

pub const AGENT: &str = "sonic/1 ( https://github.com/milescoviello/music )";
pub const LRCLIB_AGENT: &str = "sonic (https://github.com/milescoviello/music)";

#[derive(Debug, Clone)]
pub struct Failed {
    pub status: Option<u16>,
    pub message: String,
}

pub type Fetch = Arc<dyn Fn(&str) -> Result<Value, Failed> + Send + Sync>;

fn unanswered(error: impl std::fmt::Display) -> Failed {
    Failed {
        status: None,
        message: error.to_string(),
    }
}

pub fn client(agent: &str, patience: Duration) -> Fetch {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(patience))
        .user_agent(agent)
        .build()
        .into();
    Arc::new(move |url| {
        let answer = agent.get(url).header("Accept", "application/json").call();
        let mut answer = answer.map_err(|error| Failed {
            status: match error {
                ureq::Error::StatusCode(status) => Some(status),
                _ => None,
            },
            message: error.to_string(),
        })?;
        let body = answer.body_mut().read_to_vec().map_err(unanswered)?;
        serde_json::from_slice(&body).map_err(unanswered)
    })
}
