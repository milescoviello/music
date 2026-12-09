//! Lyrics that follow the music: the line being sung lit and held a third of the way down,
//! the others fading with distance. Click a line to go there. Scrolling by hand stops the
//! following for four seconds. Fix Lyrics times them by hand and saves them into the song's
//! file on the server. Romanized and translated from the lyrics' own menu. (Swift:
//! `LyricsPane`.)

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_core::lyrics::{self, LyricsTiming, WordCue};
use music_core::models::{LyricLine, Song, StructuredLyrics};
use music_engine::lyrics_service::{FoundLyrics, LyricsService, Translation};
use music_engine::player_settings::Change;

use crate::env::Env;
use crate::menus::{self, Item};

struct Row {
    line: gtk::Label,
    romanized: gtk::Label,
    translated: gtk::Label,
    note: gtk::Label,
    time: gtk::Label,
}

pub struct LyricsPane {
    pub root: gtk::Overlay,
    env: Env,
    lines: gtk::Box,
    scroller: gtk::ScrolledWindow,
    status: adw::Bin,
    stack: gtk::Stack,
    menu: gtk::MenuButton,
    rows: RefCell<Vec<Row>>,
    translation_note: gtk::Label,
    translating: RefCell<Option<glib::JoinHandle<()>>>,
    lyrics: RefCell<Option<StructuredLyrics>>,
    song_id: RefCell<Option<String>>,
    loaded_id: RefCell<Option<String>>,
    shown_id: RefCell<Option<String>>,
    active: Cell<Option<usize>>,
    hold_until: Cell<Option<Instant>>,
    animation: RefCell<Option<adw::TimedAnimation>>,
    is_unreachable: Cell<bool>,
    load_generation: Cell<u64>,

    cues: RefCell<HashMap<usize, Vec<WordCue>>>,
    word_line: Cell<Option<usize>>,
    word_source: RefCell<Option<glib::SourceId>>,

    timing: RefCell<Option<LyricsTiming>>,
    timing_song_id: RefCell<Option<String>>,
    is_saving: Cell<bool>,
    timing_showed_playing: Cell<Option<bool>>,
    timing_bar: gtk::Box,
    timing_note: gtk::Label,
    timing_error: gtk::Label,
    shift_label: gtk::Label,
    progress_label: gtk::Label,
    nudges: Vec<gtk::Button>,
    now_button: gtk::Button,
    undo_button: gtk::Button,
    save_button: gtk::Button,
    cancel_button: gtk::Button,
}

/// Left-aligned, as Swift's `Label` starts.
fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn set_css(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// `0:12.34`.
fn stamp(milliseconds: i64) -> String {
    let hundredths = milliseconds / 10;
    format!(
        "{}:{:02}.{:02}",
        hundredths / 6000,
        hundredths / 100 % 60,
        hundredths % 100
    )
}

fn shift_text(milliseconds: i64) -> String {
    if milliseconds == 0 {
        return "All lines".into();
    }
    let seconds = format!("{:.1}", milliseconds.abs() as f64 / 1000.0);
    if milliseconds > 0 {
        format!("{seconds} s later")
    } else {
        format!("{seconds} s sooner")
    }
}

impl LyricsPane {
    pub fn new(env: &Env) -> Rc<LyricsPane> {
        let lines = gtk::Box::new(gtk::Orientation::Vertical, 0);
        lines.set_margin_start(24);
        lines.set_margin_end(24);
        lines.set_margin_top(120);
        lines.set_margin_bottom(120);
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(720);
        clamp.set_child(Some(&lines));
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&clamp));
        scroller.set_vexpand(true);
        scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        let status = adw::Bin::new();
        let stack = gtk::Stack::new();
        stack.add_named(&scroller, Some("lyrics"));
        stack.add_named(&status, Some("status"));
        stack.set_vexpand(true);

        let nudges: Vec<gtk::Button> = [(-500, "−0.5"), (-100, "−0.1"), (100, "+0.1"), (500, "+0.5")]
            .iter()
            .map(|(ms, title)| {
                let b = gtk::Button::with_label(title);
                b.add_css_class("flat");
                let amount: String = title.chars().skip(1).collect();
                b.set_tooltip_text(Some(&if *ms > 0 {
                    format!("Every line {amount} s later")
                } else {
                    format!("Every line {amount} s sooner")
                }));
                b
            })
            .collect();
        let now_button = gtk::Button::with_label("Line Starts Now");
        now_button.add_css_class("suggested-action");
        let undo_button = gtk::Button::from_icon_name("edit-undo-symbolic");
        undo_button.add_css_class("flat");
        undo_button.set_tooltip_text(Some("Undo"));
        let save_button = gtk::Button::with_label("Save");
        save_button.add_css_class("suggested-action");
        let cancel_button = gtk::Button::with_label("Cancel");
        cancel_button.add_css_class("flat");
        let timing_bar = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&stack);
        body.append(&timing_bar);
        let root = gtk::Overlay::new();
        root.set_child(Some(&body));

        let translation_note = label("", &["caption", "dim"]);
        translation_note.set_wrap(true);
        translation_note.set_visible(false);
        translation_note.set_xalign(0.5);
        translation_note.set_margin_top(8);
        translation_note.set_margin_bottom(8);

        let pane = Rc::new_cyclic(|weak: &Weak<LyricsPane>| {
            let w = weak.clone();
            let e = env.clone();
            let menu = menus::menu_button(
                "preferences-desktop-locale-symbolic",
                &["circular", "osd"],
                "Lyrics Options",
                move || {
                    let Some(pane) = w.upgrade() else {
                        return Vec::new();
                    };
                    let settings = e.app.player_settings();
                    let p = w.clone();
                    let fix = if pane.loaded_id.borrow().is_some() {
                        menus::action("Fix Lyrics", move || {
                            if let Some(p) = p.upgrade() {
                                p.start_timing();
                            }
                        })
                    } else {
                        Item::Disabled("Fix Lyrics".into())
                    };
                    let (a, b) = (e.app.clone(), e.app.clone());
                    vec![
                        vec![fix],
                        vec![
                            menus::toggle("Romanize", settings.romanizes_lyrics, move |on| {
                                a.change_player_setting(Change::RomanizesLyrics(on))
                            }),
                            menus::toggle("Translate to English", settings.translates_lyrics, move |on| {
                                b.change_player_setting(Change::TranslatesLyrics(on))
                            }),
                        ],
                    ]
                },
            );
            menu.set_halign(gtk::Align::End);
            menu.set_valign(gtk::Align::Start);
            {
                let m = &menu;
                m.set_margin_top(12);
                m.set_margin_bottom(12);
                m.set_margin_start(12);
                m.set_margin_end(12);
            }
            LyricsPane {
                root,
                env: env.clone(),
                lines,
                scroller,
                status,
                stack,
                menu,
                rows: RefCell::new(Vec::new()),
                translation_note,
                translating: RefCell::new(None),
                lyrics: RefCell::new(None),
                song_id: RefCell::new(None),
                loaded_id: RefCell::new(None),
                shown_id: RefCell::new(None),
                active: Cell::new(None),
                hold_until: Cell::new(None),
                animation: RefCell::new(None),
                is_unreachable: Cell::new(false),
                load_generation: Cell::new(0),
                cues: RefCell::new(HashMap::new()),
                word_line: Cell::new(None),
                word_source: RefCell::new(None),
                timing: RefCell::new(None),
                timing_song_id: RefCell::new(None),
                is_saving: Cell::new(false),
                timing_showed_playing: Cell::new(None),
                timing_bar,
                timing_note: {
                    let l = label("", &["caption"]);
                    l.set_wrap(true);
                    l
                },
                timing_error: {
                    let l = label("", &["caption", "error"]);
                    l.set_wrap(true);
                    l
                },
                shift_label: label("", &["caption", "numeric"]),
                progress_label: label("", &["caption", "dim", "numeric"]),
                nudges,
                now_button,
                undo_button,
                save_button,
                cancel_button,
            }
        });
        pane.root.add_overlay(&pane.menu);
        pane.build_timing_bar();
        crate::reactive::keep(&pane.root, pane.clone());

        let weak = Rc::downgrade(&pane);
        env.playback.watch(&pane.root, move |_, s| {
            let Some(pane) = weak.upgrade() else { return };
            let id = s.current.as_ref().map(|c| c.id.clone());
            if *pane.song_id.borrow() != id {
                *pane.song_id.borrow_mut() = id;
                pane.load(None);
            }
            pane.follow();
        });
        let weak = Rc::downgrade(&pane);
        let last_settings = RefCell::new(env.app.player_settings());
        env.hub.watch(&pane.root, move |_, hub| {
            let Some(pane) = weak.upgrade() else { return };
            let now = pane.env.app.player_settings();
            let was = last_settings.replace(now.clone());
            if was.romanizes_lyrics != now.romanizes_lyrics {
                pane.apply_romanization();
            }
            if was.translates_lyrics != now.translates_lyrics {
                pane.apply_translation();
            }
            // Lyrics the server could not be asked for, once it answers again.
            if !hub.server_silent && pane.is_unreachable.get() {
                pane.load(None);
            }
        });
        // Loaded while hidden behind the cover, the lyrics had nowhere to scroll to.
        let weak = Rc::downgrade(&pane);
        pane.scroller.connect_map(move |_| {
            if let Some(pane) = weak.upgrade() {
                let index = pane
                    .timing
                    .borrow()
                    .as_ref()
                    .and_then(|t| t.next())
                    .or(pane.active.get());
                if let Some(index) = index {
                    pane.scroll_once_laid_out(index);
                }
            }
        });
        // Touching the scroll stops the following; it resumes four seconds later.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let weak = Rc::downgrade(&pane);
        scroll.connect_scroll(move |_, _, _| {
            if let Some(pane) = weak.upgrade() {
                pane.hold_until.set(Some(Instant::now() + Duration::from_secs(4)));
            }
            glib::Propagation::Proceed
        });
        pane.scroller.add_controller(scroll);
        pane
    }

    fn weak(self: &Rc<Self>) -> Weak<LyricsPane> {
        Rc::downgrade(self)
    }

    fn current_song(&self) -> Option<Song> {
        self.env.playback.with(|s| s.current.clone())
    }

    fn spinner_status(&self) {
        let spinner = adw::Spinner::new();
        spinner.set_size_request(32, 32);
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        self.status.set_child(Some(&spinner));
        self.stack.set_visible_child_name("status");
    }

    /// `saved`: lyrics just saved, shown as they are.
    fn load(self: &Rc<Self>, saved: Option<StructuredLyrics>) {
        // A song being timed by hand stays on screen when the next one starts.
        if self.timing.borrow().is_some() {
            return;
        }
        let Some(song) = self.current_song() else {
            clear(&self.lines);
            self.rows.borrow_mut().clear();
            return;
        };
        let generation = self.load_generation.get() + 1;
        self.load_generation.set(generation);
        *self.loaded_id.borrow_mut() = None;
        self.spinner_status();
        clear(&self.lines);
        self.rows.borrow_mut().clear();
        self.active.set(None);
        self.stop_words();
        self.cues.borrow_mut().clear();
        if let Some(t) = self.translating.borrow_mut().take() {
            t.abort();
        }
        self.translation_note.set_visible(false);
        self.is_unreachable.set(false);

        if let Some(saved) = saved {
            *self.lyrics.borrow_mut() = Some(saved);
            *self.shown_id.borrow_mut() = Some(song.id.clone());
            self.show_loaded(&song, Vec::new(), song.id.clone(), false);
            return;
        }
        // Said at once while the server has been answering nothing, rather than after a
        // request's whole timeout; shown all the same if it answers.
        let kept_here = LyricsService::load(&self.env.app, &song.id).is_some_and(|s| !s.is_empty());
        if !kept_here && self.env.app.is_server_silent() {
            self.show_unreachable();
        }
        let app = self.env.app.clone();
        let weak = self.weak();
        let wanted = song.clone();
        self.env
            .load(async move { app.lyrics.fetch(&app, &wanted).await }, move |fetched| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.load_generation.get() != generation
                    || pane.timing.borrow().is_some()
                    || pane.song_id.borrow().as_deref() != Some(song.id.as_str())
                {
                    return;
                }
                *pane.lyrics.borrow_mut() = lyrics::shown(&fetched.sets, lyrics::preferred_language().as_deref());
                *pane.shown_id.borrow_mut() = Some(fetched.kept_id.clone());
                pane.show_loaded(&song, fetched.kept, fetched.kept_id, fetched.unanswered);
            });
    }

    fn show_loaded(self: &Rc<Self>, song: &Song, kept: Vec<StructuredLyrics>, kept_id: String, unanswered: bool) {
        let Some(lyrics) = self.lyrics.borrow().clone().filter(|l| !l.lines().is_empty()) else {
            if unanswered {
                self.show_unreachable();
            } else {
                self.show_missing(&song.id);
            }
            return;
        };
        self.show_lines(lyrics.lines(), lyrics.synced);
        // Room for the line being sung to sit part-way down; lyrics with no timing have no
        // such line.
        self.lines.set_margin_top(if lyrics.synced { 120 } else { 16 });
        self.lines.prepend(&self.translation_note);
        if !lyrics.synced {
            let note = label("Lyrics not timed", &["caption", "dim"]);
            note.set_xalign(0.5);
            note.set_margin_top(8);
            note.set_margin_bottom(8);
            self.lines.prepend(&note);
            for row in self.rows.borrow().iter() {
                set_css(&row.line, "past", true);
            }
        }
        self.stack.set_visible_child_name("lyrics");
        *self.loaded_id.borrow_mut() = Some(song.id.clone());
        self.scroller.vadjustment().set_value(0.0);
        self.apply_romanization();
        self.apply_translation();
        self.follow();
        if let Some(active) = self.active.get() {
            self.scroll_once_laid_out(active);
        }
        if lyrics.synced {
            self.load_words(&song.id, &kept_id, &lyrics);
        }
        if !kept.is_empty() {
            let app = self.env.app.clone();
            let weak = self.weak();
            let id = song.id.clone();
            self.env.load(
                async move { app.lyrics.refresh_kept(&app, &kept, &kept_id).await },
                move |fresh| {
                    let Some(pane) = weak.upgrade() else { return };
                    if fresh.is_none()
                        || pane.loaded_id.borrow().as_deref() != Some(id.as_str())
                        || pane.song_id.borrow().as_deref() != Some(id.as_str())
                        || pane.timing.borrow().is_some()
                    {
                        return;
                    }
                    pane.load(None);
                },
            );
        }
    }

    fn status_page(icon: &str, title: &str, description: &str, child: &impl IsA<gtk::Widget>) -> adw::StatusPage {
        let page = adw::StatusPage::new();
        page.set_icon_name(Some(icon));
        page.set_title(title);
        page.set_description(Some(description));
        page.set_child(Some(child));
        page
    }

    /// No lyrics kept, and the server answered nothing.
    fn show_unreachable(self: &Rc<Self>) {
        self.is_unreachable.set(true);
        let retry = gtk::Button::with_label("Try Again");
        retry.add_css_class("pill");
        retry.set_halign(gtk::Align::Center);
        let page = Self::status_page(
            "network-offline-symbolic",
            "Can't Reach the Music Server",
            "The lyrics show once it answers. Downloaded songs keep theirs for offline.",
            &retry,
        );
        self.status.set_child(Some(&page));
        self.stack.set_visible_child_name("status");
        let weak = self.weak();
        retry.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.load(None);
            }
        });
    }

    /// No lyrics, and a way to find some: LRCLIB, through the service.
    fn show_missing(self: &Rc<Self>, song_id: &str) {
        let find = gtk::Button::with_label("Find Lyrics");
        find.add_css_class("suggested-action");
        find.add_css_class("pill");
        find.set_halign(gtk::Align::Center);
        let page = Self::status_page(
            "music-lyrics-symbolic",
            "No Lyrics",
            "There are no lyrics for this track.",
            &find,
        );
        self.status.set_child(Some(&page));
        self.stack.set_visible_child_name("status");
        let weak = self.weak();
        let id = song_id.to_string();
        let (f, p) = (find.clone(), page.clone());
        find.connect_clicked(move |_| {
            f.set_sensitive(false);
            p.set_description(Some("Looking on LRCLIB…"));
            let Some(pane) = weak.upgrade() else { return };
            let app = pane.env.app.clone();
            let wanted = id.clone();
            let (weak, f, p, id) = (weak.clone(), f.clone(), p.clone(), id.clone());
            pane.env
                .load(async move { app.lyrics.find(&app, &wanted).await }, move |answer| {
                    let Some(pane) = weak.upgrade() else { return };
                    let said = match answer {
                        Ok(FoundLyrics::Found(lyrics)) => {
                            if pane.song_id.borrow().as_deref() == Some(id.as_str()) {
                                pane.load(Some(lyrics));
                            }
                            return;
                        }
                        Ok(FoundLyrics::NotFound) => "LRCLIB has no lyrics for this recording.".to_string(),
                        Ok(FoundLyrics::Instrumental) => "LRCLIB lists this song as instrumental.".to_string(),
                        Err(error) => error,
                    };
                    if pane.song_id.borrow().as_deref() == Some(id.as_str()) {
                        p.set_description(Some(&said));
                        f.set_sensitive(true);
                    }
                });
        });
    }

    /// A row for each line. A click goes to the line, or while timing marks it.
    fn show_lines(self: &Rc<Self>, shown: &[LyricLine], clickable: bool) {
        let mut rows = self.rows.borrow_mut();
        for (index, line) in shown.iter().enumerate() {
            let text = if line.value.is_empty() {
                "♪"
            } else {
                line.value.as_str()
            };
            let main = label(text, &["lyric-line"]);
            let romanized = label("", &["dim"]);
            let translated = label("", &["lyric-translation"]);
            let note = label("", &["lyric-note"]);
            let time = label("", &["caption", "dim", "numeric"]);
            for l in [&main, &romanized, &translated, &note, &time] {
                l.set_wrap(true);
                l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            }
            for l in [&romanized, &translated, &note, &time] {
                l.set_visible(false);
            }
            let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
            for l in [&main, &romanized, &translated, &note, &time] {
                row.append(l);
            }
            row.set_margin_top(8);
            row.set_margin_bottom(8);
            if clickable {
                let click = gtk::GestureClick::new();
                let weak = self.weak();
                click.connect_released(move |_, _, _, _| {
                    if let Some(p) = weak.upgrade() {
                        p.clicked(index);
                    }
                });
                row.add_controller(click);
                row.set_cursor_from_name(Some("pointer"));
            }
            let weak = self.weak();
            menus::context_menu(&row, move || weak.upgrade().and_then(|p| p.line_menu(index)));
            self.lines.append(&row);
            rows.push(Row {
                line: main,
                romanized,
                translated,
                note,
                time,
            });
        }
    }

    fn clicked(self: &Rc<Self>, index: usize) {
        if self.timing.borrow().is_some() {
            return self.mark_line(index);
        }
        let lyrics = self.lyrics.borrow();
        let Some(lyrics) = lyrics.as_ref().filter(|l| l.synced) else {
            return;
        };
        let Some(start) = lyrics.lines().get(index).and_then(|l| l.start) else {
            return;
        };
        let seconds = (start - lyrics.offset.unwrap_or(0)).max(0) as f64 / 1000.0;
        self.env.command(move |p| p.seek(seconds));
    }

    // MARK: Romanization and translation

    fn language(lyrics: &StructuredLyrics) -> Option<String> {
        let text: Vec<String> = lyrics.lines().iter().map(|l| l.value.clone()).collect();
        lyrics::language::detect(&text, lyrics.lang.as_deref())
    }

    fn apply_romanization(self: &Rc<Self>) {
        if self.timing.borrow().is_some() {
            return;
        }
        let Some(lyrics) = self.lyrics.borrow().clone() else {
            return;
        };
        if !self.env.app.player_settings().romanizes_lyrics {
            for row in self.rows.borrow().iter() {
                row.romanized.set_visible(false);
            }
            return;
        }
        let text: Vec<String> = lyrics.lines().iter().map(|l| l.value.clone()).collect();
        let language = Self::language(&lyrics);
        let id = self.song_id.borrow().clone();
        let kept_id = self.shown_id.borrow().clone().or(id.clone()).unwrap_or_default();
        let app = self.env.app.clone();
        let place = LyricsService::place_for(&app, &kept_id);
        let weak = self.weak();
        self.env.load(
            async move { LyricsService::romanize(&app, &text, language.as_deref(), &kept_id, place).await },
            move |romanized| {
                let Some(pane) = weak.upgrade() else { return };
                let rows = pane.rows.borrow();
                if *pane.song_id.borrow() != id || rows.len() != romanized.len() {
                    return;
                }
                let on = pane.env.app.player_settings().romanizes_lyrics;
                for (row, value) in rows.iter().zip(romanized) {
                    row.romanized.set_text(value.as_deref().unwrap_or(""));
                    row.romanized.set_visible(value.is_some() && on);
                }
            },
        );
    }

    fn hide_translation(&self) {
        for row in self.rows.borrow().iter() {
            row.translated.set_visible(false);
            row.note.set_visible(false);
        }
        self.translation_note.set_visible(false);
    }

    /// Each line's English beneath it, from the sonic service, kept once made. Only lyrics
    /// not in English, and only the lines that need it. A whole-song translation made on
    /// the server replaces any other kept here.
    fn apply_translation(self: &Rc<Self>) {
        if let Some(t) = self.translating.borrow_mut().take() {
            t.abort();
        }
        if self.timing.borrow().is_some() {
            return;
        }
        let (Some(lyrics), Some(id)) = (self.lyrics.borrow().clone(), self.song_id.borrow().clone()) else {
            return;
        };
        if !self.env.app.player_settings().translates_lyrics {
            return self.hide_translation();
        }
        let text: Vec<String> = lyrics.lines().iter().map(|l| l.value.clone()).collect();
        let language = Self::language(&lyrics);
        let wanted = lyrics::language::lines_to_translate(&text);
        if lyrics::language::is_english(language.as_deref()) || wanted.is_empty() {
            self.hide_translation();
            self.env.app.log(
                "lyrics",
                &format!(
                    "{id}: lyrics in {}, {} lines worth translating: none asked",
                    language.as_deref().unwrap_or("an unknown language"),
                    wanted.len()
                ),
            );
            return;
        }
        let kept_id = self.shown_id.borrow().clone().unwrap_or(id.clone());
        let keep = self.env.app.downloads_center.is_downloaded_id(&self.env.app, &kept_id);
        let app = self.env.app.clone();
        let weak = self.weak();
        let task = glib::spawn_future_local(async move {
            let show = |translations: &[Option<String>], notes: &[Option<String>]| {
                let Some(pane) = weak.upgrade() else { return };
                let rows = pane.rows.borrow();
                if pane.song_id.borrow().as_deref() != Some(id.as_str()) || rows.len() != translations.len() {
                    return;
                }
                for (index, (row, english)) in rows.iter().zip(translations).enumerate() {
                    row.translated.set_text(english.as_deref().unwrap_or(""));
                    row.translated.set_visible(english.is_some());
                    let note = english.as_ref().and(notes.get(index).cloned().flatten());
                    row.note.set_text(note.as_deref().unwrap_or(""));
                    row.note.set_visible(note.is_some());
                }
                pane.translation_note.set_visible(false);
            };
            let say = |note: &str| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.song_id.borrow().as_deref() == Some(id.as_str()) {
                    pane.translation_note.set_text(note);
                    pane.translation_note.set_visible(true);
                }
            };
            let source: Vec<String> = wanted.iter().map(|i| text[*i].clone()).collect();
            let language_code = language.clone().unwrap_or_default();
            let ask = |made_only: bool| {
                let (app, source, language_code, kept_id) =
                    (app.clone(), source.clone(), language_code.clone(), kept_id.clone());
                app.runtime.spawn({
                    let app = app.clone();
                    async move {
                        LyricsService::translate(
                            &app,
                            &source,
                            &language_code,
                            Some(&kept_id),
                            Duration::from_secs(20),
                            made_only,
                        )
                        .await
                    }
                })
            };
            if let Some(kept) = app.lyrics.kept_translation(&app, &kept_id, &text) {
                show(&kept.translations, &kept.notes);
                app.log(
                    "lyrics",
                    &format!(
                        "{id}: kept translation by {}{}",
                        kept.engine.as_deref().unwrap_or("the service"),
                        if kept.is_final() {
                            ""
                        } else {
                            ", not final: asking for the whole-song one"
                        }
                    ),
                );
                if app.is_server_silent() {
                    return;
                }
                // One quiet ask for the server's whole-song translation, even over a kept one.
                if let Ok(Ok(Translation::Done(answer))) = ask(false).await
                    && answer.is_whole_song()
                {
                    let (lines, notes) = lyrics::placed(&answer.lines, &answer.notes, &wanted, &text);
                    if kept.is_final() && lines == kept.translations && notes == kept.notes {
                        return;
                    }
                    show(&lines, &notes);
                    app.lyrics.save_translation(
                        &app,
                        &lines,
                        Some(&notes),
                        answer.engine.as_deref(),
                        &text,
                        &kept_id,
                        keep,
                    );
                    app.log(
                        "lyrics",
                        &format!(
                            "{id}: whole-song translation by {} in place of the kept one",
                            answer.engine.as_deref().unwrap_or("?")
                        ),
                    );
                }
                return;
            }
            if app.is_server_silent() {
                return say("Translations come from the music server, which isn't answering.");
            }
            app.log(
                "lyrics",
                &format!(
                    "{id}: asking for {} {} lines",
                    source.len(),
                    language.as_deref().unwrap_or("?")
                ),
            );
            say("Translating…");
            // Asked again every few seconds while the service works on it, for up to five
            // minutes.
            for attempt in 0..75 {
                match ask(false).await {
                    Ok(Ok(Translation::Done(answer))) => {
                        let (lines, notes) = lyrics::placed(&answer.lines, &answer.notes, &wanted, &text);
                        show(&lines, &notes);
                        app.log(
                            "lyrics",
                            &format!(
                                "{id}: translation by {}{}, {} lines, {} notes",
                                answer.engine.as_deref().unwrap_or("?"),
                                if answer.draft { " (draft)" } else { "" },
                                lines.iter().flatten().count(),
                                notes.iter().flatten().count()
                            ),
                        );
                        if !answer.draft {
                            app.lyrics.save_translation(
                                &app,
                                &lines,
                                Some(&notes),
                                answer.engine.as_deref(),
                                &text,
                                &kept_id,
                                keep,
                            );
                            return;
                        }
                        say("A quick translation for now: a better one is on its way.");
                        glib::timeout_future(Duration::from_secs(5)).await;
                    }
                    Ok(Ok(Translation::Translating)) => {
                        if attempt == 3 {
                            say("Translating… The first time takes a minute or two.");
                        }
                        glib::timeout_future(Duration::from_secs(4)).await;
                    }
                    Ok(Ok(Translation::Failed(reason))) => {
                        app.log("lyrics", &format!("{id}: translation failed: {reason}"));
                        return say(&format!("Couldn't translate these lyrics: {reason}"));
                    }
                    Ok(Err(error)) => {
                        app.log("lyrics", &format!("{id}: couldn't reach the translator: {error}"));
                        return say("Couldn't reach the translator.");
                    }
                    Err(_) => return,
                }
            }
            say("The translation is taking too long. Try again later.");
        });
        *self.translating.borrow_mut() = Some(task);
    }

    // MARK: Word by word

    fn load_words(self: &Rc<Self>, id: &str, kept_id: &str, lyrics: &StructuredLyrics) {
        // Where each line is sung: its stamp less the set's offset.
        let offset = lyrics.offset.unwrap_or(0);
        let sung: Vec<LyricLine> = lyrics
            .lines()
            .iter()
            .map(|l| LyricLine {
                start: l.start.map(|s| s - offset),
                value: l.value.clone(),
            })
            .collect();
        let app = self.env.app.clone();
        let place = LyricsService::place_for(&app, kept_id);
        let kept_id = kept_id.to_string();
        let weak = self.weak();
        let id = id.to_string();
        self.env.load(
            async move { app.lyrics.cues(&app, &kept_id, &sung, Some(place)).await },
            move |found| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.loaded_id.borrow().as_deref() != Some(id.as_str()) || pane.timing.borrow().is_some() {
                    return;
                }
                *pane.cues.borrow_mut() = found;
                pane.active.set(None);
                pane.follow();
            },
        );
    }

    /// The line `index` lights up word by word while it is the one sung.
    fn start_words(self: &Rc<Self>, index: Option<usize>) {
        self.stop_words();
        let Some(index) = index else { return };
        let Some(words) = self.cues.borrow().get(&index).cloned() else {
            return;
        };
        let lyrics = self.lyrics.borrow().clone();
        let Some(lyrics) = lyrics else { return };
        let Some(start) = lyrics.lines().get(index).and_then(|l| l.start) else {
            return;
        };
        let Some(label) = self.rows.borrow().get(index).map(|r| r.line.clone()) else {
            return;
        };
        self.word_line.set(Some(index));
        let offset = lyrics.offset.unwrap_or(0);
        let shown = Rc::new(Cell::new(usize::MAX));
        let weak = self.weak();
        let tick = Rc::new(RefCell::new(None::<Box<dyn Fn()>>));
        let t = tick.clone();
        *tick.borrow_mut() = Some(Box::new(move || {
            let Some(pane) = weak.upgrade() else { return };
            if pane.word_line.get() != Some(index) {
                return;
            }
            let into = (pane.env.elapsed_now() * 1000.0) as i64 + offset - start;
            let count = lyrics::word_timing::sung(&words, into);
            if count != shown.get() {
                shown.set(count);
                let done: String = words.iter().take(count).map(|w| w.text.as_str()).collect();
                let rest: String = words.iter().skip(count).map(|w| w.text.as_str()).collect();
                label.set_markup(&format!(
                    "{}<span alpha=\"45%\">{}</span>",
                    glib::markup_escape_text(&done),
                    glib::markup_escape_text(&rest)
                ));
            }
            // Every 60 ms only while the words move and can be seen.
            let wait = if !label.is_mapped() {
                1000
            } else if pane.env.is_time_moving() {
                60
            } else {
                300
            };
            let t2 = t.clone();
            let source = glib::timeout_add_local_once(Duration::from_millis(wait), move || {
                if let Some(f) = t2.borrow().as_ref() {
                    f();
                }
            });
            *pane.word_source.borrow_mut() = Some(source);
        }));
        if let Some(f) = tick.borrow().as_ref() {
            f();
        }
    }

    fn stop_words(&self) {
        if let Some(source) = self.word_source.borrow_mut().take() {
            source.remove();
        }
        if let Some(index) = self.word_line.take() {
            let lyrics = self.lyrics.borrow();
            if let (Some(row), Some(line)) = (
                self.rows.borrow().get(index),
                lyrics.as_ref().and_then(|l| l.lines().get(index)),
            ) {
                row.line.set_text(if line.value.is_empty() { "♪" } else { &line.value });
            }
        }
    }

    // MARK: Following

    fn held(&self) -> bool {
        self.hold_until.get().is_some_and(|until| until > Instant::now())
    }

    fn light(&self, found: Option<usize>) {
        for (index, row) in self.rows.borrow().iter().enumerate() {
            set_css(&row.line, "current", Some(index) == found);
            set_css(&row.line, "past", found.is_some_and(|f| index < f));
        }
    }

    /// The line being sung, lit and scrolled to only when it moved.
    fn follow(self: &Rc<Self>) {
        if self.timing.borrow().is_some() {
            return self.follow_timing();
        }
        let lyrics = self.lyrics.borrow().clone();
        let Some(lyrics) = lyrics.filter(|l| l.synced) else {
            return;
        };
        if self.rows.borrow().is_empty() || self.loaded_id.borrow().is_none() {
            return;
        }
        // A positive offset brings the lines sooner.
        let now = (self.env.playback.with(|s| s.elapsed) * 1000.0) as i64 + lyrics.offset.unwrap_or(0);
        let found = lyrics::line_at(lyrics.lines(), now);
        if found == self.active.get() {
            return;
        }
        self.active.set(found);
        self.light(found);
        self.start_words(found);
        if let Some(found) = found
            && !self.held()
        {
            self.scroll(found);
        }
    }

    fn scroll_once_laid_out(self: &Rc<Self>, index: usize) {
        let weak = self.weak();
        glib::timeout_add_local_once(Duration::from_millis(80), move || {
            if let Some(p) = weak.upgrade() {
                p.scroll(index);
            }
        });
    }

    fn scroll(&self, index: usize) {
        let rows = self.rows.borrow();
        let Some(row) = rows.get(index) else { return };
        let Some(point) = row
            .line
            .compute_point(&self.lines, &gtk::graphene::Point::new(0.0, 0.0))
        else {
            return;
        };
        let adjustment = self.scroller.vadjustment();
        let page = adjustment.page_size();
        let target = (point.y() as f64 + 120.0 - page * 0.32).max(0.0);
        let from = adjustment.value();
        if let Some(old) = self.animation.borrow_mut().take() {
            old.skip();
        }
        let a = adjustment.clone();
        let target_fn = adw::CallbackAnimationTarget::new(move |value| a.set_value(value));
        let animation = adw::TimedAnimation::new(&self.scroller, from, target, 400, target_fn);
        animation.play();
        *self.animation.borrow_mut() = Some(animation);
    }

    // MARK: Timing by hand

    fn build_timing_bar(self: &Rc<Self>) {
        for (button, ms) in self.nudges.iter().zip([-500, -100, 100, 500]) {
            let weak = self.weak();
            button.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.change(|t| t.nudge(ms));
                }
            });
        }
        let weak = self.weak();
        self.now_button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                let now = (p.env.elapsed_now() * 1000.0).round() as i64;
                p.change(|t| t.time_next(now));
            }
        });
        let weak = self.weak();
        self.undo_button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.change(|t| t.undo());
            }
        });
        let weak = self.weak();
        self.save_button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.save();
            }
        });
        let weak = self.weak();
        self.cancel_button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.end_timing(None);
            }
        });
        let shift_row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        shift_row.append(&self.nudges[0]);
        shift_row.append(&self.nudges[1]);
        self.shift_label.set_hexpand(true);
        self.shift_label.set_xalign(0.5);
        shift_row.append(&self.shift_label);
        shift_row.append(&self.nudges[2]);
        shift_row.append(&self.nudges[3]);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.append(&self.undo_button);
        self.now_button.set_hexpand(true);
        actions.append(&self.now_button);
        actions.append(&self.save_button);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        self.timing_note.set_hexpand(true);
        self.timing_note.set_xalign(0.0);
        top.append(&self.timing_note);
        top.append(&self.progress_label);
        top.append(&self.cancel_button);
        self.timing_bar.append(&top);
        self.timing_error.set_xalign(0.0);
        self.timing_error.set_visible(false);
        self.timing_bar.append(&self.timing_error);
        self.timing_bar.append(&shift_row);
        self.timing_bar.append(&actions);
        self.timing_bar.add_css_class("lyrics-timing");
        for side in 0..4 {
            match side {
                0 => self.timing_bar.set_margin_top(8),
                1 => self.timing_bar.set_margin_bottom(8),
                2 => self.timing_bar.set_margin_start(8),
                _ => self.timing_bar.set_margin_end(8),
            }
        }
        self.timing_bar.set_valign(gtk::Align::End);
        self.timing_bar.set_visible(false);
    }

    fn start_timing(self: &Rc<Self>) {
        if self.timing.borrow().is_some() {
            return;
        }
        let (Some(lyrics), Some(id)) = (self.lyrics.borrow().clone(), self.loaded_id.borrow().clone()) else {
            return;
        };
        let mut made = LyricsTiming::new(&lyrics);
        if made.was_synced {
            let now = (self.env.elapsed_now() * 1000.0) as i64;
            let current = LyricsTiming::current(now, made.lines()).map(|c| c as i64).unwrap_or(-1);
            let next = (0..made.lines().len()).find(|i| *i as i64 > current && !made.lines()[*i].value.is_empty());
            made.mark(next);
        }
        self.stop_words();
        let next = made.next();
        let lines = made.lines().to_vec();
        *self.timing.borrow_mut() = Some(made);
        *self.timing_song_id.borrow_mut() = Some(id);
        self.timing_showed_playing.set(None);
        if let Some(t) = self.translating.borrow_mut().take() {
            t.abort();
        }
        self.translation_note.set_visible(false);
        self.timing_error.set_visible(false);
        clear(&self.lines);
        self.rows.borrow_mut().clear();
        self.active.set(None);
        self.hold_until.set(None);
        self.lines.set_margin_top(120);
        self.show_lines(&lines, true);
        self.timing_bar.set_visible(true);
        self.menu.set_visible(false);
        self.refresh_timing();
        self.follow_timing();
        if let Some(next) = next {
            self.scroll_once_laid_out(next);
        }
    }

    fn change(self: &Rc<Self>, edit: impl FnOnce(&mut LyricsTiming)) {
        let (marked, next, lines) = {
            let mut timing = self.timing.borrow_mut();
            let Some(current) = timing.as_mut() else {
                return;
            };
            let marked = current.next();
            edit(current);
            (marked, current.next(), current.lines().to_vec())
        };
        if lines.len() != self.rows.borrow().len() {
            clear(&self.lines);
            self.rows.borrow_mut().clear();
            self.show_lines(&lines, true);
        } else {
            for (row, line) in self.rows.borrow().iter().zip(&lines) {
                row.line.set_text(if line.value.is_empty() { "♪" } else { &line.value });
            }
        }
        self.timing_error.set_visible(false);
        self.refresh_timing();
        self.active.set(None);
        self.follow_timing();
        if let Some(next) = next
            && Some(next) != marked
            && !self.held()
        {
            self.scroll(next);
        }
    }

    fn line_menu(self: &Rc<Self>, index: usize) -> Option<Vec<Vec<Item>>> {
        let timing = self.timing.borrow();
        let timing = timing.as_ref()?;
        let words = timing.lines().get(index)?.value.clone();
        let count = timing.lines().len();
        let weak = self.weak();
        let edit = menus::action("Edit Words…", move || {
            let weak = weak.clone();
            crate::dialogs::prompt("Edit Line", None, "", &words, "Done", move |edited| {
                if let Some(p) = weak.upgrade() {
                    p.change(|t| t.edit(index, &edited));
                }
            });
        });
        let weak = self.weak();
        let delete = if count > 1 {
            Item::Destructive(
                "Delete Line".into(),
                Rc::new(move || {
                    if let Some(p) = weak.upgrade() {
                        p.change(|t| t.delete(index));
                    }
                }),
            )
        } else {
            Item::Disabled("Delete Line".into())
        };
        Some(vec![vec![edit, delete]])
    }

    fn shows_playing_song(&self) -> bool {
        self.timing.borrow().is_none() || *self.timing_song_id.borrow() == self.current_song().map(|s| s.id)
    }

    fn mark_line(self: &Rc<Self>, index: usize) {
        self.change(|t| t.mark(Some(index)));
        // A line with a time plays from a moment before it, to time as it comes.
        if !self.shows_playing_song() {
            return;
        }
        let start = self
            .timing
            .borrow()
            .as_ref()
            .and_then(|t| t.lines().get(index).and_then(|l| l.start));
        if let Some(start) = start {
            let seconds = (start - 3000).max(0) as f64 / 1000.0;
            self.env.command(move |p| p.seek(seconds));
        }
    }

    fn refresh_timing(&self) {
        let timing = self.timing.borrow();
        let Some(timing) = timing.as_ref() else {
            return;
        };
        for (index, row) in self.rows.borrow().iter().enumerate() {
            let Some(line) = timing.lines().get(index) else {
                continue;
            };
            row.time
                .set_text(&line.start.map(stamp).unwrap_or_else(|| "Not timed".into()));
            row.time.set_visible(true);
            set_css(&row.line, "lyric-marked", timing.next() == Some(index));
        }
        self.shift_label.set_text(&shift_text(timing.shift()));
        self.progress_label
            .set_text(&if timing.is_timed() && !timing.is_complete() {
                format!("{} of {} timed", timing.timed_count(), timing.lines().len())
            } else {
                String::new()
            });
        let playing = self.shows_playing_song();
        self.timing_note.set_text(if playing {
            "Click a line to time it, right-click to change its words"
        } else {
            "This song has ended. Save, or play it again to keep timing."
        });
        let saving = self.is_saving.get();
        for b in &self.nudges {
            b.set_sensitive(timing.is_timed() && !saving);
        }
        self.now_button.set_label(if timing.next().is_none() {
            "Every Line Timed"
        } else {
            "Line Starts Now"
        });
        self.now_button
            .set_sensitive(timing.next().is_some() && playing && !saving);
        self.undo_button.set_sensitive(timing.can_undo() && !saving);
        self.save_button.set_sensitive(timing.can_save() && !saving);
        self.cancel_button.set_sensitive(!saving);
        self.save_button.set_label(if saving { "Saving…" } else { "Save" });
    }

    fn follow_timing(self: &Rc<Self>) {
        if self.rows.borrow().is_empty() {
            return;
        }
        let playing = self.shows_playing_song();
        if self.timing_showed_playing.get() != Some(playing) {
            self.timing_showed_playing.set(Some(playing));
            self.refresh_timing();
        }
        let (found, next) = {
            let timing = self.timing.borrow();
            let Some(timing) = timing.as_ref() else {
                return;
            };
            let now = (self.env.playback.with(|s| s.elapsed) * 1000.0) as i64;
            (
                if playing {
                    LyricsTiming::current(now, timing.lines())
                } else {
                    None
                },
                timing.next(),
            )
        };
        if found == self.active.get() {
            return;
        }
        self.active.set(found);
        self.light(found);
        // With a line marked, the view stays on it; with none, it follows the music.
        if let Some(found) = found
            && next.is_none()
            && !self.held()
        {
            self.scroll(found);
        }
    }

    fn save(self: &Rc<Self>) {
        let (Some(timing), Some(lyrics), Some(id)) = (
            self.timing.borrow().clone(),
            self.lyrics.borrow().clone(),
            self.timing_song_id.borrow().clone(),
        ) else {
            return;
        };
        if self.is_saving.get() {
            return;
        }
        self.is_saving.set(true);
        self.refresh_timing();
        let app = self.env.app.clone();
        let weak = self.weak();
        self.env.load(
            async move { app.lyrics.save_timed(&app, &timing, &lyrics, &id).await },
            move |result| {
                let Some(pane) = weak.upgrade() else { return };
                pane.is_saving.set(false);
                match result {
                    Ok(saved) => pane.end_timing(Some(saved)),
                    Err(error) => {
                        pane.timing_error.set_text(&error);
                        pane.timing_error.set_visible(true);
                        pane.refresh_timing();
                    }
                }
            },
        );
    }

    /// Back to reading: the lyrics as saved, or the song playing now when it moved on.
    fn end_timing(self: &Rc<Self>, saved: Option<StructuredLyrics>) {
        let id = self.timing_song_id.borrow_mut().take();
        *self.timing.borrow_mut() = None;
        self.timing_bar.set_visible(false);
        self.menu.set_visible(true);
        clear(&self.lines);
        self.rows.borrow_mut().clear();
        self.active.set(None);
        let current = self.current_song().map(|s| s.id);
        *self.song_id.borrow_mut() = current.clone();
        let showing = if id == current {
            saved.or_else(|| self.lyrics.borrow().clone())
        } else {
            None
        };
        self.load(showing);
    }
}
