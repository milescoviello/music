use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

const AGENT: &str = "sonic/1 ( https://github.com/milescoviello/music )";
const PATIENCE: Duration = Duration::from_secs(12);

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

pub fn json(url: &str) -> Result<Value, Failed> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(PATIENCE))
        .user_agent(AGENT)
        .build()
        .into();
    let mut answer = agent
        .get(url)
        .header("Accept", "application/json")
        .call()
        .map_err(|error| Failed {
            status: match error {
                ureq::Error::StatusCode(status) => Some(status),
                _ => None,
            },
            message: error.to_string(),
        })?;
    let body = answer.body_mut().read_to_vec().map_err(unanswered)?;
    serde_json::from_slice(&body).map_err(unanswered)
}
