//! Timing a song's words by hand, in a dialog over the player (`music_core::word_timing`):
//! the line being sung, large, the word to time next lit; Space, or the big button, held
//! while each word is sung; Back a Word (Backspace) and Back a Line (Shift+Backspace) clear
//! from there and play from two seconds before; Undo (Ctrl+Z) takes back the last of those;
//! Save sends the words to the sonic service.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

use music_core::lyrics;
use music_core::models::{LyricLine, Song, StructuredLyrics};
use music_core::word_timing::WordTimingSession;
use music_engine::lyrics_service::LyricsService;

use crate::env::Env;

struct Timing {
    env: Env,
    song: Song,
    lyrics: StructuredLyrics,
    session: RefCell<WordTimingSession>,
    count: gtk::Label,
    before: gtk::Label,
    line: gtk::Label,
    after: gtk::Label,
    hold: gtk::Button,
    save: gtk::Button,
    undo: gtk::Button,
    note: gtk::Label,
}

pub fn present(env: &Env, song: &Song) {
    let sets = LyricsService::load(&env.app, &song.id).unwrap_or_default();
    let shown = lyrics::shown(&sets, lyrics::preferred_language().as_deref());
    let message = match &shown {
        None => Some("Open the song's lyrics first: there are none kept for it yet."),
        Some(found) if !found.synced => Some("Time its lines first, in the lyrics pane."),
        Some(_) => None,
    };
    if let Some(message) = message {
        crate::dialogs::sheet(
            "Time Words",
            &crate::page::status("text-x-generic-symbolic", "Can't time words", Some(message)),
            460,
            320,
        );
        return;
    }
    let shown = shown.expect("checked above");
    let offset = shown.offset.unwrap_or(0);
    let lines: Vec<LyricLine> = shown
        .lines()
        .iter()
        .map(|l| LyricLine {
            start: l.start.map(|s| (s - offset).max(0)),
            value: l.value.clone(),
        })
        .collect();
    let session = WordTimingSession::new(&lines);
    if session.total() == 0 {
        crate::dialogs::sheet(
            "Time Words",
            &crate::page::status(
                "text-x-generic-symbolic",
                "Can't time words",
                Some("No line has words to time."),
            ),
            460,
            320,
        );
        return;
    }

    let label = |classes: &[&str]| {
        let label = gtk::Label::new(None);
        label.set_wrap(true);
        label.set_justify(gtk::Justification::Center);
        for class in classes {
            label.add_css_class(class);
        }
        label
    };
    let timing = Rc::new(Timing {
        env: env.clone(),
        song: song.clone(),
        lyrics: shown.clone(),
        session: RefCell::new(session),
        count: label(&["dim-label", "numeric"]),
        before: label(&["dim-label"]),
        line: label(&["title-2"]),
        after: label(&["dim-label"]),
        hold: gtk::Button::with_label("Hold as the Word Starts (Space)"),
        save: gtk::Button::with_label("Save"),
        undo: gtk::Button::with_label("Undo"),
        note: label(&["warning"]),
    });
    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    for (edge, margin) in [(0, 18), (1, 18), (2, 24), (3, 24)] {
        match edge {
            0 => content.set_margin_top(margin),
            1 => content.set_margin_bottom(margin),
            2 => content.set_margin_start(margin),
            _ => content.set_margin_end(margin),
        }
    }
    let lines_box = gtk::Box::new(gtk::Orientation::Vertical, 10);
    lines_box.set_vexpand(true);
    lines_box.set_valign(gtk::Align::Center);
    for widget in [&timing.before, &timing.line, &timing.after] {
        lines_box.append(widget);
    }
    content.append(&timing.count);
    content.append(&lines_box);
    content.append(&timing.note);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_homogeneous(true);
    let back_line = gtk::Button::with_label("Back a Line");
    let back_word = gtk::Button::with_label("Back a Word");
    buttons.append(&timing.undo);
    buttons.append(&back_line);
    buttons.append(&back_word);
    buttons.append(&timing.save);
    timing.save.add_css_class("suggested-action");
    content.append(&buttons);

    timing.hold.set_size_request(-1, 96);
    timing.hold.add_css_class("pill");
    let gesture = gtk::GestureClick::new();
    let t = timing.clone();
    gesture.connect_pressed(move |_, _, _, _| t.press());
    let t = timing.clone();
    gesture.connect_released(move |_, _, _, _| t.release());
    timing.hold.add_controller(gesture);
    content.append(&timing.hold);

    let t = timing.clone();
    back_word.connect_clicked(move |_| t.back(false));
    let t = timing.clone();
    back_line.connect_clicked(move |_| t.back(true));
    let t = timing.clone();
    timing.undo.connect_clicked(move |_| t.undo());

    let keys = gtk::EventControllerKey::new();
    let t = timing.clone();
    keys.connect_key_pressed(move |_, key, _, modifiers| match key {
        gtk::gdk::Key::space => {
            t.press();
            glib::Propagation::Stop
        }
        gtk::gdk::Key::z if modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK) => {
            t.undo();
            glib::Propagation::Stop
        }
        gtk::gdk::Key::BackSpace => {
            t.back(modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK));
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    });
    let t = timing.clone();
    keys.connect_key_released(move |_, key, _, _| {
        if key == gtk::gdk::Key::space {
            t.release();
        }
    });
    content.add_controller(keys);
    content.set_focusable(true);

    let dialog = crate::dialogs::sheet(&format!("Time Words · {}", song.title), &content, 620, 520);
    let (t, d) = (timing.clone(), dialog.clone());
    timing.save.connect_clicked(move |_| t.save(&d));
    timing.refresh();
    content.grab_focus();
}

impl Timing {
    fn now(&self) -> i64 {
        (self.env.elapsed_now() * 1000.0).round() as i64
    }

    fn is_playing_it(&self) -> bool {
        self.env.playback.with(|s| s.current.as_ref().map(|c| c.id.clone())) == Some(self.song.id.clone())
    }

    fn press(&self) {
        if !self.is_playing_it() || self.session.borrow().is_holding() {
            return;
        }
        self.session.borrow_mut().press(self.now());
        self.refresh();
    }

    fn release(&self) {
        if !self.session.borrow().is_holding() {
            return;
        }
        self.session.borrow_mut().release(self.now());
        self.refresh();
    }

    fn back(&self, line: bool) {
        let from = if line {
            self.session.borrow_mut().back_line()
        } else {
            self.session.borrow_mut().back_word()
        };
        if let Some(from) = from.filter(|_| self.is_playing_it()) {
            let seconds = from as f64 / 1000.0;
            self.env.command(move |p| p.seek(seconds));
        }
        self.refresh();
    }

    fn undo(&self) {
        self.session.borrow_mut().undo();
        self.refresh();
    }

    fn save(&self, dialog: &libadwaita::Dialog) {
        let session = self.session.borrow().clone();
        let (app, id, lyrics) = (self.env.app.clone(), self.song.id.clone(), self.lyrics.clone());
        self.save.set_sensitive(false);
        let (note, button, dialog) = (self.note.clone(), self.save.clone(), dialog.clone());
        self.env.load(
            async move { music_engine::word_timing_save::save(&app, &id, &session, &lyrics).await },
            move |saved| match saved {
                Ok(()) => {
                    libadwaita::prelude::AdwDialogExt::close(&dialog);
                }
                Err(why) => {
                    note.set_text(&why);
                    button.set_sensitive(true);
                }
            },
        );
    }

    fn refresh(&self) {
        let session = self.session.borrow();
        let index = session
            .place()
            .map(|p| p.line)
            .unwrap_or(session.lines().len().saturating_sub(1));
        let lines = session.lines();
        self.count
            .set_text(&format!("{} of {} words", session.timed_count(), session.total()));
        self.before
            .set_text(index.checked_sub(1).map(|i| lines[i].text.as_str()).unwrap_or(""));
        self.after
            .set_text(lines.get(index + 1).map(|l| l.text.as_str()).unwrap_or(""));
        let markup: Vec<String> = lines[index]
            .words
            .iter()
            .enumerate()
            .map(|(position, word)| {
                let text = glib::markup_escape_text(&word.text);
                let is_next = session.place()
                    == Some(music_core::word_timing::Place {
                        line: index,
                        word: position,
                    });
                if is_next {
                    format!("<u><span foreground=\"#a98bff\">{text}</span></u>")
                } else if word.end.is_some() {
                    text.to_string()
                } else {
                    format!("<span alpha=\"40%\">{text}</span>")
                }
            })
            .collect();
        self.line.set_markup(&markup.join(" "));
        self.hold.set_label(if session.is_complete() {
            "Every Word Timed"
        } else if session.is_holding() {
            "Let Go as the Word Ends"
        } else {
            "Hold as the Word Starts (Space)"
        });
        self.hold.set_sensitive(self.is_playing_it() && !session.is_complete());
        self.save.set_sensitive(session.can_save());
        self.undo.set_sensitive(session.can_undo());
        if !self.is_playing_it() && self.note.text().is_empty() {
            self.note.set_text("Play this song to time its words.");
        }
    }
}
