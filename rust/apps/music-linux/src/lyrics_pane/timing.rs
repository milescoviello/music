//! The lyrics pane's timing by hand: every line moved at once, lines timed as they are
//! sung, words changed, and the lyrics saved into the song's file.

use super::*;

impl LyricsPane {
    /// Where the lyrics' line and word timing came from, for the menu to say "timed by hand".
    pub(super) fn load_timing_sources(self: &Rc<Self>, id: &str, kept_id: &str) {
        *self.timing_sources.borrow_mut() = None;
        let (app, kept_id, id, weak) = (self.env.app.clone(), kept_id.to_string(), id.to_string(), self.weak());
        self.env.load(
            async move { music_engine::word_timing_save::sources(&app, &kept_id).await.ok() },
            move |sources| {
                let Some(pane) = weak.upgrade() else { return };
                if pane.loaded_id.borrow().as_deref() == Some(id.as_str()) {
                    *pane.timing_sources.borrow_mut() = sources;
                }
            },
        );
    }

    pub(super) fn build_timing_bar(self: &Rc<Self>) {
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

    pub(super) fn start_timing(self: &Rc<Self>) {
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

    pub(super) fn change(self: &Rc<Self>, edit: impl FnOnce(&mut LyricsTiming)) {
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

    pub(super) fn line_menu(self: &Rc<Self>, index: usize) -> Option<Vec<Vec<Item>>> {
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

    pub(super) fn shows_playing_song(&self) -> bool {
        self.timing.borrow().is_none() || *self.timing_song_id.borrow() == self.current_song().map(|s| s.id)
    }

    pub(super) fn mark_line(self: &Rc<Self>, index: usize) {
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

    pub(super) fn refresh_timing(&self) {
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

    pub(super) fn follow_timing(self: &Rc<Self>) {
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

    pub(super) fn save(self: &Rc<Self>) {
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
    pub(super) fn end_timing(self: &Rc<Self>, saved: Option<StructuredLyrics>) {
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
