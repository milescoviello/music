use super::Recap;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningPlace {
    pub name: String,
    pub reason: String,
    pub symbol: String,
}

struct Family {
    words: &'static [&'static str],
    night: (&'static str, &'static str),
    day: (&'static str, &'static str),
}

const FAMILIES: &[Family] = &[
    Family {
        words: &["hip hop", "hip-hop", "rap", "trap", "drill", "grime"],
        night: ("A car parked outside a gas station at 2 AM", "car.fill"),
        day: ("A crowded bus with one earbud in", "bus.fill"),
    },
    Family {
        words: &[
            "house", "techno", "electro", "edm", "dance", "trance", "drum", "dubstep", "garage", "hyperpop",
        ],
        night: ("A warehouse after the doors close", "building.2.fill"),
        day: ("A rooftop at golden hour", "sun.horizon.fill"),
    },
    Family {
        words: &["metal", "punk", "hardcore", "grunge", "emo", "rock"],
        night: ("A basement show with the lights cut", "bolt.fill"),
        day: ("A garage with the door rolled up", "guitars.fill"),
    },
    Family {
        words: &["r&b", "rnb", "soul", "funk"],
        night: ("A hotel bar after midnight", "wineglass.fill"),
        day: ("A slow Sunday kitchen", "cup.and.saucer.fill"),
    },
    Family {
        words: &["jazz", "blues", "swing", "bossa"],
        night: ("A small club on its last set", "music.mic"),
        day: ("A corner table in a café", "cup.and.saucer.fill"),
    },
    Family {
        words: &[
            "classical",
            "orchestra",
            "soundtrack",
            "score",
            "ambient",
            "new age",
            "piano",
        ],
        night: ("A century-old library after closing", "books.vertical.fill"),
        day: ("A train window through the mountains", "tram.fill"),
    },
    Family {
        words: &[
            "country",
            "folk",
            "americana",
            "bluegrass",
            "singer-songwriter",
            "acoustic",
        ],
        night: ("A porch under string lights", "lightbulb.fill"),
        day: ("A long two-lane highway", "road.lanes"),
    },
    Family {
        words: &[
            "latin",
            "reggaeton",
            "salsa",
            "afro",
            "dancehall",
            "reggae",
            "cumbia",
            "bachata",
        ],
        night: ("A street party that won't end", "party.popper.fill"),
        day: ("A boardwalk by the beach", "beach.umbrella.fill"),
    },
    Family {
        words: &["lo-fi", "lofi", "chill", "downtempo", "trip hop"],
        night: ("A desk lamp and a rainy window", "cloud.rain.fill"),
        day: ("A shower with great acoustics", "shower.fill"),
    },
    Family {
        words: &["indie", "alternative", "shoegaze", "dream", "bedroom", "post"],
        night: ("An all-night diner booth", "fork.knife"),
        day: ("A record store on a rainy afternoon", "opticaldisc.fill"),
    },
    Family {
        words: &["pop"],
        night: ("A city at night through a car window", "car.side.fill"),
        day: ("A drive with the windows down", "sun.max.fill"),
    },
];

pub fn is_night(hour: u32) -> bool {
    !(5..20).contains(&hour)
}

pub fn listening_place(recap: &Recap) -> Option<ListeningPlace> {
    let genre = recap.top_genres.first()?.name.clone();
    let hour = recap.favourite_hour?;
    let lowered = genre.to_lowercase();
    let night = is_night(hour);
    let when = if night {
        "mostly after dark"
    } else if hour < 12 {
        "mostly in the morning"
    } else {
        "mostly in the daytime"
    };
    let reason = format!("Because you played {genre} most, {when}.");
    for family in FAMILIES {
        if family.words.iter().any(|word| lowered.contains(word)) {
            let (name, symbol) = if night { family.night } else { family.day };
            return Some(ListeningPlace {
                name: name.to_string(),
                reason: reason.clone(),
                symbol: symbol.to_string(),
            });
        }
    }
    if night {
        Some(ListeningPlace {
            name: "An empty city street at 3 AM".into(),
            reason,
            symbol: "moon.stars.fill".into(),
        })
    } else {
        Some(ListeningPlace {
            name: "A long walk with nowhere to be".into(),
            reason,
            symbol: "figure.walk".into(),
        })
    }
}
