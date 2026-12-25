use super::Recap;
use super::place::is_night;
use super::status::SoundStatusKind;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YearBook {
    pub title: String,
    pub subtitle: String,
}

pub fn year_book(recap: &Recap) -> Option<YearBook> {
    let status = recap.sound_status.as_ref()?;
    let genre = recap.top_genres.first().map(|g| g.name.clone());
    let artist = recap
        .top_artists
        .first()
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "the music".to_string());
    let title = match status.kind {
        SoundStatusKind::Married => "Till Death Do Us Play".to_string(),
        SoundStatusKind::LoveTriangle => {
            if recap.top_artists.len() > 1 {
                format!("{}, {} and Me", recap.top_artists[0].name, recap.top_artists[1].name)
            } else {
                "Two Hearts, One Queue".to_string()
            }
        }
        SoundStatusKind::Single => "Plenty of Songs in the Sea".to_string(),
        SoundStatusKind::Complicated => "Skip to the Good Part".to_string(),
        SoundStatusKind::Situationship => format!("The Summer of {artist}"),
        SoundStatusKind::Steady => "The Usual, Please".to_string(),
    };
    let mut parts: Vec<String> = Vec::new();
    match genre {
        Some(genre) => {
            let article = if "aeiou".contains(genre.to_lowercase().chars().next().unwrap_or('x')) {
                "an"
            } else {
                "a"
            };
            parts.push(format!("{article} {genre} story"));
        }
        None => parts.push("a story in songs".to_string()),
    }
    if let Some(hour) = recap.favourite_hour {
        parts.push(if is_night(hour) {
            "written mostly after dark".to_string()
        } else if hour < 12 {
            "written mostly before noon".to_string()
        } else {
            "written mostly by daylight".to_string()
        });
    }
    Some(YearBook {
        title,
        subtitle: capitalized_first(&parts.join(", ")),
    })
}

fn capitalized_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
