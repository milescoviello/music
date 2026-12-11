//! Settings' Experience page.

use super::*;

/// A combo over an enum's `ALL` and `title`, writing `Change` through the app. The values
/// are owned so the selection closure can outlive the call.
pub(super) fn enum_combo<T: Copy + PartialEq + Clone + 'static>(
    title: &str,
    all: Vec<T>,
    current: T,
    label: impl Fn(T) -> String,
    change: impl Fn(T) + 'static,
) -> adw::ComboRow {
    let labels: Vec<String> = all.iter().map(|v| label(*v)).collect();
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let row = adw::ComboRow::new();
    row.set_title(&glib::markup_escape_text(title));
    row.set_model(Some(&gtk::StringList::new(&refs)));
    let index = all.iter().position(|v| *v == current).unwrap_or(0);
    row.set_selected(index as u32);
    row.connect_selected_notify(move |row| {
        if let Some(value) = all.get(row.selected() as usize) {
            change(*value);
        }
    });
    row
}

/// Experience: the player's looks and the quick-skip buttons.
pub fn experience(env: &Env) -> Page {
    use music_engine::player_settings::{Background, Change, SKIP_OPTIONS, SeekbarStyle, ShuffleStyle};
    let app = env.app.clone();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let settings = app.player_settings();

    // Player: the full-player switch, the seekbar, the background, the shuffle, the screen.
    let player = adw::PreferencesGroup::new();
    player.set_title("Player");
    player.set_description(Some("Show Full Player opens the player whenever something starts playing. The Smooth and Bars seekbars draw the track's loudness. Keep Screen On stops the screen blanking while the app is open. Random shuffle makes every order equally likely; Smart puts songs not heard lately earlier, ones skipped lately later, and no artist twice running; Smooth picks each next song to flow from the one before, by tempo, key, loudness and sound."));
    let opens = toggle("Show Full Player", settings.opens_player_on_play, {
        let app = app.clone();
        move |on| app.change_player_setting(Change::OpensPlayerOnPlay(on))
    });
    let seekbar = enum_combo(
        "Seekbar Style",
        SeekbarStyle::ALL.to_vec(),
        settings.seekbar,
        |s| s.title().to_string(),
        {
            let app = app.clone();
            move |s| app.change_player_setting(Change::Seekbar(s))
        },
    );
    let background = enum_combo(
        "Background",
        Background::ALL.to_vec(),
        settings.background,
        |b| b.title().to_string(),
        {
            let app = app.clone();
            move |b| app.change_player_setting(Change::Background(b))
        },
    );
    let shuffle = enum_combo(
        "Shuffle",
        ShuffleStyle::ALL.to_vec(),
        settings.shuffle,
        |s| s.title().to_string(),
        {
            let app = app.clone();
            move |s| app.change_player_setting(Change::Shuffle(s))
        },
    );
    let awake = toggle("Keep Screen On", settings.keeps_screen_on, {
        let app = app.clone();
        move |on| app.change_player_setting(Change::KeepsScreenOn(on))
    });
    player.add(&opens);
    player.add(&seekbar);
    player.add(&background);
    player.add(&shuffle);
    player.add(&awake);
    column.append(&player.upcast::<gtk::Widget>());

    // Quick Skip: the switch and the two second-counts.
    let quick = adw::PreferencesGroup::new();
    quick.set_title("Quick Skip");
    quick.set_description(Some("Buttons either side of the transport that jump within the track — for mixes, live sets and anything long. Playback speed is in the player's menu."));
    let shows = toggle("Music Quick Skip", settings.shows_skip_buttons, {
        let app = app.clone();
        move |on| app.change_player_setting(Change::ShowsSkipButtons(on))
    });
    let skip_label = |v: i64| format!("{v} sec");
    let back = enum_combo(
        "Skip Backwards",
        SKIP_OPTIONS.to_vec(),
        settings.skip_back_seconds,
        skip_label,
        {
            let app = app.clone();
            move |v| app.change_player_setting(Change::SkipBack(v))
        },
    );
    let forward = enum_combo(
        "Skip Forwards",
        SKIP_OPTIONS.to_vec(),
        settings.skip_forward_seconds,
        skip_label,
        {
            let app = app.clone();
            move |v| app.change_player_setting(Change::SkipForward(v))
        },
    );
    back.set_sensitive(settings.shows_skip_buttons);
    forward.set_sensitive(settings.shows_skip_buttons);
    {
        let (back, forward) = (back.clone(), forward.clone());
        shows.connect_active_notify(move |row| {
            back.set_sensitive(row.is_active());
            forward.set_sensitive(row.is_active());
        });
    }
    quick.add(&shows);
    quick.add(&back);
    quick.add(&forward);
    column.append(&quick.upcast::<gtk::Widget>());

    // Home Screen: what it shows is chosen from Home's own menu; here only the reset.
    let home = adw::PreferencesGroup::new();
    home.set_title("Home Screen");
    home.set_description(Some(
        "Choose which shelves Home shows, and in what order \u{2014} from Home's own menu.",
    ));
    let reset = adw::ButtonRow::new();
    reset.set_title("Reset Home Screen");
    reset.set_start_icon_name(Some("edit-undo-symbolic"));
    reset.add_css_class("destructive-action");
    {
        let app = app.clone();
        reset.connect_activated(move |_| app.settings.remove(music_engine::home::LAYOUT_KEY));
    }
    home.add(&reset);
    column.append(&home.upcast::<gtk::Widget>());

    preferences_page("Experience", &column)
}
