use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::json;

use crate::config::MODEL_URL;
use crate::index::Index;
use crate::library::{self, Snapshot, Songs, Track};
use crate::lyrics::index::{LyricIndex, Packer};
use crate::lyrics::{self, SongLyrics, beside};
use crate::service::Service;
use crate::spectrograms::unpacked;
use crate::store::Job;
use crate::times::now;
use crate::worker::{self, Kept, Outcome};

/// Each holds about 280 MB while it runs the network, and compose.yaml allows the server 6 GB.
const MOST_BEAT_THREADS: usize = 12;
const BATCH: usize = 200;
const DOCUMENTS: usize = 500;
const PRINTS: usize = 100;
/// New vectors join the index this often, so the server is useful long before the first pass over a
/// big library ends.
const REFRESH_EVERY: Duration = Duration::from_secs(120);

type Done<T = ()> = Result<T, String>;

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Service {
    pub fn run_forever(&self) {
        while let Err(why) = self.have_model() {
            eprintln!("music-server: no model yet, trying again in a minute: {why}");
            std::thread::sleep(Duration::from_secs(60));
        }
        loop {
            if let Err(why) = self.pass() {
                eprintln!("music-server: the analysis pass failed: {why}");
            }
            self.wake
                .wait(Duration::from_secs_f64(self.config.resync_hours * 3600.0));
        }
    }

    pub fn pass(&self) -> Done {
        self.sync()?;
        self.analyse_pending()?;
        self.find_same_recordings()?;
        self.find_end_beats()
    }

    fn have_model(&self) -> Done {
        let model = self.config.model();
        if model.exists() {
            return Ok(());
        }
        eprintln!("music-server: downloading {MODEL_URL}");
        let partial = model.with_extension("part");
        let mut answer = ureq::get(MODEL_URL).call().map_err(text)?;
        let mut file = std::fs::File::create(&partial).map_err(text)?;
        std::io::copy(&mut answer.body_mut().as_reader(), &mut file).map_err(text)?;
        std::fs::rename(&partial, &model).map_err(text)
    }

    pub fn sync(&self) -> Done {
        let (tracks, in_tags) = {
            let snapshot = Snapshot::of(&self.config.library_db)?;
            let tracks = library::read(&snapshot.connection, &self.config).map_err(text)?;
            (tracks, lyrics::in_tags(&snapshot.connection).map_err(text)?)
        };
        let done = self.store.sync(&tracks).map_err(text)?;
        *self.last_sync.lock().unwrap_or_else(|p| p.into_inner()) = Some(now());
        eprintln!(
            "music-server: library: {} tracks ({} new, {} changed, {} gone)",
            tracks.len(),
            done.added,
            done.changed,
            done.removed
        );
        if done.removed + done.changed > 0 {
            self.refresh_index()?;
        }
        let songs = Arc::new(Songs::new(tracks));
        *self.songs.write().unwrap_or_else(|p| p.into_inner()) = songs.clone();
        self.read_lyrics(songs.tracks(), in_tags)
    }

    /// The files beside the songs take minutes the first time, so the lyrics in tags are searched
    /// meanwhile.
    fn read_lyrics(&self, tracks: &[Track], in_tags: Vec<SongLyrics>) -> Done {
        let set = |index: LyricIndex| {
            *self.lyrics.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(index);
        };
        let mut packer = Packer::default();
        if self.lyrics().len() == 0 {
            let mut index = LyricIndex::default();
            in_tags.iter().cloned().for_each(|song| index.add(song, &mut packer));
            set(index);
        }
        let mut index = LyricIndex::default();
        let kept = self.config.lyric_files();
        beside::each_song(tracks, in_tags, &kept, |song| index.add(song, &mut packer)).map_err(text)?;
        eprintln!("music-server: lyrics: {} tracks", index.len());
        set(index);
        Ok(())
    }

    fn refresh_index(&self) -> Done {
        let index = Index::new(self.store.index_rows().map_err(text)?);
        *self.index.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(index);
        Ok(())
    }

    fn analyse_pending(&self) -> Done {
        let jobs = self.store.pending().map_err(text)?;
        if jobs.is_empty() {
            return Ok(());
        }
        eprintln!(
            "music-server: analysing {} tracks on {} threads",
            jobs.len(),
            self.config.workers
        );
        self.analysing.store(true, Ordering::Relaxed);
        let done = self.analyse(jobs);
        self.analysing.store(false, Ordering::Relaxed);
        self.refresh_index()?;
        eprintln!("music-server: analysis pass finished: {} tracks", done?);
        Ok(())
    }

    fn analyse(&self, jobs: Vec<Job>) -> Done<usize> {
        let total = jobs.len();
        let left = self.run_worker(jobs, self.config.workers)?;
        if !left.is_empty() {
            eprintln!(
                "music-server: the analyser stopped; trying {} tracks one at a time",
                left.len()
            );
        }
        for job in left {
            let id = job.id.clone();
            if !self.run_worker(vec![job], 1)?.is_empty() {
                self.store.save_error(&id, "crashed the analyser").map_err(text)?;
                eprintln!("music-server: {id}: crashed the analyser");
            }
        }
        Ok(total)
    }

    fn run_worker(&self, jobs: Vec<Job>, threads: usize) -> Done<Vec<Job>> {
        let model = self.config.model().display().to_string();
        let mut saved: HashSet<String> = HashSet::new();
        let mut refreshed = Instant::now();
        let lines = jobs.iter().map(worker::job_line);
        let ran = worker::each_line(&self.config, &["serve", &model, &threads.to_string()], lines, |line| {
            match worker::outcome(line)? {
                Outcome::Found(id, found) => {
                    self.store.save(&id, &found).map_err(text)?;
                    saved.insert(id);
                }
                Outcome::Failed(id, why) => {
                    eprintln!("music-server: {id}: {why}");
                    self.store.save_error(&id, &why).map_err(text)?;
                    saved.insert(id);
                }
                Outcome::Remark(why) => eprintln!("music-server: the analyser: {why}"),
            }
            if refreshed.elapsed() > REFRESH_EVERY {
                refreshed = Instant::now();
                self.refresh_index()?;
                eprintln!("music-server: analysed {} of {}", saved.len(), jobs.len());
            }
            Ok(())
        });
        if let Err(why) = ran {
            eprintln!("music-server: {why}");
        }
        Ok(jobs.into_iter().filter(|job| !saved.contains(&job.id)).collect())
    }

    pub fn find_same_recordings(&self) -> Done {
        #[derive(Deserialize)]
        struct Groups {
            groups: Vec<Vec<String>>,
        }
        let first = self.store.prints_after("", PRINTS).map_err(text)?;
        if first.is_empty() {
            return Ok(());
        }
        let mut failed = None;
        let batches = std::iter::successors(Some(first), |batch| {
            let (last, ..) = batch.last()?;
            self.store.prints_after(last, PRINTS).map_err(|e| failed = Some(e)).ok()
        });
        let lines = batches
            .take_while(|batch| !batch.is_empty())
            .flatten()
            .map(|(id, seconds, print)| {
                json!({"id": id, "seconds": seconds, "fingerprint": STANDARD.encode(print)}).to_string()
            });
        let began = Instant::now();
        let mut output = String::new();
        worker::each_line(&self.config, &["duplicates"], lines, |line| {
            output.push_str(line);
            Ok(())
        })?;
        if let Some(error) = failed {
            return Err(text(error));
        }
        let Groups { groups } = serde_json::from_str(&output).map_err(text)?;
        self.store.set_same_recordings(&groups).map_err(text)?;
        eprintln!(
            "music-server: {} recordings with more than one copy ({} tracks) in {:.0} s",
            groups.len(),
            groups.iter().map(Vec::len).sum::<usize>(),
            began.elapsed().as_secs_f64()
        );
        Ok(())
    }

    fn find_end_beats(&self) -> Done {
        let network = &self.config.beat_network;
        if !network.exists() {
            eprintln!(
                "music-server: no beat network at {}: fades use the beats of the whole track",
                network.display()
            );
            return Ok(());
        }
        let threads = self.config.workers.min(MOST_BEAT_THREADS).to_string();
        let arguments = ["end-beats", &network.display().to_string(), &threads];
        let mut done = 0;
        while !self.wake.is_asked() {
            let tracks = self.store.end_beats_missing(BATCH).map_err(text)?;
            if tracks.is_empty() {
                break;
            }
            let found = worker::asked(&self.config, &arguments, "endBeats", &tracks)?;
            self.store.set_end_beats(&found).map_err(text)?;
            done += found.len();
            eprintln!("music-server: beats at the ends of {done} tracks");
        }
        Ok(())
    }

    pub fn fill_in(&self) -> Done {
        let voices = self.voices_from_documents()?;
        if voices > 0 {
            eprintln!("music-server: voices taken from {voices} stored analyses");
        }
        let prints = self.prints_from_documents()?;
        if prints > 0 {
            eprintln!("music-server: fingerprints taken from {prints} stored analyses");
            self.find_same_recordings()?;
        }
        let checked = self.check_bandwidth()?;
        if checked > 0 {
            eprintln!("music-server: spectrum checked for {checked} tracks analysed before the check");
        }
        Ok(())
    }

    fn voices_from_documents(&self) -> Done<usize> {
        const NO_DETECTION: i64 = -1;
        let mut done = 0;
        loop {
            let documents = self.store.voices_missing(DOCUMENTS).map_err(text)?;
            if documents.is_empty() {
                return Ok(done);
            }
            let mut rows = Vec::with_capacity(documents.len());
            for (id, packed) in documents {
                let (voice, instrumental) = Kept::read(&unpacked(&packed).map_err(text)?)?.voice();
                rows.push((id, voice, instrumental.unwrap_or(NO_DETECTION)));
            }
            self.store.set_voices(&rows).map_err(text)?;
            done += rows.len();
        }
    }

    fn prints_from_documents(&self) -> Done<usize> {
        let mut done = 0;
        loop {
            let documents = self.store.prints_missing(DOCUMENTS).map_err(text)?;
            if documents.is_empty() {
                return Ok(done);
            }
            let mut rows = Vec::with_capacity(documents.len());
            for (id, packed) in documents {
                rows.push((id, Kept::read(&unpacked(&packed).map_err(text)?)?.print()));
            }
            self.store.set_prints(&rows).map_err(text)?;
            done += rows.len();
        }
    }

    fn check_bandwidth(&self) -> Done<usize> {
        let threads = self.config.workers.to_string();
        let mut done = 0;
        loop {
            let tracks = self.store.bandwidth_missing(BATCH).map_err(text)?;
            if tracks.is_empty() {
                return Ok(done);
            }
            let checked = worker::asked(&self.config, &["bandwidth", &threads], "bandwidth", &tracks)?;
            self.store.set_bandwidth(&checked).map_err(text)?;
            done += checked.len();
        }
    }
}
