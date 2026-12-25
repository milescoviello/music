use chrono::{Local, TimeZone};

use super::*;
use music_core::download_catalog::SwiftDate;

#[allow(clippy::too_many_arguments)]
fn play(
    title: &str,
    artist: &str,
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minutes: i64,
    genre: &str,
    album: &str,
) -> Play {
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, 0, 0)
        .unwrap();
    let at = Local.from_local_datetime(&naive).single().unwrap();
    Play {
        id: String::new(),
        song_id: String::new(),
        title: title.into(),
        artist: artist.into(),
        album: album.into(),
        genre: Some(genre.into()),
        duration: minutes * 60,
        at: SwiftDate(at.timestamp() as f64 - music_core::download_catalog::REFERENCE_OFFSET),
        album_id: None,
        artist_id: None,
        cover_art: None,
    }
}

fn this_year_play(title: &str, artist: &str, month: u32, day: u32) -> Play {
    let year = Local::now().year();
    play(title, artist, year, month, day, 21, 4, "Indie", "Glass Harbor")
}

fn at(month: u32, day: u32, hour: u32) -> f64 {
    let year = Local::now().year();
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, 0, 0)
        .unwrap();
    Local.from_local_datetime(&naive).single().unwrap().timestamp() as f64
}

fn day(year: i32, month: u32, day: u32) -> f64 {
    let naive = chrono::NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(21, 0, 0)
        .unwrap();
    Local.from_local_datetime(&naive).single().unwrap().timestamp() as f64
}

fn skip(at_unix: f64) -> Date {
    Date::from_unix(at_unix)
}

#[test]
fn the_tops_and_the_totals() {
    let year = Local::now().year();
    let plays = vec![
        this_year_play("Paper Lanterns", "Mira Vale", 9, 1),
        this_year_play("Paper Lanterns", "Mira Vale", 9, 2),
        this_year_play("paper lanterns", "Mira Vale", 9, 3),
        this_year_play("Driftwood", "Northwind Choir", 9, 3),
        play("Old", "Last Year", year - 1, 12, 31, 21, 4, "Indie", "Glass Harbor"),
    ];
    let recap = make_quick(&plays, year);
    assert_eq!(recap.plays, 4);
    assert_eq!(recap.minutes, 16);
    assert_eq!(recap.top_songs.first().map(|e| e.name.as_str()), Some("Paper Lanterns"));
    assert_eq!(recap.top_songs.first().map(|e| e.plays), Some(3));
    let artists: Vec<&str> = recap.top_artists.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(artists, ["Mira Vale", "Northwind Choir"]);
    assert_eq!(recap.song_count, 2);
}

#[test]
fn artists_are_ranked_by_time_listened() {
    let year = Local::now().year();
    let plays = vec![
        play("A", "Short", year, 9, 1, 21, 2, "Indie", "Glass Harbor"),
        play("B", "Short", year, 9, 2, 21, 2, "Indie", "Glass Harbor"),
        play("C", "Long", year, 9, 3, 21, 9, "Indie", "Glass Harbor"),
    ];
    let recap = make_quick(&plays, year);
    let artists: Vec<&str> = recap.top_artists.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(artists, ["Long", "Short"]);
}

#[test]
fn the_longest_run_of_days() {
    let year = Local::now().year();
    let plays: Vec<Play> = [1, 2, 3, 5, 6, 7, 8, 20]
        .iter()
        .map(|&d| play("A", "Mira Vale", year, 10, d, 21, 4, "Indie", "Glass Harbor"))
        .collect();
    let recap = make_quick(&plays, year);
    assert_eq!(recap.longest_streak, 4);
}

#[test]
fn the_biggest_day_the_hour_and_the_months() {
    let year = Local::now().year();
    let plays = vec![
        play("A", "Mira Vale", year, 10, 1, 9, 4, "Indie", "Glass Harbor"),
        play("B", "Mira Vale", year, 10, 4, 21, 30, "Indie", "Glass Harbor"),
        play("C", "Mira Vale", year, 10, 4, 21, 4, "Indie", "Glass Harbor"),
        play("D", "Northwind Choir", year, 11, 2, 21, 4, "Indie", "Glass Harbor"),
    ];
    let recap = make_quick(&plays, year);
    assert_eq!(recap.biggest_day.map(|(_, m)| m), Some(34));
    assert_eq!(recap.favourite_hour, Some(21));
    let months: Vec<u32> = recap.months.iter().map(|m| m.month).collect();
    assert_eq!(months, [10, 11]);
    assert_eq!(recap.months.last().map(|m| m.artist.as_str()), Some("Northwind Choir"));
    assert_eq!(hour_name(21), "9 PM");
    assert_eq!(hour_name(0), "12 AM");
}

#[test]
fn nothing_played_is_empty() {
    assert!(make_quick(&[], Local::now().year()).is_empty());
}

#[test]
fn every_year_with_plays_newest_first_and_this_year_always() {
    let this_year = Local::now().year();
    // This year and two back have no plays; the two before them have five each.
    let list: Vec<crate::insights::Year> = [
        (this_year, 0),
        (this_year - 1, 5),
        (this_year - 2, 0),
        (this_year - 3, 5),
    ]
    .iter()
    .map(|&(year, plays)| crate::insights::Year {
        year,
        plays,
        seconds: 0,
        top_artist: None,
    })
    .collect();
    let found = years(&list, this_year);
    let found_years: Vec<i32> = found.iter().map(|y| y.year).collect();
    assert_eq!(found_years, [this_year, this_year - 1, this_year - 3]);
    assert!(years(&[], this_year).is_empty());
}

#[test]
fn the_receipt_counts_each_month_and_knows_when_a_song_was_first_played() {
    let year = Local::now().year();
    let plays = vec![
        play(
            "Paper Lanterns",
            "Mira Vale",
            year - 2,
            5,
            1,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ),
        this_year_play("Paper Lanterns", "Mira Vale", 1, 3),
        this_year_play("Paper Lanterns", "Mira Vale", 1, 9),
        play(
            "Paper Lanterns",
            "Mira Vale",
            year,
            3,
            2,
            21,
            6,
            "Indie",
            "Glass Harbor",
        ),
        this_year_play("Driftwood", "Northwind Choir", 2, 1),
    ];
    let recap = make_quick(&plays, year);
    let song = recap.top_songs[0].clone();
    assert_eq!(song.monthly_plays, [2, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(song.monthly_minutes[2], 6);
    assert_eq!(song.peak_month(), Some(1));
    assert_eq!(song.first_played, Some(day(year - 2, 5, 1)));
    assert_eq!(
        recap.intro_track.as_ref().map(|e| e.name.as_str()),
        Some("Paper Lanterns")
    );
}

#[test]
fn each_genre_has_its_most_played_song_for_a_sample() {
    let year = Local::now().year();
    let plays = vec![
        play("Static Bloom", "Volt Hour", year, 4, 1, 21, 4, "Techno", "Glass Harbor"),
        play("Static Bloom", "Volt Hour", year, 4, 2, 21, 4, "Techno", "Glass Harbor"),
        play("Low Tide", "Volt Hour", year, 4, 3, 21, 4, "Techno", "Glass Harbor"),
        this_year_play("Paper Lanterns", "Mira Vale", 4, 4),
    ];
    let recap = make_quick(&plays, year);
    assert_eq!(
        recap.genre_songs.get("Techno").map(|e| e.name.as_str()),
        Some("Static Bloom")
    );
    assert_eq!(
        recap.genre_songs.get("Indie").map(|e| e.name.as_str()),
        Some("Paper Lanterns")
    );
}

#[test]
fn trading_cards_for_the_top_five_say_something_true() {
    let year = Local::now().year();
    let mut plays: Vec<Play> = (1..=10)
        .map(|d| {
            play(
                "Paper Lanterns",
                "Mira Vale",
                year,
                6,
                d,
                21,
                10,
                "Indie",
                "Glass Harbor",
            )
        })
        .collect();
    plays.push(play(
        "Driftwood",
        "Northwind Choir",
        year,
        6,
        11,
        21,
        4,
        "Indie",
        "Glass Harbor",
    ));
    plays.push(play(
        "Driftwood",
        "Northwind Choir",
        year - 1,
        1,
        1,
        21,
        4,
        "Indie",
        "Glass Harbor",
    ));
    let recap = make_quick(&plays, year);
    let cards = recap.artist_cards.clone();
    let ranks: Vec<usize> = cards.iter().map(|c| c.rank).collect();
    assert_eq!(ranks, [1, 2]);
    assert_eq!(cards[0].standout, "96% of everything you played");
    assert_eq!(cards[0].longest_run, 10);
    assert_eq!(cards[0].top_song.as_deref(), Some("Paper Lanterns"));
    assert!(cards[0].is_new);
    assert!(!cards[1].is_new);
    // With nothing before the year, nobody is new.
    let fresh_plays: Vec<Play> = plays.iter().filter(|p| p.local().year() == year).cloned().collect();
    let fresh = make_quick(&fresh_plays, year);
    assert!(!fresh.artist_cards[0].is_new);
}

#[test]
fn sound_status_married_when_one_artist_owns_the_days() {
    let year = Local::now().year();
    let mut plays: Vec<Play> = (1..=20)
        .map(|d| {
            play(
                "Paper Lanterns",
                "Mira Vale",
                year,
                7,
                d,
                21,
                4,
                "Indie",
                "Glass Harbor",
            )
        })
        .collect();
    plays.push(play(
        "Driftwood",
        "Northwind Choir",
        year,
        7,
        21,
        21,
        4,
        "Indie",
        "Glass Harbor",
    ));
    let recap = make_quick(&plays, year);
    let status = recap.sound_status.as_ref().unwrap();
    assert_eq!(status.kind, SoundStatusKind::Married);
    assert!(status.line.starts_with("95% of your listening days went to Mira Vale"));
}

#[test]
fn sound_status_love_triangle_when_two_artists_split_it() {
    // Each owns half the days, which alone would read as married.
    let year = Local::now().year();
    let plays: Vec<Play> = (1..=20)
        .map(|d| {
            if d % 2 == 0 {
                play(
                    "Driftwood",
                    "Northwind Choir",
                    year,
                    7,
                    d,
                    21,
                    6,
                    "Indie",
                    "Glass Harbor",
                )
            } else {
                play(
                    "Paper Lanterns",
                    "Mira Vale",
                    year,
                    7,
                    d,
                    21,
                    5,
                    "Indie",
                    "Glass Harbor",
                )
            }
        })
        .collect();
    let recap = make_quick(&plays, year);
    assert_eq!(
        recap.sound_status.as_ref().map(|s| s.kind),
        Some(SoundStatusKind::LoveTriangle)
    );
}

#[test]
fn sound_status_complicated_when_half_of_it_is_skipped() {
    let year = Local::now().year();
    let plays: Vec<Play> = (1..=10)
        .map(|d| {
            play(
                &format!("Song {d}"),
                &format!("Artist {d}"),
                year,
                7,
                d,
                21,
                4,
                "Indie",
                "Glass Harbor",
            )
        })
        .collect();
    let skips: Vec<Date> = (1..=10).map(|d| skip(at(7, d, 10))).collect();
    let recap = make(&plays, year, 20, &skips, None);
    assert_eq!(recap.skips, 10);
    let status = recap.sound_status.as_ref().unwrap();
    assert_eq!(status.kind, SoundStatusKind::Complicated);
    assert_eq!(status.line, "You skipped 10 songs, 50% of what you started.");
}

#[test]
fn listening_age_from_the_middle_of_the_release_years() {
    let year = Local::now().year();
    let this_year: Vec<Play> = (1..=30)
        .map(|i| {
            play(
                &format!("Song {i}"),
                "Mira Vale",
                year,
                5,
                (i % 28) + 1,
                21,
                4,
                "Indie",
                if i <= 20 { "Old" } else { "New" },
            )
        })
        .collect();
    let last_year: Vec<Play> = (1..=30)
        .map(|i| {
            play(
                &format!("Song {i}"),
                "Mira Vale",
                year - 1,
                5,
                (i % 28) + 1,
                21,
                4,
                "Indie",
                "New",
            )
        })
        .collect();
    let release = |p: &Play| {
        if p.album == "Old" { Some(1998) } else { Some(2024) }
    };
    let mut all = this_year.clone();
    all.extend(last_year.clone());
    let recap = make(&all, year, 20, &[], Some(&release));
    let age = recap.listening_age.as_ref().unwrap();
    assert_eq!(age.era, 1998);
    assert_eq!(age.age, year - 1998 + 18);
    assert_eq!(age.era_name(), "the late 90s");
    assert_eq!(age.last_year_age, Some((year - 1) - 2024 + 18));
    assert_eq!(age.change(), Some(AgeChange::Older));
    assert_eq!(
        age.change_line().as_deref(),
        Some("You grew up: your listening went back from the mid 2020s to the late 90s.")
    );
    assert_eq!(ListeningAge::name(2011), "the early 2010s");
    assert_eq!(ListeningAge::name(2005), "the mid 2000s");
    fn always_2000(_p: &Play) -> Option<i32> {
        Some(2000)
    }
    let little: Vec<Play> = this_year.iter().take(5).cloned().collect();
    assert!(listening_age(year, &little.iter().collect::<Vec<_>>(), &[], &always_2000).is_none());
}

#[test]
fn a_place_and_a_book_from_the_genre_and_the_hour() {
    let year = Local::now().year();
    let plays: Vec<Play> = (1..=5)
        .map(|i| {
            play(
                &format!("Static {i}"),
                "Volt Hour",
                year,
                4,
                i,
                23,
                4,
                "Deep House",
                "Glass Harbor",
            )
        })
        .collect();
    let recap = make_quick(&plays, year);
    let place = recap.place.as_ref().unwrap();
    assert_eq!(place.name, "A warehouse after the doors close");
    assert_eq!(place.reason, "Because you played Deep House most, mostly after dark.");
    let book = recap.book.as_ref().unwrap();
    assert_eq!(book.title, "Till Death Do Us Play");
    assert_eq!(book.subtitle, "A Deep House story, written mostly after dark");
}

#[test]
fn the_time_machine_looks_back_over_every_earlier_year() {
    let year = Local::now().year();
    let plays = vec![
        play(
            "Paper Lanterns",
            "Mira Vale",
            year - 3,
            3,
            1,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ),
        play(
            "Paper Lanterns",
            "Mira Vale",
            year - 3,
            3,
            2,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ),
        play(
            "Driftwood",
            "Northwind Choir",
            year - 2,
            3,
            1,
            21,
            30,
            "Indie",
            "Glass Harbor",
        ),
        play(
            "Paper Lanterns",
            "Mira Vale",
            year - 2,
            3,
            2,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ),
        this_year_play("Now", "Mira Vale", 3, 1),
    ];
    let machine_recap = make_quick(&plays, year);
    let machine = machine_recap.time_machine.as_ref().unwrap();
    let years: Vec<i32> = machine.years.iter().map(|l| l.year).collect();
    assert_eq!(years, [year - 2, year - 3]);
    assert_eq!(machine.years[0].top_artist.as_deref(), Some("Northwind Choir"));
    assert_eq!(machine.years[1].top_song.as_deref(), Some("Paper Lanterns"));
    assert_eq!(machine.constant.as_ref().map(|(n, _)| n.as_str()), Some("Mira Vale"));
    assert_eq!(machine.constant.as_ref().map(|(_, y)| y), Some(&2));
    assert_eq!(machine.biggest.as_ref().map(|l| l.year), Some(year - 2));
    assert!(
        make_quick(&[this_year_play("Now", "Mira Vale", 3, 1)], year)
            .time_machine
            .is_none()
    );
}

#[test]
fn the_party_hands_out_awards_and_asks_who_played_one_artist_most() {
    let year = Local::now().year();
    let mut plays: Vec<Play> = (1..=20)
        .map(|d| {
            play(
                "Paper Lanterns",
                "Mira Vale",
                year,
                5,
                d,
                21,
                4,
                "Indie",
                "Glass Harbor",
            )
        })
        .collect();
    for d in 1..=5 {
        plays.push(play(
            "Driftwood",
            "Northwind Choir",
            year,
            6,
            d,
            21,
            4,
            "Indie",
            "Glass Harbor",
        ));
    }
    let recap = make_quick(&plays, year);
    let listener =
        |alias: &str, listens: usize, artists: usize, top: &str, share: f64, shared: Vec<(&str, usize)>| Listener {
            alias: alias.into(),
            similarity: 0.4,
            listens,
            artists,
            top_artist: top.into(),
            top_share: share,
            shared: shared
                .into_iter()
                .map(|(name, listens)| SharedArtist {
                    name: name.into(),
                    listens,
                })
                .collect(),
            gift: None,
            weekday: None,
            all_time: None,
        };
    let twin = listener(
        "The Mira Vale fan",
        900,
        120,
        "Mira Vale",
        0.3,
        vec![("Mira Vale", 270), ("Northwind Choir", 40)],
    );
    let other = listener("The Volt Hour fan", 50, 300, "Volt Hour", 0.9, vec![("Mira Vale", 3)]);
    let company = Company {
        range: Some("this_year".into()),
        twin: Some(twin.clone()),
        party: vec![twin.clone(), other.clone()],
    };
    let party = Party::make(&recap, &company).unwrap();
    let names: Vec<&str> = party.guests.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["You", "The Mira Vale fan", "The Volt Hour fan"]);
    let winners: Vec<&str> = party.awards.iter().map(|a| a.winner.as_str()).collect();
    assert_eq!(
        winners,
        [
            "The Mira Vale fan",
            "The Volt Hour fan",
            "The Volt Hour fan",
            "The Mira Vale fan"
        ]
    );
    assert_eq!(
        party.awards[3].why,
        "2 of your artists in common, Mira Vale most of all"
    );
    let quiz = party.quiz.as_ref().unwrap();
    assert_eq!(quiz.question, "Who played Mira Vale the most this year?");
    assert_eq!(quiz.options, ["You", "The Mira Vale fan", "The Volt Hour fan"]);
    assert_eq!(quiz.answer, 1);
    assert_eq!(quiz.reveal, "The Mira Vale fan, with 270 plays. You: 20.");
    assert!(
        Party::make(
            &recap,
            &Company {
                range: None,
                twin: None,
                party: vec![]
            }
        )
        .is_none()
    );
}

#[test]
fn the_fan_standing_says_the_rank_when_it_is_known() {
    let first = FanStanding::new(Some(0.0042), Some(1), Some(true), Some(23_800)).unwrap();
    assert_eq!(first.headline, "Their number one listener");
    assert_eq!(first.detail, "Global fan #1 of 23,800 on ListenBrainz");
    let ninth = FanStanding::new(Some(0.06), Some(9), Some(true), Some(14_939)).unwrap();
    assert_eq!(ninth.headline, "Top 0.06% of listeners");
    let guess = FanStanding::new(Some(3.42), None, Some(false), Some(5_000)).unwrap();
    assert_eq!(guess.headline, "Top 3.4% of listeners");
    assert_eq!(guess.detail, "Estimated, among 5,000 listeners on ListenBrainz");
    assert!(FanStanding::new(None, None, None, None).is_none());
    let now = day(Local::now().year(), 12, 2);
    assert_eq!(listen_brainz_range(Local::now().year(), now), Some("this_year"));
    assert_eq!(listen_brainz_range(Local::now().year() - 1, now), Some("year"));
    assert_eq!(listen_brainz_range(Local::now().year() - 3, now), None);
}

#[test]
fn the_company_decodes_as_the_service_sends_it() {
    let json = r#"{"range": "this_year", "twin": {"alias": "The Mira Vale fan", "similarity": 0.34, "listens": 900, "artists": 120,
      "topArtist": "Mira Vale", "topShare": 0.3, "shared": [{"name": "Mira Vale", "listens": 270}],
      "gift": {"title": "Low Tide", "artist": "Volt Hour", "songID": "s1", "coverArt": "al-1", "inLibrary": true},
      "weekday": "Sunday", "allTime": 12345},
     "party": [{"alias": "The Mira Vale fan", "similarity": 0.34, "listens": 900, "artists": 120, "topArtist": "Mira Vale",
      "topShare": 0.3, "shared": []}]}"#;
    let company: Company = serde_json::from_str(json).unwrap();
    assert_eq!(
        company
            .twin
            .as_ref()
            .and_then(|t| t.gift.as_ref())
            .and_then(|g| g.song_id.as_deref()),
        Some("s1")
    );
    assert_eq!(company.twin.as_ref().and_then(|t| t.weekday.as_deref()), Some("Sunday"));
    assert!(company.party.first().unwrap().gift.is_none());
}
