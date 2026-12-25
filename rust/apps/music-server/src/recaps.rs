use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike, Days, NaiveDate, Timelike, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::events::Bus;
use crate::kept;
use crate::listening::{Listening, Period, Play, Plays, milestones, period, stats};
use crate::names::Aliases;
use crate::reply::Refused;
use crate::service::Service;
use crate::times::ZONE;

const EVERY: Duration = Duration::from_secs(600);
const HOUR: u32 = 8;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Sent {
    daily: String,
    weekly: String,
}

type Told = (&'static str, Value);

fn summed(aliases: &Aliases, plays: &[Play], span: &Period, top: usize, about: Value) -> Value {
    let mut stats = stats(aliases, plays, span.from, span.to, top);
    if let (Some(stats), Some(about)) = (stats.as_object_mut(), about.as_object()) {
        stats.extend(about.clone());
    }
    stats
}

fn due(aliases: &Aliases, plays: &[Play], sent: &mut Sent, now: DateTime<Tz>) -> Result<Vec<Told>, Refused> {
    let today = now.date_naive();
    let days_ago = |days: u64| today.checked_sub_days(Days::new(days)).unwrap_or(today);
    let mut told = Vec::new();
    if now.hour() < HOUR {
        return Ok(told);
    }
    if sent.daily != today.to_string() {
        let yesterday = period("yesterday", None, None, now)?;
        let about = json!({"date": days_ago(1).to_string()});
        told.push(("recap.daily", summed(aliases, plays, &yesterday, 5, about)));
        sent.daily = today.to_string();
    }
    if today.weekday() == Weekday::Mon && sent.weekly != today.to_string() {
        let span = |day: NaiveDate| day.to_string();
        let week = period("", Some(&span(days_ago(7))), Some(&span(days_ago(1))), now)?;
        let about = json!({"from": days_ago(7).to_string()});
        told.push(("recap.weekly", summed(aliases, plays, &week, 10, about)));
        sent.weekly = today.to_string();
    }
    Ok(told)
}

pub struct Recaps {
    path: PathBuf,
    before: Option<Plays>,
}

impl Recaps {
    pub fn new(path: PathBuf) -> Recaps {
        Recaps { path, before: None }
    }

    fn look(&mut self, aliases: &Aliases, listening: &Listening) -> Result<Vec<Told>, Refused> {
        let plays = listening.plays()?;
        let mut told = Vec::new();
        if let Some(before) = &self.before {
            let found = milestones(aliases, before, &plays);
            told.extend(found.into_iter().map(|found| ("milestone.reached", found)));
        }
        self.before = Some(plays.clone());
        let kept = std::fs::read(&self.path).unwrap_or_default();
        let before: Sent = serde_json::from_slice(&kept).unwrap_or_default();
        let mut sent = before.clone();
        told.extend(due(aliases, &plays, &mut sent, Utc::now().with_timezone(&ZONE))?);
        if sent != before {
            let text = serde_json::to_vec(&sent).map_err(|e| Refused::new(500, e.to_string()))?;
            kept::replace(&self.path, &text).map_err(|e| Refused::new(500, format!("{}: {e}", self.path.display())))?;
        }
        Ok(told)
    }

    pub fn run_forever(mut self, service: &Arc<Service>, listening: &Listening, bus: &Bus) {
        loop {
            match self.look(&service.aliases, listening) {
                Ok(told) => {
                    for (kind, data) in told {
                        bus.emit(kind, data);
                    }
                }
                Err(refused) => eprintln!("music-server: no recaps: {}", refused.message),
            }
            std::thread::sleep(EVERY);
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn at(day: u32, hour: u32) -> DateTime<Tz> {
        ZONE.with_ymd_and_hms(2026, 3, day, hour, 0, 0).unwrap()
    }

    #[test]
    fn a_recap_is_sent_once_in_the_morning_and_the_weeks_on_mondays() {
        let play = Play {
            at: at(8, 12).timestamp() as f64,
            song_id: Some("s1".into()),
            title: "Song A".into(),
            artist: "Test Artist".into(),
            album: "Album A".into(),
            album_id: None,
            artist_id: None,
            duration: 200,
            source: "phone".into(),
        };
        let mut sent = Sent::default();
        let mut due = |now| due(&Aliases::default(), std::slice::from_ref(&play), &mut sent, now).unwrap();
        assert!(due(at(9, 7)).is_empty());
        let monday = due(at(9, 8));
        assert_eq!((monday[0].0, monday[1].0), ("recap.daily", "recap.weekly"));
        assert_eq!(
            (&monday[0].1["date"], &monday[0].1["plays"]),
            (&json!("2026-03-08"), &json!(1))
        );
        assert_eq!(
            (&monday[1].1["from"], &monday[1].1["plays"]),
            (&json!("2026-03-02"), &json!(1))
        );
        assert!(due(at(9, 20)).is_empty());
        let tuesday = due(at(10, 8));
        assert_eq!((tuesday.len(), &tuesday[0].1["plays"]), (1, &json!(0)));
    }
}
