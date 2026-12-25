use crate::history::Play;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgeChange {
    Younger,
    Older,
    Same,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningAge {
    pub age: i32,
    pub era: i32,
    pub last_year_age: Option<i32>,
    pub last_year_era: Option<i32>,
}

impl ListeningAge {
    pub const FORMATIVE_AGE: i32 = 18;

    pub fn era_name(&self) -> String {
        Self::name(self.era)
    }

    pub fn change(&self) -> Option<AgeChange> {
        let last = self.last_year_age?;
        Some(if self.age < last {
            AgeChange::Younger
        } else if self.age > last {
            AgeChange::Older
        } else {
            AgeChange::Same
        })
    }

    pub fn change_line(&self) -> Option<String> {
        let (change, last_year_age, last_year_era) = (self.change()?, self.last_year_age?, self.last_year_era?);
        let before = Self::name(last_year_era);
        Some(match change {
            AgeChange::Younger if before == self.era_name() => format!(
                "You aged in reverse: {last_year_age} last year, still mostly {}.",
                self.era_name()
            ),
            AgeChange::Younger => format!(
                "You aged in reverse: your listening moved from {before} to {}.",
                self.era_name()
            ),
            AgeChange::Older if before == self.era_name() => format!(
                "You grew up a little: {last_year_age} last year, still mostly {}.",
                self.era_name()
            ),
            AgeChange::Older => format!(
                "You grew up: your listening went back from {before} to {}.",
                self.era_name()
            ),
            AgeChange::Same => format!("The same age as last year: still mostly {}.", self.era_name()),
        })
    }

    pub fn age_in(year: i32, era: i32) -> i32 {
        (year - era + Self::FORMATIVE_AGE).clamp(13, 99)
    }

    pub fn middle(plays: &[&Play], release_year: &dyn Fn(&Play) -> Option<i32>) -> Option<i32> {
        let dated: Vec<(i32, i64)> = plays
            .iter()
            .filter_map(|play| release_year(play).map(|year| (year, play.duration.max(1))))
            .collect();
        if dated.len() < 20 {
            return None;
        }
        let total: i64 = dated.iter().map(|(_, weight)| weight).sum();
        let mut sorted = dated;
        sorted.sort_by_key(|(year, _)| *year);
        let mut running = 0;
        for (year, weight) in sorted.iter() {
            running += weight;
            if running * 2 >= total {
                return Some(*year);
            }
        }
        sorted.last().map(|(year, _)| *year)
    }

    pub fn name(year: i32) -> String {
        let part = if year % 10 < 4 {
            "early"
        } else if year % 10 < 7 {
            "mid"
        } else {
            "late"
        };
        let decade = year - year % 10;
        let decade_name = if decade < 2000 {
            format!("{:02}s", decade % 100)
        } else {
            format!("{decade}s")
        };
        format!("the {part} {decade_name}")
    }
}

pub fn listening_age(
    year: i32,
    plays: &[&Play],
    last_year: &[&Play],
    release_year: &dyn Fn(&Play) -> Option<i32>,
) -> Option<ListeningAge> {
    let era = ListeningAge::middle(plays, release_year)?;
    let mut age = ListeningAge {
        age: ListeningAge::age_in(year, era),
        era,
        last_year_age: None,
        last_year_era: None,
    };
    if let Some(before) = ListeningAge::middle(last_year, release_year) {
        age.last_year_age = Some(ListeningAge::age_in(year - 1, before));
        age.last_year_era = Some(before);
    }
    Some(age)
}
