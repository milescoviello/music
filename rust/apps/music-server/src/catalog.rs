use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::OptionalExtension;
use serde_json::{Value, json};

use crate::library::{Songs, live};
use crate::radar::MusicBrainz;
use crate::reply::{Answer, Refused, Reply, ok};
use crate::service::Service;
use crate::v1::Asked;
use crate::videos::picking::{core_words, norm};
use crate::videos::youtube_music::{Found, Kind, Named, YouTubeMusic};

const HAVE_KEPT: Duration = Duration::from_secs(600);
const RECORDS_KEPT: Duration = Duration::from_secs(86_400);
const PAGE: usize = 100;
const MOST_RELEASES: usize = 1000;
const NOT_THEIR_OWN: [&str; 10] = [
    "Compilation",
    "Live",
    "Remix",
    "DJ-mix",
    "Mixtape/Street",
    "Demo",
    "Interview",
    "Spokenword",
    "Audiobook",
    "Soundtrack",
];

type ByArtist = HashMap<String, HashSet<String>>;

#[derive(Default)]
struct Have {
    songs: ByArtist,
    albums: ByArtist,
}

impl Have {
    fn new(songs: &Songs) -> Have {
        let mut have = Have::default();
        for track in songs.iter() {
            let artists: HashSet<String> = [&track.artist, &track.album_artist]
                .iter()
                .map(|name| norm(name))
                .collect();
            for artist in artists.into_iter().filter(|artist| !artist.is_empty()) {
                have.songs
                    .entry(artist.clone())
                    .or_default()
                    .insert(core_words(&track.title));
                have.albums.entry(artist).or_default().insert(core_words(&track.album));
            }
        }
        have
    }

    fn has(by_artist: &ByArtist, artists: &[Named], title: &str) -> bool {
        let title = core_words(title);
        artists.iter().any(|artist| {
            by_artist
                .get(&norm(&artist.name))
                .is_some_and(|titles| titles.contains(&title))
        })
    }
}

type Records = Arc<Vec<Value>>;

pub struct Catalog {
    musicbrainz: Arc<MusicBrainz>,
    have: Mutex<Option<(Instant, Arc<Songs>, Arc<Have>)>>,
    records: Mutex<HashMap<String, (Instant, Records)>>,
}

fn names(artists: &[Named]) -> Vec<&str> {
    artists.iter().map(|artist| artist.name.as_str()).collect()
}

fn songs(found: &[Found], have: &Have) -> Vec<Value> {
    let named = found
        .iter()
        .filter(|song| !song.title.is_empty() && !song.artists.is_empty());
    let song = |song: &Found| {
        let album = song.album.as_ref();
        json!({"title": song.title, "artist": song.artists[0].name, "artists": names(&song.artists),
            "album": album.map(|album| &album.name), "albumId": album.and_then(|album| album.id.as_ref()),
            "seconds": song.seconds, "videoId": song.video_id, "cover": song.cover,
            "have": Have::has(&have.songs, &song.artists, &song.title)})
    };
    named.map(song).collect()
}

fn albums(found: &[Found], have: &Have) -> Vec<Value> {
    let is_whole = |album: &&Found| !album.title.is_empty() && !album.artists.is_empty() && album.album_id.is_some();
    let album = |album: &Found| {
        json!({"title": album.title, "artist": album.artists[0].name, "artists": names(&album.artists),
            "year": album.year, "type": album.album_kind.as_deref().unwrap_or("Album"), "albumId": album.album_id,
            "cover": album.cover, "have": Have::has(&have.albums, &album.artists, &album.title)})
    };
    found.iter().filter(is_whole).map(album).collect()
}

fn records(groups: &[Value], have: &Have, artist: &str) -> Vec<Value> {
    let text = |group: &Value, name: &str| group[name].as_str().unwrap_or("").to_string();
    let date = |group: &Value| Some(text(group, "first-release-date")).filter(|date| !date.is_empty());
    let mut groups: Vec<&Value> = groups.iter().collect();
    groups.sort_by_key(|group| date(group).unwrap_or_else(|| "9999".into()));
    let mut seen = HashSet::new();
    let is_theirs = |group: &&Value| {
        let kinds = group["secondary-types"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        let title = core_words(&text(group, "title"));
        ["Album", "EP"].contains(&text(group, "primary-type").as_str())
            && !kinds.into_iter().any(|kind| NOT_THEIR_OWN.contains(&kind))
            && !title.is_empty()
            && seen.insert(title)
    };
    let by = [Named {
        name: artist.into(),
        id: None,
    }];
    let record = |group: &Value| {
        let title = text(group, "title");
        let year = date(group).map(|date| date.chars().take(4).collect::<String>());
        json!({"title": title, "type": group["primary-type"], "year": year, "mbid": group["id"],
            "have": Have::has(&have.albums, &by, &title)})
    };
    groups.into_iter().filter(is_theirs).map(record).collect()
}

impl Catalog {
    pub fn new(musicbrainz: Arc<MusicBrainz>) -> Catalog {
        Catalog {
            musicbrainz,
            have: Mutex::default(),
            records: Mutex::default(),
        }
    }

    fn have(&self, songs: Arc<Songs>) -> Arc<Have> {
        let mut kept = self.have.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, of, have)) = &*kept
            && Arc::ptr_eq(of, &songs)
            && at.elapsed() < HAVE_KEPT
        {
            return have.clone();
        }
        let have = Arc::new(Have::new(&songs));
        *kept = Some((Instant::now(), songs, have.clone()));
        have
    }

    pub fn search(
        &self,
        music: &YouTubeMusic,
        library: Arc<Songs>,
        query: &str,
        limit: usize,
    ) -> Result<Value, String> {
        if query.is_empty() {
            return Ok(json!({"songs": [], "albums": []}));
        }
        let (found_songs, found_albums) = std::thread::scope(|scope| {
            let albums = scope.spawn(|| music.search(query, Kind::Albums));
            let songs = music.search(query, Kind::Songs);
            (
                songs,
                albums.join().unwrap_or_else(|_| Err("the search stopped".into())),
            )
        });
        let have = self.have(library);
        let (mut songs, mut albums) = (songs(&found_songs?, &have), albums(&found_albums?, &have));
        songs.truncate(limit);
        albums.truncate(limit);
        Ok(json!({"songs": songs, "albums": albums}))
    }

    pub fn album(&self, music: &YouTubeMusic, library: Arc<Songs>, id: &str) -> Result<Option<Value>, String> {
        let Some(album) = music.album(id)? else {
            return Ok(None);
        };
        let have = self.have(library);
        let songs: Vec<Value> = album
            .songs
            .iter()
            .map(|song| {
                let artists = if song.artists.is_empty() { &album.artists } else { &song.artists };
                json!({"title": song.title, "seconds": song.seconds, "have": Have::has(&have.songs, artists, &song.title)})
            })
            .collect();
        Ok(Some(
            json!({"title": album.title, "artist": album.artists.first().map(|artist| &artist.name), "year": album.year,
                "tracks": album.tracks, "songs": songs, "have": Have::has(&have.albums, &album.artists, &album.title)}),
        ))
    }

    fn id_of(&self, name: &str) -> Result<Option<String>, String> {
        if name.is_empty() {
            return Ok(None);
        }
        let query = format!("artist:\"{name}\"");
        let found = self
            .musicbrainz
            .ask_patiently("artist", &[("query", &query), ("limit", "5")])?;
        let artists = found["artists"].as_array().map_or(&[][..], Vec::as_slice);
        let exact = artists
            .iter()
            .find(|artist| norm(artist["name"].as_str().unwrap_or("")) == norm(name));
        Ok(exact
            .or(artists.first())
            .and_then(|artist| artist["id"].as_str())
            .map(String::from))
    }

    /// Official releases gathered into their albums: asked for the albums themselves, MusicBrainz
    /// cannot leave out the bootlegs and promo discs.
    fn releases(&self, id: &str) -> Result<Records, String> {
        let kept = self.records.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned();
        if let Some((at, records)) = kept
            && at.elapsed() < RECORDS_KEPT
        {
            return Ok(records);
        }
        let (mut groups, mut seen) = (Vec::new(), HashSet::new());
        for offset in (0..MOST_RELEASES).step_by(PAGE) {
            let (count, from) = (PAGE.to_string(), offset.to_string());
            let query = [
                ("artist", id),
                ("status", "official"),
                ("type", "album|ep"),
                ("inc", "release-groups"),
            ];
            let query = [&query[..], &[("limit", &count), ("offset", &from)]].concat();
            let page = self.musicbrainz.ask_patiently("release", &query)?;
            for release in page["releases"].as_array().into_iter().flatten() {
                let group = &release["release-group"];
                if let Some(id) = group["id"].as_str()
                    && seen.insert(id.to_string())
                {
                    groups.push(group.clone());
                }
            }
            if offset + PAGE >= page["release-count"].as_u64().unwrap_or(0) as usize {
                break;
            }
        }
        let groups = Arc::new(groups);
        let mut records = self.records.lock().unwrap_or_else(|p| p.into_inner());
        records.insert(id.to_string(), (Instant::now(), groups.clone()));
        Ok(groups)
    }

    fn artist(&self, library: Arc<Songs>, tagged: Option<String>, name: &str) -> Result<Value, String> {
        let id = match tagged {
            Some(id) => Some(id),
            None => self.id_of(name)?,
        };
        let Some(id) = id else {
            return Ok(json!({"artist": name, "albums": []}));
        };
        let groups = self.releases(&id)?;
        Ok(json!({"artist": name, "mbid": id, "albums": records(&groups, &self.have(library), name)}))
    }
}

fn tagged_id(service: &Service, artist: &str) -> Result<Option<String>, Refused> {
    let library = live(&service.config.library_db)?;
    let query = "select mbz_artist_id from artist where id = ?";
    let id: Option<Option<String>> = library.query_row(query, [artist], |row| row.get(0)).optional()?;
    Ok(id.flatten().filter(|id| !id.is_empty()))
}

pub fn answer(service: &Service, asked: &Asked) -> Option<Answer> {
    let (catalog, music, query) = (&service.catalog, &service.videos.youtube_music, asked.query);
    let failed = |why: String| Refused::new(502, why);
    let answered = match asked.path {
        ["catalog", "search"] => {
            let limit = query.count("limit", 12, 30);
            let found = catalog.search(music, service.songs(), query.text("q").trim(), limit);
            found.map_err(failed).and_then(ok)
        }
        ["catalog", "albums", id] => catalog
            .album(music, service.songs(), id)
            .map_err(failed)
            .and_then(|album| {
                album
                    .map(|album| Reply::json(200, &album))
                    .ok_or_else(|| Refused::new(404, "no such album"))
            }),
        ["catalog", "artist"] => tagged_id(service, query.text("id")).and_then(|tagged| {
            let found = catalog.artist(service.songs(), tagged, query.text("name"));
            found.map_err(failed).and_then(ok)
        }),
        _ => return None,
    };
    Some(answered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::Fetch;
    use crate::testing;

    fn library() -> Arc<Songs> {
        let track = |id: &str, title: &str, artist: &str, album: &str| crate::library::Track {
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            album_artist: "Glass Harbor".into(),
            ..testing::track(id)
        };
        Arc::new(Songs::new(vec![
            track("a", "Low Tide (Remastered 2011)", "Glass Harbor", "Salt Year"),
            track("b", "Paper Moons", "Guest Singer", "Night Ferry"),
        ]))
    }

    fn by(name: &str) -> Vec<Named> {
        vec![Named {
            name: name.into(),
            id: None,
        }]
    }

    #[test]
    fn a_song_or_album_is_had_whatever_its_version() {
        let have = Have::new(&library());
        for (kind, artist, title, expected) in [
            (&have.songs, "glass harbor", "Low Tide - Radio Edit", true),
            (&have.songs, "Glass Harbor", "Paper Moons", true),
            (&have.songs, "Glass Harbor", "High Tide", false),
            (&have.albums, "Glass Harbor", "Night Ferry (Deluxe)", true),
            (&have.albums, "Other Band", "Salt Year", false),
        ] {
            assert_eq!(Have::has(kind, &by(artist), title), expected, "{title}");
        }
    }

    #[test]
    fn what_was_found_says_whether_the_library_has_it() {
        let have = Have::new(&library());
        let found = [
            Found {
                title: "Low Tide".into(),
                artists: by("Glass Harbor"),
                album: Some(Named {
                    name: "Salt Year".into(),
                    id: Some("MPREb_1".into()),
                }),
                album_id: Some("MPREb_9".into()),
                ..Found::default()
            },
            Found {
                title: "No Artist".into(),
                ..Found::default()
            },
            Found {
                title: "No Page".into(),
                artists: by("Glass Harbor"),
                ..Found::default()
            },
        ];
        let songs = songs(&found, &have);
        assert_eq!(
            (songs.len(), &songs[0]["albumId"], &songs[0]["have"]),
            (2, &json!("MPREb_1"), &json!(true))
        );
        let albums = albums(&found, &have);
        assert_eq!(
            (albums.len(), &albums[0]["type"], &albums[0]["have"]),
            (1, &json!("Album"), &json!(false))
        );
    }

    #[test]
    fn an_artists_own_records_are_listed_once_each_earliest_first() {
        let group = |id: &str, title: &str, kind: &str, other: &[&str], date: &str| {
            json!({"release-group": {"id": id, "title": title, "primary-type": kind, "secondary-types": other,
                "first-release-date": date}})
        };
        let releases = json!([
            group("2", "Night Ferry", "Album", &[], "2012-03-01"),
            group("1", "Salt Year", "Album", &[], "2009"),
            group("3", "Live at the Pier", "Album", &["Live"], ""),
            group("4", "Greatest", "Album", &["Compilation"], ""),
            group("5", "Salt Year", "Album", &[], "2019"),
            group("1", "Salt Year", "Album", &[], "2009"),
            group("6", "Quiet Hours", "EP", &[], "2014"),
            group("7", "Low Tide", "Single", &[], "2008")
        ]);
        let fetch: Fetch = Arc::new(move |url| {
            Ok(if url.contains("/artist?") {
                json!({"artists": [{"id": "x", "name": "Glass Harbour"}, {"id": "mb", "name": "GLASS harbor"}]})
            } else {
                assert!(url.contains("artist=mb&") && url.contains("offset=0"));
                json!({"releases": releases, "release-count": 8})
            })
        });
        let catalog = Catalog::new(Arc::new(MusicBrainz::at_once(fetch)));
        let answer = catalog.artist(library(), None, "Glass Harbor").unwrap();
        let albums = answer["albums"].as_array().unwrap();
        let told: Vec<_> = albums
            .iter()
            .map(|album| (&album["title"], &album["year"], &album["have"]))
            .collect();
        assert_eq!(
            told,
            [
                (&json!("Salt Year"), &json!("2009"), &json!(true)),
                (&json!("Night Ferry"), &json!("2012"), &json!(true)),
                (&json!("Quiet Hours"), &json!("2014"), &json!(false))
            ]
        );
    }
}
