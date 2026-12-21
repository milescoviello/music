use super::*;

impl LyricsService {
    fn translation_file(app: &App, song_id: &str) -> PathBuf {
        app.paths.lyric_translations.join(format!("{song_id}.json"))
    }

    fn kept_translation_file(app: &App, song_id: &str) -> PathBuf {
        app.paths.lyrics.join(format!("{song_id}.translation.json"))
    }

    fn kept_of(entry: &TranslationEntry, lines: &[String]) -> KeptTranslation {
        let notes = entry
            .notes
            .clone()
            .filter(|n| n.len() == lines.len())
            .unwrap_or_else(|| vec![None; lines.len()]);
        KeptTranslation {
            translations: entry.translations.clone(),
            notes,
            engine: entry.engine.clone(),
        }
    }

    pub fn kept_translation(&self, app: &App, song_id: &str, lines: &[String]) -> Option<KeptTranslation> {
        let fits = |e: &TranslationEntry| e.source == lines && e.translations.len() == lines.len();
        let mut memory = self.translations.lock().unwrap();
        let found = memory.get(song_id).filter(|e| fits(e)).cloned().or_else(|| {
            [
                Self::translation_file(app, song_id),
                Self::kept_translation_file(app, song_id),
            ]
            .iter()
            .filter_map(read_json::<TranslationEntry>)
            .find(|e| fits(e))
        })?;
        memory.insert(song_id.to_string(), found.clone());
        Some(Self::kept_of(&found, lines))
    }

    pub fn kept_with_download(app: &App, song_id: &str, lines: &[String]) -> Option<KeptTranslation> {
        let entry: TranslationEntry = read_json(&Self::kept_translation_file(app, song_id))?;
        (entry.source == lines && entry.translations.len() == lines.len()).then(|| Self::kept_of(&entry, lines))
    }

    pub fn save_translation(
        &self,
        app: &App,
        translations: &[Option<String>],
        notes: Option<&[Option<String>]>,
        engine: Option<&str>,
        lines: &[String],
        song_id: &str,
        keep: bool,
    ) {
        if translations.len() != lines.len() || notes.is_some_and(|n| n.len() != lines.len()) {
            return;
        }
        let entry = TranslationEntry {
            source: lines.to_vec(),
            translations: translations.to_vec(),
            notes: notes.map(<[_]>::to_vec),
            engine: engine.map(str::to_string),
        };
        self.translations
            .lock()
            .unwrap()
            .insert(song_id.to_string(), entry.clone());
        let Ok(data) = serde_json::to_vec(&entry) else {
            return;
        };
        write_atomic(&Self::translation_file(app, song_id), &data);
        let kept = Self::kept_translation_file(app, song_id);
        if keep || kept.exists() {
            write_atomic(&kept, &data);
        }
    }

    pub async fn translate(
        app: &App,
        lines: &[String],
        language: &str,
        song_id: Option<&str>,
        timeout: Duration,
        made_only: bool,
    ) -> Result<Translation, SonicError> {
        #[derive(Serialize)]
        struct Body<'a> {
            lines: &'a [String],
            language: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            id: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            made_only: Option<bool>,
        }
        #[derive(Deserialize)]
        struct Answer {
            lines: Option<Vec<String>>,
            notes: Option<Vec<Option<String>>>,
            draft: Option<bool>,
            engine: Option<String>,
            error: Option<String>,
        }
        let body = Body {
            lines,
            language,
            id: song_id,
            made_only: made_only.then_some(true),
        };
        let (data, status) = sonic(app).post("v1/lyrics/translate", &body, timeout).await?;
        let answer: Option<Answer> = serde_json::from_slice(&data).ok();
        match status {
            200 => {
                let answer = answer.ok_or(SonicError::status(status))?;
                let english = answer
                    .lines
                    .filter(|l| l.len() == lines.len())
                    .ok_or(SonicError::status(status))?;
                let notes = answer
                    .notes
                    .filter(|n| n.len() == lines.len())
                    .unwrap_or_else(|| vec![None; lines.len()]);
                Ok(Translation::Done(Translated {
                    lines: english,
                    notes,
                    draft: answer.draft == Some(true),
                    engine: answer.engine,
                }))
            }
            202 => Ok(Translation::Translating),
            503 => Ok(Translation::Failed(
                answer
                    .and_then(|a| a.error)
                    .unwrap_or_else(|| "The translator isn't working.".into()),
            )),
            404 => Err(SonicError {
                kind: SonicErrorKind::NotFound,
            }),
            _ => Err(SonicError::status(status)),
        }
    }
}
