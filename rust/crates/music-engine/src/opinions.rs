//! What the user thinks of songs, albums and artists: scores out of ten, notes, and picks
//! between two songs, from which the rest are placed. (Swift: `Opinions`.)
//!
//! Every opinion is an event in a log shared by the devices; the ledger is the log replayed,
//! and the ranking a Bradley-Terry fit of the picks, started from what the listening and the
//! scores given suggest, and put on the ten-point scale by the scores given.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use music_core::models::{Album, Song};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum About {
    Song,
    Album,
    Artist,
}

impl About {
    pub fn raw(self) -> &'static str {
        match self {
            About::Song => "song",
            About::Album => "album",
            About::Artist => "artist",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Item {
    pub about: About,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(rename = "albumID", default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(rename = "artistID", default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(rename = "coverArt", default, skip_serializing_if = "Option::is_none")]
    pub cover_art: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Subject {
    pub about: About,
    pub key: String,
}

impl Item {
    pub fn subject(&self) -> Subject {
        let key = match self.about {
            About::Song | About::Album => crate::mix::identity(&self.title, self.artist.as_deref()),
            About::Artist => self.title.trim().to_lowercase(),
        };
        Subject { about: self.about, key }
    }

    pub fn song(song: &Song) -> Item {
        Item {
            about: About::Song,
            id: song.id.clone(),
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: song.album.clone(),
            album_id: song.album_id.clone(),
            artist_id: song.artist_id.clone(),
            cover_art: song.cover_art.clone(),
            duration: song.duration,
        }
    }

    pub fn album(album: &Album) -> Item {
        Item {
            about: About::Album,
            id: album.id.clone(),
            title: album.name.clone(),
            artist: album.artist.clone(),
            album: None,
            album_id: Some(album.id.clone()),
            artist_id: album.artist_id.clone(),
            cover_art: album.cover_art.clone(),
            duration: None,
        }
    }

    pub fn album_ref(id: &str, name: &str, artist: Option<&str>, cover: Option<&str>) -> Item {
        Item {
            about: About::Album,
            id: id.into(),
            title: name.into(),
            artist: artist.map(String::from),
            album: None,
            album_id: Some(id.into()),
            artist_id: None,
            cover_art: cover.map(String::from),
            duration: None,
        }
    }

    pub fn artist(id: &str, name: &str, cover: Option<&str>) -> Item {
        Item {
            about: About::Artist,
            id: id.into(),
            title: name.into(),
            artist: None,
            album: None,
            album_id: None,
            artist_id: Some(id.into()),
            cover_art: cover.map(String::from),
            duration: None,
        }
    }

    /// The song an item stands for, for playing it.
    pub fn as_song(&self) -> Song {
        let mut song = crate::models::song(&self.id, &self.title);
        song.album = self.album.clone();
        song.album_id = self.album_id.clone();
        song.artist = self.artist.clone();
        song.artist_id = self.artist_id.clone();
        song.cover_art = self.cover_art.clone();
        song.duration = self.duration;
        song
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    A,
    B,
    Tie,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Score,
    Note,
    Pick,
    Unpick,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub kind: Kind,
    /// Seconds since 1970.
    pub at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Outcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<String>,
}

fn now_unix() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string().to_uppercase()
}

impl Event {
    fn base(kind: Kind) -> Event {
        Event {
            id: new_id(),
            kind,
            at: now_unix(),
            item: None,
            score: None,
            text: None,
            a: None,
            b: None,
            result: None,
            from: None,
            pick: None,
        }
    }

    pub fn score(value: Option<f64>, item: &Item) -> Event {
        Event {
            item: Some(item.clone()),
            score: value.map(tenth),
            ..Self::base(Kind::Score)
        }
    }

    pub fn note(text: &str, item: &Item) -> Event {
        Event {
            item: Some(item.clone()),
            text: Some(text.to_string()),
            ..Self::base(Kind::Note)
        }
    }

    pub fn pick(a: &Item, b: &Item, result: Outcome, from: Option<Source>) -> Event {
        Event {
            a: Some(a.clone()),
            b: Some(b.clone()),
            result: Some(result),
            from: from.map(|s| s.raw().to_string()),
            ..Self::base(Kind::Pick)
        }
    }

    pub fn unpick(id: &str) -> Event {
        Event {
            pick: Some(id.to_string()),
            ..Self::base(Kind::Unpick)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Close,
    Played,
    Album,
    Artist,
    Queue,
}

impl Source {
    pub fn raw(self) -> &'static str {
        match self {
            Source::Close => "close",
            Source::Played => "played",
            Source::Album => "album",
            Source::Artist => "artist",
            Source::Queue => "queue",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Source> {
        [
            Source::Close,
            Source::Played,
            Source::Album,
            Source::Artist,
            Source::Queue,
        ]
        .into_iter()
        .find(|s| s.raw() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Source::Close => "Close in Score",
            Source::Played => "Most Played",
            Source::Album => "This Album",
            Source::Artist => "This Artist",
            Source::Queue => "The Queue",
        }
    }
}

pub fn tenth(value: f64) -> f64 {
    (value.clamp(0.0, 10.0) * 10.0).round() / 10.0
}

pub fn text(value: f64) -> String {
    let tenths = (tenth(value) * 10.0).round() as i64;
    format!("{}.{}", tenths / 10, tenths % 10)
}

pub fn stars_for(score: f64) -> i64 {
    ((tenth(score) / 2.0 - 0.0001).ceil() as i64).clamp(1, 5)
}

pub fn guess_from_stars(stars: i64) -> Option<f64> {
    (stars > 0).then(|| (stars.min(5) * 2 - 1) as f64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    Yours,
    Picks,
    Guess,
    Stars,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub value: f64,
    pub basis: Basis,
}

impl Score {
    pub fn text(&self) -> String {
        text(self.value)
    }
}

pub fn score_of(subject: &Subject, ledger: &Ledger, ranking: &Ranking, stars: i64) -> Option<Score> {
    if let Some(given) = ledger.scores.get(subject) {
        return Some(Score {
            value: given.value,
            basis: Basis::Yours,
        });
    }
    if let Some(placed) = ranking.score(subject) {
        return Some(Score {
            value: placed,
            basis: Basis::Picks,
        });
    }
    if let Some(guess) = ranking.entry(subject).and_then(|e| e.guess) {
        return Some(Score {
            value: guess,
            basis: Basis::Guess,
        });
    }
    guess_from_stars(stars).map(|value| Score {
        value,
        basis: Basis::Stars,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Listening {
    pub plays: f64,
    pub skips: f64,
}

pub const HEARD_LATELY: f64 = 0.5;

pub fn listening_weight(at_unix: f64, now_unix: f64) -> f64 {
    0.5f64.powf((now_unix - at_unix).max(0.0) / 86_400.0 / crate::mix::HALF_LIFE_DAYS)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    pub value: f64,
    pub at: f64,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub text: String,
    pub at: f64,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub id: String,
    pub a: Subject,
    pub b: Subject,
    pub result: Outcome,
    pub at: f64,
    pub from: Option<Source>,
}

/// The log replayed: the latest score and note of each, every pick not taken back.
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    pub scores: HashMap<Subject, Given>,
    pub notes: HashMap<Subject, Note>,
    pub picks: Vec<Pick>,
    pub items: HashMap<Subject, Item>,
}

impl Ledger {
    pub fn new(events: &[Event]) -> Ledger {
        let mut ordered: Vec<&Event> = events.iter().collect();
        ordered.sort_by(|x, y| {
            x.at.partial_cmp(&y.at)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| x.id.cmp(&y.id))
        });
        let undone: HashSet<&str> = ordered
            .iter()
            .filter(|e| e.kind == Kind::Unpick)
            .filter_map(|e| e.pick.as_deref())
            .collect();
        let mut ledger = Ledger::default();
        for event in ordered {
            match event.kind {
                Kind::Score => {
                    let Some(item) = &event.item else { continue };
                    let subject = item.subject();
                    ledger.items.insert(subject.clone(), item.clone());
                    match event.score {
                        Some(value) => {
                            ledger.scores.insert(
                                subject,
                                Given {
                                    value: tenth(value),
                                    at: event.at,
                                    item: item.clone(),
                                },
                            );
                        }
                        None => {
                            ledger.scores.remove(&subject);
                        }
                    }
                }
                Kind::Note => {
                    let Some(item) = &event.item else { continue };
                    let subject = item.subject();
                    ledger.items.insert(subject.clone(), item.clone());
                    let text = event.text.as_deref().unwrap_or("").trim().to_string();
                    if text.is_empty() {
                        ledger.notes.remove(&subject);
                    } else {
                        ledger.notes.insert(
                            subject,
                            Note {
                                text,
                                at: event.at,
                                item: item.clone(),
                            },
                        );
                    }
                }
                Kind::Pick => {
                    let (Some(a), Some(b), Some(result)) = (&event.a, &event.b, event.result) else {
                        continue;
                    };
                    if undone.contains(event.id.as_str()) || a.subject() == b.subject() {
                        continue;
                    }
                    ledger.items.insert(a.subject(), a.clone());
                    ledger.items.insert(b.subject(), b.clone());
                    ledger.picks.push(Pick {
                        id: event.id.clone(),
                        a: a.subject(),
                        b: b.subject(),
                        result,
                        at: event.at,
                        from: event.from.as_deref().and_then(Source::from_raw),
                    });
                }
                Kind::Unpick => {}
            }
        }
        ledger
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub strength: f64,
    pub games: usize,
    pub wins: f64,
    pub rank: Option<usize>,
    pub score: Option<f64>,
    pub start: Option<f64>,
    pub picks_alone: Option<f64>,
    pub guess: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct Ranking {
    pub entries: HashMap<Subject, Entry>,
    pub order: Vec<Subject>,
}

/// After this many picks a song is placed on the scale.
pub const PLACED_AT: usize = 4;
/// With this many placed, the listening and scores suggest where the rest start.
pub const LEARNS_FROM: usize = 20;

impl Ranking {
    pub fn new(
        picks: &[Pick],
        anchors: &HashMap<Subject, (f64, f64)>,
        listening: &HashMap<Subject, Listening>,
    ) -> Ranking {
        let mut index: HashMap<Subject, usize> = HashMap::new();
        let mut subjects: Vec<Subject> = Vec::new();
        let number = |s: &Subject, index: &mut HashMap<Subject, usize>, subjects: &mut Vec<Subject>| -> usize {
            if let Some(found) = index.get(s) {
                return *found;
            }
            index.insert(s.clone(), subjects.len());
            subjects.push(s.clone());
            subjects.len() - 1
        };
        let mut wins: Vec<f64> = Vec::new();
        let mut games: Vec<usize> = Vec::new();
        let mut met: Vec<HashMap<usize, f64>> = Vec::new();
        for pick in picks.iter().filter(|p| p.result != Outcome::Skip) {
            let a = number(&pick.a, &mut index, &mut subjects);
            let b = number(&pick.b, &mut index, &mut subjects);
            while wins.len() < subjects.len() {
                wins.push(0.0);
                games.push(0);
                met.push(HashMap::new());
            }
            match pick.result {
                Outcome::A => wins[a] += 1.0,
                Outcome::B => wins[b] += 1.0,
                _ => {
                    wins[a] += 0.5;
                    wins[b] += 0.5;
                }
            }
            games[a] += 1;
            games[b] += 1;
            *met[a].entry(b).or_insert(0.0) += 1.0;
            *met[b].entry(a).or_insert(0.0) += 1.0;
        }
        let pairs: Vec<Vec<(usize, f64)>> = met.iter().map(|m| m.iter().map(|(k, v)| (*k, *v)).collect()).collect();
        let picked = subjects.len();
        let alone = fit(&wins, &pairs, None);
        let features = |subject: &Subject| -> Vec<f64> {
            let heard = listening.get(subject).copied().unwrap_or_default();
            let mut x = vec![
                1.0,
                heard.plays.ln_1p(),
                heard.skips / (heard.skips + heard.plays + 1.0),
                0.0,
                0.0,
            ];
            if let Some((score, _)) = anchors.get(subject) {
                let p = (score / 10.0).clamp(0.03, 0.97);
                x[3] = (p / (1.0 - p)).ln();
                x[4] = 1.0;
            }
            x
        };
        let placed_songs: Vec<usize> = (0..picked).filter(|i| games[*i] >= PLACED_AT).collect();
        let mut starts: Option<Vec<f64>> = None;
        if placed_songs.len() >= LEARNS_FROM {
            let rows: Vec<Vec<f64>> = placed_songs.iter().map(|i| features(&subjects[*i])).collect();
            let targets: Vec<f64> = placed_songs.iter().map(|i| alone[*i]).collect();
            let weights = least_squares(&rows, &targets, 1.0);
            let mut heard: Vec<&Subject> = listening
                .iter()
                .filter(|(s, h)| s.about == About::Song && h.plays >= HEARD_LATELY)
                .map(|(s, _)| s)
                .collect();
            heard.sort_by(|a, b| a.key.cmp(&b.key));
            for s in heard {
                number(s, &mut index, &mut subjects);
            }
            let mut anchored: Vec<&Subject> = anchors.keys().filter(|s| s.about == About::Song).collect();
            anchored.sort_by(|a, b| a.key.cmp(&b.key));
            for s in anchored {
                number(s, &mut index, &mut subjects);
            }
            starts = Some(
                subjects
                    .iter()
                    .map(|s| {
                        weights
                            .iter()
                            .zip(features(s))
                            .map(|(w, x)| w * x)
                            .sum::<f64>()
                            .clamp(-4.0, 4.0)
                    })
                    .collect(),
            );
        }
        while wins.len() < subjects.len() {
            wins.push(0.0);
            games.push(0);
        }
        let mut ranking = Ranking::default();
        if subjects.is_empty() {
            return ranking;
        }
        let mut strengths = alone.clone();
        if let Some(starts) = &starts {
            strengths = fit(&wins[..picked], &pairs, Some(&starts[..picked]));
            strengths.extend_from_slice(&starts[picked..]);
        }
        let (mut xs, mut ys, mut ws) = (Vec::new(), Vec::new(), Vec::new());
        for (i, subject) in subjects.iter().enumerate() {
            if games[i] < PLACED_AT {
                continue;
            }
            let Some((score, weight)) = anchors.get(subject) else {
                continue;
            };
            let p = (score / 10.0).clamp(0.03, 0.97);
            xs.push(strengths[i]);
            ys.push((p / (1.0 - p)).ln());
            ws.push(*weight);
        }
        let (a, b) = line(&xs, &ys, &ws);
        let on_scale = |strength: f64| tenth(10.0 / (1.0 + (-(a + b * strength)).exp()));
        for (i, subject) in subjects.iter().enumerate() {
            let placed = games[i] >= PLACED_AT;
            ranking.entries.insert(
                subject.clone(),
                Entry {
                    strength: strengths[i],
                    games: games[i],
                    wins: wins[i],
                    rank: None,
                    score: placed.then(|| on_scale(strengths[i])),
                    start: starts.as_ref().map(|s| s[i]),
                    picks_alone: (i < picked).then(|| alone[i]),
                    guess: (!placed && starts.is_some()).then(|| on_scale(strengths[i])),
                },
            );
        }
        let mut order: Vec<Subject> = subjects
            .iter()
            .filter(|s| ranking.entries.get(*s).and_then(|e| e.score).is_some())
            .cloned()
            .collect();
        order.sort_by(|x, y| {
            let (sx, sy) = (ranking.entries[x].strength, ranking.entries[y].strength);
            sy.partial_cmp(&sx)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| y.key.cmp(&x.key))
        });
        for (place, subject) in order.iter().enumerate() {
            if let Some(e) = ranking.entries.get_mut(subject) {
                e.rank = Some(place + 1);
            }
        }
        ranking.order = order;
        ranking
    }

    pub fn entry(&self, subject: &Subject) -> Option<&Entry> {
        self.entries.get(subject)
    }

    pub fn score(&self, subject: &Subject) -> Option<f64> {
        self.entries.get(subject).and_then(|e| e.score)
    }

    pub fn strength(&self, subject: &Subject) -> Option<f64> {
        self.entries.get(subject).map(|e| e.strength)
    }

    pub fn games(&self, subject: &Subject) -> usize {
        self.entries.get(subject).map(|e| e.games).unwrap_or(0)
    }
}

/// Bradley-Terry by minorization-maximization, each pulled towards its start by one won
/// and one lost game against a phantom at it.
pub fn fit(wins: &[f64], pairs: &[Vec<(usize, f64)>], starts: Option<&[f64]>) -> Vec<f64> {
    let count = wins.len();
    let anchor: Vec<f64> = match starts {
        Some(s) => s.iter().map(|x| x.exp()).collect(),
        None => vec![1.0; count],
    };
    let mut power = anchor.clone();
    for _ in 0..500 {
        let mut next = power.clone();
        let mut moved = 0.0f64;
        for i in 0..count {
            let mut denominator = 2.0 / (power[i] + anchor[i]);
            if let Some(row) = pairs.get(i) {
                for (j, n) in row {
                    denominator += n / (power[i] + power[*j]);
                }
            }
            next[i] = (wins[i] + 1.0) / denominator;
            moved = moved.max((next[i] / power[i]).ln().abs());
        }
        power = next;
        if moved < 1e-7 {
            break;
        }
    }
    power.into_iter().map(|p| p.ln()).collect()
}

pub fn least_squares(rows: &[Vec<f64>], targets: &[f64], ridge: f64) -> Vec<f64> {
    let Some(width) = rows.first().map(|r| r.len()) else {
        return Vec::new();
    };
    let used: Vec<usize> = (0..width)
        .filter(|j| {
            if *j == 0 {
                return true;
            }
            let mut seen: Vec<u64> = rows.iter().map(|r| r[*j].to_bits()).collect();
            seen.sort_unstable();
            seen.dedup();
            seen.len() > 1
        })
        .collect();
    let m = used.len();
    let mut a = vec![vec![0.0f64; m + 1]; m];
    for (row, target) in rows.iter().zip(targets) {
        for (p, j) in used.iter().enumerate() {
            for (q, k) in used.iter().enumerate() {
                a[p][q] += row[*j] * row[*k];
            }
            a[p][m] += row[*j] * target;
        }
    }
    for p in 1..m.max(1) {
        a[p][p] += ridge;
    }
    for col in 0..m {
        let pivot = (col..m)
            .max_by(|x, y| {
                a[*x][col]
                    .abs()
                    .partial_cmp(&a[*y][col].abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(col);
        a.swap(col, pivot);
        let lead = a[col][col];
        if lead.abs() <= 1e-12 {
            continue;
        }
        for k in col..=m {
            a[col][k] /= lead;
        }
        for r in 0..m {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor != 0.0 {
                for k in col..=m {
                    a[r][k] -= factor * a[col][k];
                }
            }
        }
    }
    let mut weights = vec![0.0; width];
    for (p, j) in used.iter().enumerate() {
        weights[*j] = a[p][m];
    }
    weights
}

/// A line through weighted points, by geometric mean regression; a slope of one when there
/// are too few to say.
pub fn line(xs: &[f64], ys: &[f64], weights: &[f64]) -> (f64, f64) {
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return (0.0, 1.0);
    }
    let mx = xs.iter().zip(weights).map(|(x, w)| x * w).sum::<f64>() / total;
    let my = ys.iter().zip(weights).map(|(y, w)| y * w).sum::<f64>() / total;
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for i in 0..xs.len() {
        let (dx, dy) = (xs[i] - mx, ys[i] - my);
        sxx += weights[i] * dx * dx;
        syy += weights[i] * dy * dy;
        sxy += weights[i] * dx * dy;
    }
    if xs.len() < 5 || sxx <= 1e-9 || syy <= 1e-9 || sxy <= 0.0 {
        return (my - mx, 1.0);
    }
    let b = (syy / sxx).sqrt();
    (my - b * mx, b)
}

fn pair_key(a: &Subject, b: &Subject) -> String {
    if a.key < b.key {
        format!("{}\u{1F}{}", a.key, b.key)
    } else {
        format!("{}\u{1F}{}", b.key, a.key)
    }
}

/// The next two songs to ask about: one the ranking knows least about (or `first`), and the
/// closest to it not asked about lately.
pub fn pair(
    pool: &[Item],
    first: Option<&Item>,
    ranking: &Ranking,
    scores: &HashMap<Subject, f64>,
    picks: &[Pick],
    random: &mut impl FnMut() -> f64,
) -> Option<(Item, Item)> {
    let mut seen = HashSet::new();
    let songs: Vec<&Item> = pool
        .iter()
        .filter(|i| i.about == About::Song && seen.insert(i.subject()))
        .collect();
    if !(songs.len() >= 2 || first.is_some_and(|f| songs.iter().any(|s| s.subject() != f.subject()))) {
        return None;
    }
    let mut met: HashMap<Subject, HashMap<Subject, usize>> = HashMap::new();
    let lately: HashSet<String> = picks.iter().rev().take(30).map(|p| pair_key(&p.a, &p.b)).collect();
    let just_asked: HashSet<Subject> = picks
        .iter()
        .rev()
        .take(2)
        .flat_map(|p| [p.a.clone(), p.b.clone()])
        .collect();
    for p in picks {
        *met.entry(p.a.clone()).or_default().entry(p.b.clone()).or_insert(0) += 1;
        *met.entry(p.b.clone()).or_default().entry(p.a.clone()).or_insert(0) += 1;
    }
    let chosen: Item = match first {
        Some(f) => f.clone(),
        None => {
            let mut best: Option<(&Item, f64)> = None;
            for song in &songs {
                let entry = ranking.entry(&song.subject());
                let games = entry.map(|e| e.games).unwrap_or(0);
                let mut disagree = 0.0;
                if let (true, Some(alone), Some(start)) = (
                    games > 0,
                    entry.and_then(|e| e.picks_alone),
                    entry.and_then(|e| e.start),
                ) {
                    disagree = (alone - start).abs().min(2.0) * (1.0 - games as f64 / (2 * PLACED_AT) as f64).max(0.0);
                }
                let want = (1.0 + disagree) / ((games + 1) as f64).sqrt() + random() * 0.15
                    - if just_asked.contains(&song.subject()) {
                        10.0
                    } else {
                        0.0
                    };
                if best.as_ref().is_none_or(|b| want > b.1) {
                    best = Some((song, want));
                }
            }
            best.map(|b| b.0.clone()).unwrap_or_else(|| songs[0].clone())
        }
    };
    let a = chosen.subject();
    let distance = |b: &Subject| -> f64 {
        if let (Some(x), Some(y)) = (ranking.strength(&a), ranking.strength(b)) {
            return (x - y).abs();
        }
        if let (Some(x), Some(y)) = (scores.get(&a), scores.get(b)) {
            return (x - y).abs() / 2.0;
        }
        1.5
    };
    let mut best: Option<(&Item, f64)> = None;
    for song in songs.iter().filter(|s| s.subject() != a) {
        let b = song.subject();
        let mut cost = distance(&b) + 0.25 * ranking.games(&b) as f64;
        cost += 2.0 * met.get(&a).and_then(|m| m.get(&b)).copied().unwrap_or(0) as f64;
        if lately.contains(&pair_key(&a, &b)) {
            cost += 10.0;
        }
        if just_asked.contains(&b) {
            cost += 3.0;
        }
        cost += random() * 0.4;
        if best.as_ref().is_none_or(|x| cost < x.1) {
            best = Some((song, cost));
        }
    }
    let second = best?.0.clone();
    Some(if random() < 0.5 {
        (chosen, second)
    } else {
        (second, chosen)
    })
}

#[derive(Debug, Clone, Default)]
pub struct Summary {
    pub picks: usize,
    pub ties: usize,
    pub last_week: usize,
    pub placed: usize,
    pub yours: usize,
    pub from_picks: usize,
    pub guessed: usize,
    pub spread: [usize; 10],
    pub average: Option<f64>,
    pub top: Vec<Ranked>,
    pub disagreements: Vec<Disagreement>,
    pub albums: Vec<Group>,
    pub artists: Vec<Group>,
    pub notes: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    pub item: Item,
    pub rank: usize,
    pub score: f64,
    pub games: usize,
    pub wins: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Disagreement {
    pub item: Item,
    pub yours: f64,
    pub picks: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: String,
    pub artist: Option<String>,
    pub id: Option<String>,
    pub average: f64,
    pub songs: usize,
}

pub fn summary(
    ledger: &Ledger,
    ranking: &Ranking,
    stars: &HashMap<Subject, (i64, Item)>,
    heard: &HashMap<Subject, Item>,
    now: f64,
    count: usize,
) -> Summary {
    let mut s = Summary {
        picks: ledger.picks.iter().filter(|p| p.result != Outcome::Skip).count(),
        ties: ledger.picks.iter().filter(|p| p.result == Outcome::Tie).count(),
        ..Default::default()
    };
    let week_ago = now - 7.0 * 86_400.0;
    s.last_week = ledger
        .picks
        .iter()
        .filter(|p| p.at >= week_ago && p.result != Outcome::Skip)
        .count();
    s.placed = ranking.order.len();
    s.notes = ledger.notes.len();
    let mut songs: HashSet<Subject> = ledger
        .scores
        .keys()
        .filter(|x| x.about == About::Song)
        .cloned()
        .collect();
    songs.extend(ranking.order.iter().cloned());
    songs.extend(stars.keys().filter(|x| x.about == About::Song).cloned());
    songs.extend(
        ranking
            .entries
            .iter()
            .filter(|(k, e)| e.guess.is_some() && k.about == About::Song)
            .map(|(k, _)| k.clone()),
    );
    // Name, artist, cover; the sum of scores and how many.
    type AlbumTally = (String, Option<String>, Option<String>, f64, usize);
    // Name, cover; the sum of scores and how many.
    type ArtistTally = (String, Option<String>, f64, usize);
    let mut albums: HashMap<String, AlbumTally> = HashMap::new();
    let mut artists: HashMap<String, ArtistTally> = HashMap::new();
    let (mut total, mut counted) = (0.0, 0usize);
    for subject in &songs {
        let Some(score) = score_of(subject, ledger, ranking, stars.get(subject).map(|x| x.0).unwrap_or(0)) else {
            continue;
        };
        let Some(item) = ledger
            .items
            .get(subject)
            .or_else(|| stars.get(subject).map(|x| &x.1))
            .or_else(|| heard.get(subject))
        else {
            continue;
        };
        match score.basis {
            Basis::Yours => s.yours += 1,
            Basis::Picks => s.from_picks += 1,
            Basis::Guess | Basis::Stars => s.guessed += 1,
        }
        s.spread[(score.value as usize).min(9)] += 1;
        total += score.value;
        counted += 1;
        if let Some(album) = item.album.as_ref().filter(|a| !a.is_empty()) {
            let key = crate::mix::identity(album, item.artist.as_deref());
            let e = albums
                .entry(key)
                .or_insert((album.clone(), item.artist.clone(), item.album_id.clone(), 0.0, 0));
            e.3 += score.value;
            e.4 += 1;
        }
        if let Some(artist) = item.artist.as_ref().filter(|a| !a.is_empty()) {
            let e = artists
                .entry(artist.to_lowercase())
                .or_insert((artist.clone(), item.artist_id.clone(), 0.0, 0));
            e.2 += score.value;
            e.3 += 1;
        }
    }
    s.average = (counted > 0).then(|| tenth(total / counted as f64));
    s.top = ranking
        .order
        .iter()
        .take(count)
        .filter_map(|subject| {
            let item = ledger.items.get(subject)?;
            let entry = ranking.entry(subject)?;
            Some(Ranked {
                item: item.clone(),
                rank: entry.rank?,
                score: entry.score?,
                games: entry.games,
                wins: entry.wins,
            })
        })
        .collect();
    let mut disagreements: Vec<Disagreement> = ledger
        .scores
        .iter()
        .filter_map(|(subject, given)| {
            if subject.about != About::Song {
                return None;
            }
            let placed = ranking.score(subject)?;
            ((placed - given.value).abs() >= 1.0).then(|| Disagreement {
                item: given.item.clone(),
                yours: given.value,
                picks: placed,
            })
        })
        .collect();
    disagreements.sort_by(|a, b| {
        (b.yours - b.picks)
            .abs()
            .partial_cmp(&(a.yours - a.picks).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    s.disagreements = disagreements;
    let by_average = |a: &Group, b: &Group| {
        b.average
            .partial_cmp(&a.average)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.songs.cmp(&a.songs))
    };
    let mut album_groups: Vec<Group> = albums
        .into_values()
        .filter(|e| e.4 >= 3)
        .map(|e| Group {
            title: e.0,
            artist: e.1,
            id: e.2,
            average: tenth(e.3 / e.4 as f64),
            songs: e.4,
        })
        .collect();
    album_groups.sort_by(by_average);
    s.albums = album_groups;
    let mut artist_groups: Vec<Group> = artists
        .into_values()
        .filter(|e| e.3 >= 3)
        .map(|e| Group {
            title: e.0,
            artist: None,
            id: e.1,
            average: tenth(e.2 / e.3 as f64),
            songs: e.3,
        })
        .collect();
    artist_groups.sort_by(by_average);
    s.artists = artist_groups;
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str) -> Item {
        Item {
            about: About::Song,
            id: title.into(),
            title: title.into(),
            artist: Some("A".into()),
            album: None,
            album_id: None,
            artist_id: None,
            cover_art: None,
            duration: None,
        }
    }

    #[test]
    fn scale_and_stars() {
        assert_eq!(text(7.04), "7.0");
        assert_eq!(stars_for(9.0), 5);
        assert_eq!(stars_for(2.0), 1);
        assert_eq!(guess_from_stars(5), Some(9.0));
    }

    #[test]
    fn a_song_that_keeps_winning_ranks_first() {
        let items: Vec<Item> = (0..6).map(|i| song(&format!("s{i}"))).collect();
        let mut events = Vec::new();
        for round in 0..3 {
            for i in 1..6 {
                let mut e = Event::pick(&items[0], &items[i], Outcome::A, Some(Source::Close));
                e.at = (round * 10 + i) as f64;
                events.push(e);
            }
        }
        let ledger = Ledger::new(&events);
        let ranking = Ranking::new(&ledger.picks, &HashMap::new(), &HashMap::new());
        assert_eq!(ranking.order.first(), Some(&items[0].subject()));
        assert_eq!(ranking.entry(&items[0].subject()).unwrap().rank, Some(1));
        let undo = Event::unpick(&events[0].id);
        let ledger = Ledger::new(&[events.clone(), vec![undo]].concat());
        assert_eq!(ledger.picks.len(), events.len() - 1);
    }

    #[test]
    fn reads_the_swift_file_shape() {
        let text = r#"{"id":"X","kind":"pick","at":1765000000.5,"a":{"about":"song","id":"1","title":"T"},"b":{"about":"song","id":"2","title":"U","albumID":"al"},"result":"a","from":"close"}"#;
        let e: Event = serde_json::from_str(text).unwrap();
        assert_eq!(e.result, Some(Outcome::A));
        assert_eq!(e.b.unwrap().album_id.as_deref(), Some("al"));
    }
}
