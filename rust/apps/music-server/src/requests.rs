use std::time::Duration;

use axum::http::Method;
use serde_json::{Value, json};

use crate::reply::{Answer, Refused, Reply};
use crate::service::Service;
use crate::v1::Asked;

const PATIENCE: Duration = Duration::from_secs(30);

/// `music-grab serve`, which gets the music asked for: the apps reach it through here, behind this
/// server's token.
pub struct Requests {
    agent: ureq::Agent,
    address: String,
}

impl Requests {
    pub fn new(address: &str) -> Requests {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(PATIENCE))
            .http_status_as_error(false);
        Requests {
            agent: config.build().into(),
            address: address.trim_end_matches('/').into(),
        }
    }

    pub fn forward(&self, rest: &str, body: Option<&Value>) -> Reply {
        let address = format!("{}/{}", self.address, rest.trim_start_matches('/'));
        let answer = match body {
            Some(body) => {
                let request = self.agent.post(address).header("Content-Type", "application/json");
                request.send(body.to_string())
            }
            None => self.agent.get(address).call(),
        };
        let mut answer = match answer {
            Ok(answer) => answer,
            Err(error) => return Reply::from(Refused::new(503, format!("music-grab is not running: {error}"))),
        };
        let status = answer.status().as_u16();
        let body = answer.body_mut().read_to_vec().unwrap_or_default();
        if serde_json::from_slice::<Value>(&body).is_err() {
            return Reply::from(Refused::new(status.max(400), format!("music-grab answered {status}")));
        }
        Reply {
            status,
            kind: "application/json",
            cache: None,
            body,
        }
    }
}

pub fn answer(service: &Service, asked: &Asked) -> Option<Answer> {
    let ["grab", rest @ ..] = asked.path else {
        return None;
    };
    let rest = rest.join("/");
    Some(match *asked.method {
        Method::GET => Ok(service.requests.forward(&rest, None)),
        Method::POST => post(service, asked, &rest),
        _ => return None,
    })
}

/// An album goes with its track count, which tells its copies on Soulseek apart: the deluxe one has
/// more.
fn post(service: &Service, asked: &Asked, rest: &str) -> Answer {
    let mut body = json!({});
    if !asked.body.is_empty() {
        body = crate::v1::object(asked)?;
    }
    let is_song = body["kind"] == "song";
    let wants_the_album = body["kind"] == "album" || body["album_too"] == true;
    let has_tracks = body["tracks"].as_i64().unwrap_or(0) > 0;
    if rest == "requests"
        && wants_the_album
        && !has_tracks
        && let Some(id) = body["albumId"].as_str().filter(|id| !id.is_empty())
    {
        let found = service
            .catalog
            .album(&service.videos.youtube_music, service.songs(), id);
        match found {
            Ok(Some(album)) => add_album(&mut body, &album, is_song),
            Ok(None) => {}
            Err(why) => eprintln!("music-server: no track count for album {id}: {why}"),
        }
    }
    Ok(service.requests.forward(rest, Some(&body)))
}

fn add_album(body: &mut Value, album: &Value, is_song: bool) {
    body["tracks"] = album["tracks"].clone();
    for (name, value) in [("year", &album["year"]), ("album", &album["title"])] {
        if body.get(name).is_none() && (name != "album" || is_song) {
            body[name] = value.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn grab(answer: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut asked = vec![0; 4096];
            let read = stream.read(&mut asked).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&asked[..read]).into_owned()
        });
        (address, served)
    }

    #[test]
    fn a_request_is_passed_on_with_its_status() {
        let (address, served) =
            grab("HTTP/1.1 400 Bad Request\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"error\":\"bad\"}");
        let reply = Requests::new(&address).forward("requests/abc/cancel", Some(&json!({})));
        assert_eq!(
            (reply.status, reply.body.as_slice()),
            (400, &b"{\"error\":\"bad\"}"[..])
        );
        assert!(served.join().unwrap().starts_with("POST /requests/abc/cancel "));
        let reply = Requests::new("http://127.0.0.1:9").forward("requests", None);
        assert!(reply.status == 503 && String::from_utf8_lossy(&reply.body).contains("not running"));
    }

    #[test]
    fn an_album_is_named_with_its_track_count() {
        let album = json!({"title": "Salt Year", "year": "2009", "tracks": 11});
        let mut song = json!({"kind": "song", "year": "2010"});
        add_album(&mut song, &album, true);
        assert_eq!(
            song,
            json!({"kind": "song", "year": "2010", "tracks": 11, "album": "Salt Year"})
        );
        let mut whole = json!({"kind": "album"});
        add_album(&mut whole, &album, false);
        assert_eq!(whole, json!({"kind": "album", "year": "2009", "tracks": 11}));
    }
}
