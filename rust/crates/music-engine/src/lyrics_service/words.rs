use super::*;

impl LyricsService {
    pub fn save_words(app: &App, lines: &[WordLine], song_id: &str, place: Place) {
        if let Ok(data) = serde_json::to_vec(lines) {
            write_atomic(&Self::kept_file(app, "words.json", song_id, place), &data);
        }
    }

    pub fn kept_words(app: &App, song_id: &str) -> Option<Vec<WordLine>> {
        [Place::Download, Place::Cache]
            .into_iter()
            .find_map(|p| read_json(&Self::kept_file(app, "words.json", song_id, p)))
    }

    pub async fn words(app: &App, song_id: &str) -> Result<Vec<WordLine>, SonicError> {
        #[derive(Deserialize)]
        struct WordList {
            lines: Vec<WordLine>,
        }
        let found = sonic(app)
            .get_if_present::<WordList>(&format!("v1/lyrics/{song_id}/words"), &[], Duration::from_secs(20))
            .await?;
        Ok(found.map(|w| w.lines).unwrap_or_default())
    }

    fn remember_words(cache: &mut WordCache, song_id: &str, lines: Vec<WordLine>) {
        cache.kept.insert(song_id.to_string(), lines);
        cache.failed_at.remove(song_id);
        cache.order.push(song_id.to_string());
        if cache.order.len() > 30 {
            let gone = cache.order.remove(0);
            cache.kept.remove(&gone);
        }
    }

    pub async fn cues(
        &self,
        app: &App,
        song_id: &str,
        lines: &[LyricLine],
        place: Option<Place>,
    ) -> HashMap<usize, Vec<WordCue>> {
        if !lines.iter().any(|l| l.start.is_some()) {
            return HashMap::new();
        }
        let wanted = {
            let mut cache = self.words.lock().unwrap();
            if !cache.kept.contains_key(song_id)
                && let Some(stored) = Self::kept_words(app, song_id)
            {
                Self::remember_words(&mut cache, song_id, stored);
            }
            !cache.kept.contains_key(song_id)
                && cache
                    .failed_at
                    .get(song_id)
                    .is_none_or(|at| at.elapsed() >= Duration::from_secs(120))
        };
        if wanted {
            #[derive(Deserialize)]
            struct WordList {
                lines: Vec<WordLine>,
            }
            let answer = sonic(app)
                .get_if_present::<WordList>(&format!("v1/lyrics/{song_id}/words"), &[], Duration::from_secs(20))
                .await;
            let mut cache = self.words.lock().unwrap();
            match answer {
                Ok(found) => {
                    let found = found.map(|w| w.lines).unwrap_or_default();
                    if let Some(place) = place {
                        Self::save_words(app, &found, song_id, place);
                    }
                    Self::remember_words(&mut cache, song_id, found);
                }
                Err(_) => {
                    cache.failed_at.insert(song_id.to_string(), Instant::now());
                }
            }
        }
        let cache = self.words.lock().unwrap();
        lyrics::word_timing::align(lines, cache.kept.get(song_id).map(Vec::as_slice).unwrap_or(&[]))
    }

    pub fn save_readings(app: &App, tokens: &[Vec<Token>], lines: &[String], song_id: &str, place: Place) {
        if tokens.len() != lines.len() {
            return;
        }
        if let Ok(data) = serde_json::to_vec(&Readings {
            source: lines.to_vec(),
            tokens: tokens.to_vec(),
        }) {
            write_atomic(&Self::kept_file(app, "readings.json", song_id, place), &data);
        }
    }

    pub fn kept_readings(app: &App, song_id: &str, lines: &[String]) -> Option<Vec<Vec<Token>>> {
        [Place::Download, Place::Cache].into_iter().find_map(|p| {
            let kept: Readings = read_json(&Self::kept_file(app, "readings.json", song_id, p))?;
            (kept.source == lines && kept.tokens.len() == lines.len()).then_some(kept.tokens)
        })
    }

    pub async fn readings(app: &App, lines: &[String]) -> Result<Vec<Vec<Token>>, SonicError> {
        #[derive(Serialize)]
        struct Body<'a> {
            lines: &'a [String],
        }
        #[derive(Deserialize)]
        struct Answer {
            lines: Vec<Vec<Token>>,
        }
        let (data, status) = sonic(app)
            .post("v1/lyrics/readings", &Body { lines }, Duration::from_secs(20))
            .await?;
        if status != 200 {
            return Err(if status == 404 {
                SonicError {
                    kind: SonicErrorKind::NotFound,
                }
            } else {
                SonicError::status(status)
            });
        }
        let answer: Answer = serde_json::from_slice(&data).map_err(|_| SonicError::status(status))?;
        if answer.lines.len() != lines.len() {
            return Err(SonicError::status(status));
        }
        Ok(answer.lines)
    }

    pub async fn romanize(
        app: &App,
        lines: &[String],
        language: Option<&str>,
        kept_id: &str,
        place: Place,
    ) -> Vec<Option<String>> {
        use lyrics::romanizer;
        if lyrics::language::reads_on_server(language) && lines.iter().any(|l| romanizer::needs_romanization(l)) {
            let mut tokens = Self::kept_readings(app, kept_id, lines);
            if tokens.is_none()
                && !app.is_server_silent()
                && let Ok(read) = Self::readings(app, lines).await
            {
                Self::save_readings(app, &read, lines, kept_id, place);
                tokens = Some(read);
            }
            if let Some(tokens) = tokens {
                return lines
                    .iter()
                    .zip(tokens.iter())
                    .map(|(line, t)| {
                        if romanizer::needs_romanization(line) {
                            romanizer::romanize_tokens(t, line)
                        } else {
                            None
                        }
                    })
                    .collect();
            }
        }
        romanizer::romanize(lines, language)
    }
}
