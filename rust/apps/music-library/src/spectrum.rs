//! `getSpectrumCheck?id=`, not one of Subsonic's: where a song's spectrum stops, as the sonic
//! service checked it with the song's analysis (`GET /v1/tracks/<id>/bandwidth`), for the web
//! player's signal path. Answered `spectrumCheck: {reach}`; error 70 until it has been checked.

use std::time::Duration;

use serde_json::{Value, json};

use crate::browse::{Answer, one};
use crate::catalogue::Context;
use crate::envelope::SubsonicError;

pub fn check(context: &Context) -> Answer {
    let id = context.query.required("id")?;
    context.song_row(&id)?;
    let encoded: String = form_urlencoded::byte_serialize(id.as_bytes()).collect();
    let url = format!(
        "{}/v1/tracks/{encoded}/bandwidth",
        context.state.config.sonic_url.trim_end_matches('/')
    );
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let body = match agent.get(&url).call() {
        Ok(mut answer) => answer
            .body_mut()
            .read_to_string()
            .map_err(|e| SubsonicError::new(0, format!("The sonic service: {e}")))?,
        Err(ureq::Error::StatusCode(404)) => {
            return Err(SubsonicError::new(70, "This song's spectrum has not been checked yet"));
        }
        Err(error) => return Err(SubsonicError::new(0, format!("The sonic service: {error}"))),
    };
    let checked: Value =
        serde_json::from_str(&body).map_err(|e| SubsonicError::new(0, format!("The sonic service: {e}")))?;
    one("spectrumCheck", json!({ "reach": checked["reach"] }))
}
