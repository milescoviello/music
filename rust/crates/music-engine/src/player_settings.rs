//! Plexamp's player preferences: the quick-skip buttons and how far they jump, whether
//! starting something opens the full player, the seekbar, the player's background, and
//! how lyrics are read along to. Same keys and defaults as Swift's `PlayerSettings`.

use music_core::settings::Settings;

mod keys {
    pub const SHOW_SKIP: &str = "player.showSkip";
    pub const SKIP_BACK: &str = "player.skipBack";
    pub const SKIP_FORWARD: &str = "player.skipForward";
    pub const OPENS_PLAYER: &str = "player.opensOnPlay";
    pub const SEEKBAR: &str = "player.seekbar";
    pub const BACKGROUND: &str = "player.background";
    pub const ROMANIZES: &str = "lyrics.romanize";
    pub const TRANSLATES: &str = "lyrics.translate";
    pub const SHUFFLE: &str = "player.shuffle";
    pub const KEEP_AWAKE: &str = "screen.keepAwake";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    Flat,
    Smooth,
    Ultrablur,
}

impl Background {
    pub const ALL: [Background; 3] = [Background::Flat, Background::Smooth, Background::Ultrablur];
    pub fn raw(self) -> &'static str {
        match self {
            Background::Flat => "flat",
            Background::Smooth => "smooth",
            Background::Ultrablur => "ultrablur",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Background::Flat => "Flat",
            Background::Smooth => "Smooth",
            Background::Ultrablur => "Ultrablur",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekbarStyle {
    Smooth,
    Bars,
    Line,
}

impl SeekbarStyle {
    pub const ALL: [SeekbarStyle; 3] = [SeekbarStyle::Smooth, SeekbarStyle::Bars, SeekbarStyle::Line];
    pub fn raw(self) -> &'static str {
        match self {
            SeekbarStyle::Smooth => "smooth",
            SeekbarStyle::Bars => "bars",
            SeekbarStyle::Line => "line",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            SeekbarStyle::Smooth => "Smooth",
            SeekbarStyle::Bars => "Bars",
            SeekbarStyle::Line => "Line",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShuffleStyle {
    Random,
    Smart,
    Smooth,
}

impl ShuffleStyle {
    pub const ALL: [ShuffleStyle; 3] = [ShuffleStyle::Random, ShuffleStyle::Smart, ShuffleStyle::Smooth];
    pub fn raw(self) -> &'static str {
        match self {
            ShuffleStyle::Random => "random",
            ShuffleStyle::Smart => "smart",
            ShuffleStyle::Smooth => "smooth",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            ShuffleStyle::Random => "Random",
            ShuffleStyle::Smart => "Smart",
            ShuffleStyle::Smooth => "Smooth",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            ShuffleStyle::Random => "Every order equally likely.",
            ShuffleStyle::Smart => {
                "Songs not heard lately lean early, ones skipped lately lean late, and no artist twice running."
            }
            ShuffleStyle::Smooth => {
                "Each next song chosen to flow from the one before: tempo, key, loudness and sound."
            }
        }
    }
}

/// The settings as they stand: read whole, so screens compare one value.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerSettings {
    pub shows_skip_buttons: bool,
    pub skip_back_seconds: i64,
    pub skip_forward_seconds: i64,
    pub opens_player_on_play: bool,
    pub seekbar: SeekbarStyle,
    pub background: Background,
    pub romanizes_lyrics: bool,
    pub translates_lyrics: bool,
    pub shuffle: ShuffleStyle,
    pub keeps_screen_on: bool,
}

pub const SKIP_OPTIONS: [i64; 4] = [10, 15, 30, 45];

/// One change, written under Swift's key.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    ShowsSkipButtons(bool),
    SkipBack(i64),
    SkipForward(i64),
    OpensPlayerOnPlay(bool),
    Seekbar(SeekbarStyle),
    Background(Background),
    RomanizesLyrics(bool),
    TranslatesLyrics(bool),
    Shuffle(ShuffleStyle),
    KeepsScreenOn(bool),
}

impl PlayerSettings {
    pub fn load(s: &Settings) -> PlayerSettings {
        PlayerSettings {
            shows_skip_buttons: s.bool_or(keys::SHOW_SKIP, false),
            skip_back_seconds: s.int(keys::SKIP_BACK).unwrap_or(10),
            skip_forward_seconds: s.int(keys::SKIP_FORWARD).unwrap_or(30),
            opens_player_on_play: s.bool_or(keys::OPENS_PLAYER, false),
            seekbar: s
                .string(keys::SEEKBAR)
                .and_then(|r| SeekbarStyle::ALL.into_iter().find(|x| x.raw() == r))
                .unwrap_or(SeekbarStyle::Smooth),
            background: s
                .string(keys::BACKGROUND)
                .and_then(|r| Background::ALL.into_iter().find(|x| x.raw() == r))
                .unwrap_or(Background::Ultrablur),
            romanizes_lyrics: s.bool_or(keys::ROMANIZES, false),
            translates_lyrics: s.bool_or(keys::TRANSLATES, false),
            shuffle: s
                .string(keys::SHUFFLE)
                .and_then(|r| ShuffleStyle::ALL.into_iter().find(|x| x.raw() == r))
                .unwrap_or(ShuffleStyle::Random),
            keeps_screen_on: s.bool_or(keys::KEEP_AWAKE, false),
        }
    }

    pub fn write(s: &Settings, change: &Change) {
        match change {
            Change::ShowsSkipButtons(v) => s.set(keys::SHOW_SKIP, *v),
            Change::SkipBack(v) => s.set(keys::SKIP_BACK, *v),
            Change::SkipForward(v) => s.set(keys::SKIP_FORWARD, *v),
            Change::OpensPlayerOnPlay(v) => s.set(keys::OPENS_PLAYER, *v),
            Change::Seekbar(v) => s.set(keys::SEEKBAR, v.raw()),
            Change::Background(v) => s.set(keys::BACKGROUND, v.raw()),
            Change::RomanizesLyrics(v) => s.set(keys::ROMANIZES, *v),
            Change::TranslatesLyrics(v) => s.set(keys::TRANSLATES, *v),
            Change::Shuffle(v) => {
                let was = PlayerSettings::load(s).shuffle;
                s.set(keys::SHUFFLE, v.raw());
                music_core::settings_log::changed("Shuffle", was.title(), v.title());
            }
            Change::KeepsScreenOn(v) => s.set(keys::KEEP_AWAKE, *v),
        }
    }
}
