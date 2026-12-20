//! The lyrics pane's romanization and translation, under each line.

use super::*;

impl LyricsPane {
    pub(super) fn language(lyrics: &StructuredLyrics) -> Option<String> {
        let text: Vec<String> = lyrics.lines().iter().map(|l| l.value.clone()).collect();
        lyrics::language::detect(&text, lyrics.lang.as_deref())
    }

    pub(super) fn apply_romanization(self: &Rc<Self>) {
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

    pub(super) fn hide_translation(&self) {
        for row in self.rows.borrow().iter() {
            row.translated.set_visible(false);
            row.note.set_visible(false);
        }
        self.translation_note.set_visible(false);
    }

    /// Each line's English beneath it, from the sonic service, kept once made. Only lyrics
    /// not in English, and only the lines that need it. A whole-song translation made on
    /// the server replaces any other kept here.
    pub(super) fn apply_translation(self: &Rc<Self>) {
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
}
