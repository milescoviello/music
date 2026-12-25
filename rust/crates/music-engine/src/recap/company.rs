use chrono::Datelike;

use super::Recap;
use super::names::{grouped, local};

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gift {
    pub title: String,
    pub artist: String,
    #[serde(rename = "songID", default)]
    pub song_id: Option<String>,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub in_library: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedArtist {
    pub name: String,
    pub listens: usize,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listener {
    pub alias: String,
    pub similarity: f64,
    pub listens: usize,
    pub artists: usize,
    #[serde(rename = "topArtist")]
    pub top_artist: String,
    #[serde(rename = "topShare")]
    pub top_share: f64,
    pub shared: Vec<SharedArtist>,
    #[serde(default)]
    pub gift: Option<Gift>,
    #[serde(default)]
    pub weekday: Option<String>,
    #[serde(rename = "allTime", default)]
    pub all_time: Option<usize>,
}

impl Listener {
    pub fn id(&self) -> &str {
        &self.alias
    }
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Company {
    #[serde(default)]
    pub range: Option<String>,
    #[serde(default)]
    pub twin: Option<Listener>,
    pub party: Vec<Listener>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guest {
    pub name: String,
    pub listens: usize,
    pub artists: usize,
    pub top_artist: String,
    pub top_share: f64,
    pub is_you: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Award {
    pub title: String,
    pub winner: String,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quiz {
    pub question: String,
    pub options: Vec<String>,
    pub answer: usize,
    pub reveal: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Party {
    pub guests: Vec<Guest>,
    pub awards: Vec<Award>,
    pub quiz: Option<Quiz>,
}

impl Party {
    pub fn make(recap: &Recap, company: &Company) -> Option<Party> {
        if company.party.is_empty() {
            return None;
        }
        let top = recap.top_artists.first()?;
        if recap.plays == 0 {
            return None;
        }
        let you = Guest {
            name: "You".into(),
            listens: recap.plays,
            artists: recap.artist_count,
            top_artist: top.name.clone(),
            top_share: top.plays as f64 / recap.plays as f64,
            is_you: true,
        };
        let mut guests = vec![you.clone()];
        guests.extend(company.party.iter().map(|l| Guest {
            name: l.alias.clone(),
            listens: l.listens,
            artists: l.artists,
            top_artist: l.top_artist.clone(),
            top_share: l.top_share,
            is_you: false,
        }));
        let best = |value: fn(&Guest) -> f64| best_of(&guests, value).unwrap_or_else(|| you.clone());
        let listener = best(|g: &Guest| g.listens as f64);
        let widest = best(|g: &Guest| g.artists as f64);
        let devoted = best(|g: &Guest| g.top_share);
        let mut awards = vec![
            Award {
                title: "Biggest Listener".into(),
                winner: listener.name.clone(),
                why: format!("{} plays this year", grouped(listener.listens)),
            },
            Award {
                title: "Widest Taste".into(),
                winner: widest.name.clone(),
                why: format!("{} different artists", grouped(widest.artists)),
            },
            Award {
                title: "Most Devoted".into(),
                winner: devoted.name.clone(),
                why: format!(
                    "{}% of {} year on {}",
                    (devoted.top_share * 100.0).round() as i64,
                    if devoted.is_you { "your" } else { "their" },
                    devoted.top_artist
                ),
            },
        ];
        if let Some(_twin) = company.twin.as_ref().and_then(|t| t.shared.first()) {
            let twin = company.twin.as_ref().unwrap();
            awards.push(Award {
                title: "Closest to You".into(),
                winner: twin.alias.clone(),
                why: format!(
                    "{} of your artists in common, {} most of all",
                    twin.shared.len(),
                    twin.shared[0].name
                ),
            });
        }
        Some(Party {
            guests,
            awards,
            quiz: quiz(recap, company),
        })
    }
}

fn best_of(guests: &[Guest], value: impl Fn(&Guest) -> f64) -> Option<Guest> {
    guests
        .iter()
        .max_by(|a, b| {
            value(a)
                .partial_cmp(&value(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.name.cmp(&a.name))
        })
        .cloned()
}

fn quiz(recap: &Recap, company: &Company) -> Option<Quiz> {
    type Candidate = (usize, String, usize, Vec<(String, usize)>);
    let mut candidates: Vec<Candidate> = Vec::new();
    for (place, artist) in recap.top_artists.iter().enumerate() {
        let fans: Vec<(String, usize)> = company
            .party
            .iter()
            .filter_map(|guest| {
                guest
                    .shared
                    .iter()
                    .find(|s| s.name.to_lowercase() == artist.name.to_lowercase())
                    .map(|s| (guest.alias.clone(), s.listens))
            })
            .collect();
        if fans.len() >= 2 {
            candidates.push((place, artist.name.clone(), artist.plays, fans));
        }
    }
    let (_, artist_name, artist_plays, fans) = candidates
        .into_iter()
        .max_by(|a, b| a.3.len().cmp(&b.3.len()).then(b.0.cmp(&a.0)))?;
    let mut field: Vec<(String, usize)> = vec![("You".to_string(), artist_plays)];
    field.extend(fans.into_iter().take(3));
    let winner = field
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.1.cmp(&b.1.1).then(b.0.cmp(&a.0)))?
        .0;
    let reveal = if winner == 0 {
        format!("You did, with {} plays.", grouped(artist_plays))
    } else {
        format!(
            "{}, with {} plays. You: {}.",
            field[winner].0,
            grouped(field[winner].1),
            grouped(artist_plays)
        )
    };
    Some(Quiz {
        question: format!("Who played {artist_name} the most this year?"),
        options: field.into_iter().map(|(name, _)| name).collect(),
        answer: winner,
        reveal,
    })
}

pub fn listen_brainz_range(year: i32, now: f64) -> Option<&'static str> {
    let this_year = local(now).year();
    if year == this_year {
        Some("this_year")
    } else if year == this_year - 1 {
        Some("year")
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FanStanding {
    pub headline: String,
    pub detail: String,
}

impl FanStanding {
    pub fn new(
        top_percent: Option<f64>,
        rank: Option<i32>,
        exact: Option<bool>,
        listeners: Option<usize>,
    ) -> Option<FanStanding> {
        let top_percent = top_percent.filter(|p| *p > 0.0)?;
        let share = if top_percent < 1.0 {
            format!("{top_percent:.2}")
        } else if top_percent < 10.0 {
            format!("{top_percent:.1}")
        } else {
            format!("{}", top_percent.round() as i64)
        };
        if exact == Some(true)
            && let Some(rank) = rank
        {
            let headline = if rank == 1 {
                "Their number one listener".to_string()
            } else {
                format!("Top {share}% of listeners")
            };
            let detail = match listeners {
                Some(listeners) => format!("Global fan #{rank} of {} on ListenBrainz", grouped(listeners)),
                None => format!("Global fan #{rank} on ListenBrainz"),
            };
            return Some(FanStanding { headline, detail });
        }
        let detail = match listeners {
            Some(listeners) => format!("Estimated, among {} listeners on ListenBrainz", grouped(listeners)),
            None => "Estimated, on ListenBrainz".to_string(),
        };
        Some(FanStanding {
            headline: format!("Top {share}% of listeners"),
            detail,
        })
    }
}
