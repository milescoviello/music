use serde::ser::{Error, SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

use crate::browse::{Answer, one};
use crate::catalogue::{Context, SONGS_AT_ONCE};
use crate::envelope::{SubsonicError, head};

pub struct SongsAnswer {
    pub key: &'static str,
    pub about: Map<String, Value>,
    pub ids: Vec<String>,
}

struct With<'a, T> {
    fields: &'a Map<String, Value>,
    key: &'a str,
    value: T,
}

impl<T: Serialize> Serialize for With<'_, T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.fields {
            map.serialize_entry(key, value)?;
        }
        map.serialize_entry(self.key, &self.value)?;
        map.end()
    }
}

struct Songs<'a> {
    context: &'a Context<'a>,
    ids: &'a [String],
}

impl Serialize for Songs<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut list = serializer.serialize_seq(None)?;
        for some in self.ids.chunks(SONGS_AT_ONCE) {
            let songs = self
                .context
                .songs_of(some)
                .map_err(|error| S::Error::custom(error.message))?;
            for song in songs {
                list.serialize_element(&song)?;
            }
        }
        list.end()
    }
}

impl SongsAnswer {
    pub fn whole(mut self, context: &Context) -> Answer {
        let songs = context.songs_of(&self.ids)?;
        self.about.insert("entry".into(), songs.into());
        one(self.key, self.about.into())
    }

    /// Written a few hundred songs at a time: 24,000 as one document took 400 MB for a 30 MB answer.
    pub fn json(&self, context: &Context) -> Result<String, SubsonicError> {
        let entry = With {
            fields: &self.about,
            key: "entry",
            value: Songs {
                context,
                ids: &self.ids,
            },
        };
        let response = With {
            fields: &head(true),
            key: self.key,
            value: entry,
        };
        let envelope = With {
            fields: &Map::new(),
            key: "subsonic-response",
            value: response,
        };
        serde_json::to_string(&envelope).map_err(|error| SubsonicError::new(0, error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalogue::Query;
    use crate::database::{Library, records};
    use crate::envelope::answer;
    use crate::state::{Config, State};

    #[test]
    fn songs_written_in_pieces_are_the_whole_answer() {
        let folder = tempfile::tempdir().unwrap();
        let library = Library::open(&folder.path().join("library.db")).unwrap();
        library
            .write(|t| {
                t.execute_batch(
                    "create table user_library (user_id text, library_id integer);
                     create table media_file (id text, title text, library_id integer, missing integer);
                     create table annotation (user_id text, item_id text, item_type text, rating integer);
                     insert into user_library values ('u1', 1);
                     with recursive n(i) as (select 0 union all select i + 1 from n where i < 1200)
                         insert into media_file select 'song-' || i, 'Song ' || i, 1, i = 7 from n;",
                )
            })
            .unwrap();
        let state = State::new(Config::from_env());
        let user = records(&library.read().unwrap(), "select 'u1' as id", [])
            .unwrap()
            .remove(0);
        let context = Context::new(&library, &state, user, Query::default(), String::new(), 0.0).unwrap();
        let mut ids: Vec<String> = (0..=1200).rev().map(|i| format!("song-{i}")).collect();
        ids.push("song-3".into());
        let asked = || SongsAnswer {
            key: "playlist",
            about: Map::from_iter([("name".to_string(), json!("Mix"))]),
            ids: ids.clone(),
        };
        let written: Value = serde_json::from_str(&asked().json(&context).unwrap()).unwrap();
        assert_eq!(written, answer(asked().whole(&context).unwrap(), None));
        let playlist = &written["subsonic-response"]["playlist"];
        let titles: Vec<&str> = playlist["entry"]
            .as_array()
            .unwrap()
            .iter()
            .map(|song| song["title"].as_str().unwrap())
            .collect();
        assert_eq!((titles.len(), titles[0], titles[1200]), (1201, "Song 1200", "Song 3"));
        assert!(!titles.contains(&"Song 7"));
    }
}
