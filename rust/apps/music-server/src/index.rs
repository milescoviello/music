use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use half::f16;
use regex::Regex;
use serde::Serialize;

use crate::config::TAGS;
use crate::numbers::rounded;
use crate::store::IndexRow;

const DIMENSIONS: usize = TAGS.len();
type Vector = [f32; DIMENSIONS];

static BRACKET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*[a-zA-Z ]+)[(\[].+[)\]]$").expect("a valid pattern"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(" +").expect("a valid pattern"));

pub fn clean_title(title: &str) -> String {
    let kept = if BRACKET.is_match(title) {
        title.rfind(['(', '[']).map_or(title, |at| &title[..at])
    } else {
        title
    };
    SPACES.replace_all(kept, " ").trim().to_lowercase()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    pub id: String,
    #[serde(serialize_with = "five_places")]
    pub distance: f64,
}

fn five_places<S: serde::Serializer>(distance: &f64, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_f64(rounded(*distance, 5))
}

#[derive(Debug, Serialize)]
pub struct Tag {
    pub tag: &'static str,
    pub score: f64,
}

#[derive(Default)]
struct Groups {
    ids: Vec<String>,
    units: Vec<Vector>,
    owners: Vec<String>,
    row: HashMap<String, usize>,
}

#[derive(Default)]
pub struct Index {
    ids: Vec<String>,
    row: HashMap<String, usize>,
    artist: Vec<String>,
    track_artist: Vec<String>,
    song: Vec<String>,
    plays: Vec<i64>,
    raw: Vec<Vector>,
    unit: Vec<Vector>,
    albums: Groups,
    artists: Groups,
}

struct Picking<'a> {
    limit: usize,
    skip: HashSet<usize>,
    avoid_artist: Option<&'a str>,
    avoid_songs: HashSet<&'a str>,
    max_distance: Option<f64>,
    per_artist: Option<usize>,
}

fn dot(a: &Vector, b: &Vector) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn normalised(vector: &Vector) -> Vector {
    let norm = dot(vector, vector).sqrt();
    if norm == 0.0 { *vector } else { vector.map(|v| v / norm) }
}

fn mean(vectors: impl ExactSizeIterator<Item = Vector>) -> Vector {
    let count = vectors.len() as f32;
    let mut sum = [0.0f32; DIMENSIONS];
    for vector in vectors {
        for (s, v) in sum.iter_mut().zip(vector) {
            *s += v;
        }
    }
    sum.map(|s| s / count)
}

fn along_the_circle(a: &Vector, b: &Vector, t: f64) -> Vector {
    let angle = (dot(a, b) as f64).clamp(-1.0, 1.0).acos();
    if angle < 1e-6 {
        return *a;
    }
    let (from, to) = (((1.0 - t) * angle).sin(), (t * angle).sin());
    std::array::from_fn(|i| ((from * a[i] as f64 + to * b[i] as f64) / angle.sin()) as f32)
}

fn nearest_first(distances: &[f32]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..distances.len()).collect();
    order.sort_by(|a, b| distances[*a].total_cmp(&distances[*b]));
    order
}

fn distances(units: &[Vector], from: &Vector) -> Vec<f32> {
    units.iter().map(|unit| 1.0 - dot(unit, from)).collect()
}

impl Groups {
    fn of(keys: &[String], owners: &[String], units: &[Vector]) -> Groups {
        let mut groups = Groups::default();
        let mut members: Vec<Vec<usize>> = Vec::new();
        for (at, key) in keys.iter().enumerate().filter(|(_, key)| !key.is_empty()) {
            match groups.row.get(key) {
                Some(&group) => members[group].push(at),
                None => {
                    groups.row.insert(key.clone(), members.len());
                    groups.ids.push(key.clone());
                    groups.owners.push(owners[at].clone());
                    members.push(vec![at]);
                }
            }
        }
        groups.units = members
            .iter()
            .map(|rows| normalised(&mean(rows.iter().map(|&row| units[row]))))
            .collect();
        groups
    }

    fn near(&self, id: &str, limit: usize, other_owners_only: bool) -> Option<Vec<Hit>> {
        let row = *self.row.get(id)?;
        let distances = distances(&self.units, &self.units[row]);
        Some(
            nearest_first(&distances)
                .into_iter()
                .filter(|&at| at != row && !(other_owners_only && self.owners[at] == self.owners[row]))
                .take(limit)
                .map(|at| Hit {
                    id: self.ids[at].clone(),
                    distance: distances[at] as f64,
                })
                .collect(),
        )
    }
}

impl Index {
    pub fn new(rows: Vec<IndexRow>) -> Index {
        let mut index = Index::default();
        let mut album = Vec::with_capacity(rows.len());
        for row in rows {
            let (bytes, rest) = row.vector.as_chunks::<4>();
            let values: Vec<f32> = bytes.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let Ok(vector) = Vector::try_from(values) else { continue };
            if !rest.is_empty() || vector.iter().any(|v| !v.is_finite()) {
                continue;
            }
            index.row.insert(row.id.clone(), index.ids.len());
            index.ids.push(row.id);
            index.song.push(format!(
                "{}\u{1f}{}",
                clean_title(&row.title),
                row.artist.to_lowercase()
            ));
            index.artist.push(row.artist_id);
            index.track_artist.push(row.track_artist_id);
            index.plays.push(row.plays);
            index.unit.push(normalised(&vector));
            index.raw.push(vector);
            album.push(row.album_id);
        }
        index.albums = Groups::of(&album, &index.artist, &index.unit);
        index.artists = Groups::of(&index.artist, &index.artist, &index.unit);
        index
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn artist_of(&self, id: &str) -> Option<&str> {
        let row = *self.row.get(id)?;
        let track_artist = self.track_artist[row].as_str();
        Some(if track_artist.is_empty() {
            &self.artist[row]
        } else {
            track_artist
        })
    }

    pub fn closeness(&self, a: &str, b: &str) -> Option<f32> {
        Some(dot(&self.unit[*self.row.get(a)?], &self.unit[*self.row.get(b)?]))
    }

    pub fn similar(&self, id: &str, limit: usize, exclude_artist: bool, max_distance: Option<f64>) -> Option<Vec<Hit>> {
        let row = *self.row.get(id)?;
        Some(self.pick(
            &distances(&self.unit, &self.unit[row]),
            Picking {
                limit,
                skip: HashSet::from([row]),
                avoid_artist: exclude_artist.then_some(self.artist[row].as_str()),
                avoid_songs: HashSet::from([self.song[row].as_str()]),
                max_distance,
                per_artist: None,
            },
        ))
    }

    pub fn distant(&self, id: &str, limit: usize) -> Option<Vec<Hit>> {
        let row = *self.row.get(id)?;
        let distances = distances(&self.unit, &self.unit[row]);
        let order = nearest_first(&distances);
        let mut band: Vec<usize> = order
            .into_iter()
            .take(600)
            .skip(30)
            .filter(|&at| self.artist[at] != self.artist[row] && self.song[at] != self.song[row])
            .collect();
        band.sort_by_key(|&at| self.plays[at] != 0);
        let mut picked = Vec::new();
        let mut per_artist: HashMap<&str, usize> = HashMap::new();
        let mut songs: HashSet<&str> = HashSet::new();
        for at in band {
            let count = per_artist.entry(&self.artist[at]).or_default();
            if picked.len() >= limit {
                break;
            }
            if *count >= 2 || !songs.insert(&self.song[at]) {
                continue;
            }
            *count += 1;
            picked.push(self.hit(at, &distances));
        }
        Some(picked)
    }

    pub fn radio(&self, seeds: &[String], exclude: &[String], limit: usize) -> Option<Vec<Hit>> {
        let rows: Vec<usize> = seeds.iter().filter_map(|seed| self.row.get(seed).copied()).collect();
        if rows.is_empty() {
            return None;
        }
        let centre = normalised(&mean(rows.iter().map(|&row| self.unit[row])));
        let excluded = exclude.iter().filter_map(|id| self.row.get(id).copied());
        let skip: HashSet<usize> = rows.iter().copied().chain(excluded).collect();
        let avoid_songs = skip.iter().map(|&row| self.song[row].as_str()).collect();
        Some(self.pick(
            &distances(&self.unit, &centre),
            Picking {
                limit,
                skip,
                avoid_artist: None,
                avoid_songs,
                max_distance: None,
                per_artist: Some(2),
            },
        ))
    }

    pub fn path(&self, from: &str, to: &str, steps: usize) -> Option<Vec<Hit>> {
        let (a, b) = (*self.row.get(from)?, *self.row.get(to)?);
        if a == b {
            return None;
        }
        let mut used = HashSet::from([a, b]);
        let mut songs = HashSet::from([self.song[a].as_str(), self.song[b].as_str()]);
        let mut previous_artist = self.artist[a].as_str();
        let mut hits = Vec::with_capacity(steps);
        for step in 1..=steps {
            let point = along_the_circle(&self.unit[a], &self.unit[b], step as f64 / (steps + 1) as f64);
            let distances = distances(&self.unit, &point);
            let next = nearest_first(&distances).into_iter().find(|at| {
                !used.contains(at) && !songs.contains(self.song[*at].as_str()) && self.artist[*at] != previous_artist
            });
            if let Some(at) = next {
                used.insert(at);
                songs.insert(&self.song[at]);
                previous_artist = &self.artist[at];
                hits.push(self.hit(at, &distances));
            }
        }
        Some(hits)
    }

    pub fn tags(&self, id: &str, limit: usize) -> Option<Vec<Tag>> {
        let scores = &self.raw[*self.row.get(id)?];
        let mut order: Vec<usize> = (0..DIMENSIONS).collect();
        order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
        Some(
            order
                .into_iter()
                .take(limit)
                .map(|at| Tag {
                    tag: TAGS[at],
                    score: rounded(scores[at] as f64, 4),
                })
                .collect(),
        )
    }

    pub fn tagged(&self, tag: &str, limit: usize) -> Option<Vec<Hit>> {
        let wanted = tag.to_lowercase();
        let column = TAGS.iter().rposition(|name| name.to_lowercase() == wanted)?;
        if self.ids.is_empty() {
            return None;
        }
        let distances: Vec<f32> = self.raw.iter().map(|scores| 1.0 - scores[column]).collect();
        Some(self.pick(
            &distances,
            Picking {
                limit,
                skip: HashSet::new(),
                avoid_artist: None,
                avoid_songs: HashSet::new(),
                max_distance: None,
                per_artist: Some(2),
            },
        ))
    }

    pub fn similar_albums(&self, id: &str, limit: usize, exclude_artist: bool) -> Option<Vec<Hit>> {
        self.albums.near(id, limit, exclude_artist)
    }

    pub fn similar_artists(&self, id: &str, limit: usize) -> Option<Vec<Hit>> {
        self.artists.near(id, limit, false)
    }

    fn hit(&self, at: usize, distances: &[f32]) -> Hit {
        Hit {
            id: self.ids[at].clone(),
            distance: distances[at] as f64,
        }
    }

    fn pick<'a>(&'a self, distances: &[f32], mut picking: Picking<'a>) -> Vec<Hit> {
        let mut hits = Vec::new();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for at in nearest_first(distances) {
            if hits.len() >= picking.limit || picking.max_distance.is_some_and(|most| distances[at] as f64 > most) {
                break;
            }
            let (artist, song) = (self.artist[at].as_str(), self.song[at].as_str());
            if picking.skip.contains(&at) || picking.avoid_songs.contains(song) || picking.avoid_artist == Some(artist)
            {
                continue;
            }
            let count = counts.entry(artist).or_default();
            if picking.per_artist.is_some_and(|most| *count >= most) {
                continue;
            }
            *count += 1;
            picking.avoid_songs.insert(song);
            hits.push(self.hit(at, distances));
        }
        hits
    }
}

/// None when any reading is not a finite number: those were measured by a meter that diverged at
/// 96 kHz, and one in an answer makes it invalid JSON.
pub fn stored_levels(blob: &[u8]) -> Option<Vec<f32>> {
    let (readings, _) = blob.as_chunks::<2>();
    let levels: Vec<f32> = readings.iter().map(|b| f16::from_le_bytes(*b).to_f32()).collect();
    levels.iter().all(|level| level.is_finite()).then_some(levels)
}

pub fn bucket_levels(levels: &[f32], points: usize) -> Vec<f64> {
    let count = levels.len();
    if points == 0 || count <= points {
        return levels.iter().map(|level| rounded(*level as f64, 1)).collect();
    }
    (0..points)
        .map(|at| {
            let (lower, upper) = (at * count / points, (at + 1) * count / points);
            let bucket = &levels[lower..upper.max(lower + 1)];
            let mean = bucket.iter().map(|level| *level as f64).sum::<f64>() / bucket.len() as f64;
            rounded(mean, 1)
        })
        .collect()
}

#[cfg(test)]
mod tests;
