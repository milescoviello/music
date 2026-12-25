use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use serde_json::{Value, json};

use crate::fetch::Fetch;
use crate::library::live;
use crate::radar::{artists, comparable};
use crate::refreshed::Refreshed;

const EVENTS: &str = "https://app.ticketmaster.com/discovery/v2/events.json";
const GOOD_FOR: f64 = 86_400.0;
const BETWEEN_REQUESTS: Duration = Duration::from_millis(300);
const WIDE_ENOUGH: i64 = 500;

pub struct Shows {
    key: String,
    place: String,
    radius: i64,
    library: PathBuf,
    fetch: Fetch,
    list: Refreshed,
}

/// An event counts only when the artist is one of its acts: the search also finds tribute bands and
/// festivals that only mention them.
fn item(event: &Value, artist: &str) -> Option<Value> {
    let inside = &event["_embedded"];
    let mut acts = inside["attractions"]
        .as_array()?
        .iter()
        .filter_map(|act| act["name"].as_str());
    let wanted = comparable(artist);
    if !acts.any(|act| comparable(act) == wanted) {
        return None;
    }
    let start = &event["dates"]["start"];
    let date = start["localDate"].as_str()?;
    let venue = &inside["venues"][0];
    let text = |value: &Value| value.as_str().unwrap_or("").to_string();
    let mut images: Vec<&Value> = event["images"].as_array().into_iter().flatten().collect();
    let width = |image: &&Value| image["width"].as_i64().unwrap_or(0);
    images.sort_by_key(width);
    let wide = images
        .iter()
        .find(|image| image["ratio"] == "16_9" && width(image) >= WIDE_ENOUGH);
    let image = wide.or(images.first()).map(|image| &image["url"]);
    Some(
        json!({"id": text(&event["id"]), "artist": artist, "name": text(&event["name"]), "date": date,
        "time": start["localTime"], "venue": text(&venue["name"]), "city": text(&venue["city"]["name"]),
        "url": text(&event["url"]), "image": image}),
    )
}

impl Shows {
    pub fn new(data: &Path, library: PathBuf, [key, place]: [String; 2], radius: i64, fetch: Fetch) -> Shows {
        Shows {
            key,
            place,
            radius,
            library,
            fetch,
            list: Refreshed::new(data.join("shows.json"), GOOD_FOR),
        }
    }

    pub fn answer(self: &Arc<Shows>) -> Option<Value> {
        if self.key.is_empty() || self.place.is_empty() {
            return None;
        }
        if self.list.starts() {
            let shows = self.clone();
            std::thread::spawn(move || {
                let artists = live(&shows.library).and_then(|library| artists(&library));
                let names = artists.map(|artists| artists.into_iter().map(|artist| artist.name).collect());
                let built = names.map(|names: Vec<String>| shows.build(&names, BETWEEN_REQUESTS));
                shows.list.finish(built.map_err(|e| e.to_string()));
            });
        }
        let today = Local::now().date_naive().to_string();
        Some(
            self.list
                .answer(|item| item["date"].as_str().is_some_and(|date| date >= today.as_str())),
        )
    }

    fn events(&self, artist: &str) -> Result<Vec<Value>, String> {
        let query = form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("apikey", &*self.key),
                ("keyword", artist),
                ("classificationName", "music"),
            ])
            .extend_pairs([
                ("latlong", &*self.place),
                ("radius", &self.radius.to_string()),
                ("unit", "miles"),
            ])
            .extend_pairs([("sort", "date,asc"), ("size", "20")])
            .finish();
        let mut found = (self.fetch)(&format!("{EVENTS}?{query}")).map_err(|failed| failed.message)?;
        Ok(match found["_embedded"]["events"].take() {
            Value::Array(events) => events,
            _ => Vec::new(),
        })
    }

    fn build(&self, artists: &[String], between: Duration) -> Vec<Value> {
        let (mut items, mut seen) = (Vec::new(), HashSet::new());
        for artist in artists {
            match self.events(artist) {
                Ok(events) => items.extend(events.iter().filter_map(|event| item(event, artist))),
                Err(why) => eprintln!("music-server: shows: {why}"),
            }
            std::thread::sleep(between);
        }
        items.retain(|item: &Value| seen.insert(item["id"].to_string()));
        let when = |item: &Value| [&item["date"], &item["time"]].map(|part| part.as_str().unwrap_or("").to_string());
        items.sort_by_cached_key(when);
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, act: &str, date: &str) -> Value {
        json!({"id": id, "name": "A night", "url": "https://example.com", "dates": {"start": {"localDate": date}},
            "images": [{"url": "small", "width": 100}, {"url": "wide", "width": 640, "ratio": "16_9"}],
            "_embedded": {"attractions": [{"name": act}], "venues": [{"name": "The Hall", "city": {"name": "Town"}}]}})
    }

    fn shows(folder: &Path, place: &str) -> Arc<Shows> {
        let fetch: Fetch = Arc::new(|url| {
            assert!(url.contains("latlong=1%2C2&radius=60&unit=miles"));
            Ok(if url.contains("keyword=Mira+Vale") {
                json!({"_embedded": {"events": [event("e2", "MIRA VALE", "2999-02-01"), event("e1", "Mira Vale", "2999-01-01"),
                    event("e3", "Mira Vale Tribute", "2999-01-02"), event("e1", "Mira Vale", "2999-01-01")]}})
            } else {
                json!({})
            })
        });
        let setup = ["key".into(), place.into()];
        Arc::new(Shows::new(folder, folder.join("library.db"), setup, 60, fetch))
    }

    #[test]
    fn only_the_artists_own_shows_are_kept_soonest_first() {
        let folder = tempfile::tempdir().unwrap();
        let shows = shows(folder.path(), "1,2");
        let items = shows.build(&["Mira Vale".into(), "Volt Hour".into()], Duration::ZERO);
        assert_eq!(
            items[0],
            json!({"id": "e1", "artist": "Mira Vale", "name": "A night", "date": "2999-01-01", "time": null,
                "venue": "The Hall", "city": "Town", "url": "https://example.com", "image": "wide"})
        );
        assert_eq!((items.len(), &items[1]["id"]), (2, &json!("e2")));
    }

    #[test]
    fn a_show_that_is_over_is_left_out_and_without_a_place_there_is_no_shelf() {
        let folder = tempfile::tempdir().unwrap();
        let kept = json!({"updated": crate::times::now(), "items": [{"date": "2001-01-01"}, {"date": "2999-01-01"}]});
        std::fs::write(folder.path().join("shows.json"), kept.to_string()).unwrap();
        assert_eq!(
            shows(folder.path(), "1,2").answer().unwrap()["items"],
            json!([{"date": "2999-01-01"}])
        );
        assert!(shows(folder.path(), "").answer().is_none());
    }
}
