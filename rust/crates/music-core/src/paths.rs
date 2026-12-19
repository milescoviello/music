//! Where everything on disk lives. Port of `App/Core/Paths.swift`.
//!
//! Application Support, not Caches: iOS purges Caches under storage pressure while the
//! app is not running, which would silently delete downloaded music. Not Documents
//! either -- that is included in iCloud backups, and a lossless library has no business
//! in someone's iCloud quota. On Linux the data dir is
//! `~/.local/share/com.milescoviello.Music` and the caches `~/.cache/com.milescoviello.Music`.

use std::path::{Path, PathBuf};

/// The app's own folders, resolved from the environment the way Foundation resolves them.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub media: PathBuf,
    pub incoming: PathBuf,
    pub artwork: PathBuf,
    pub outbox: PathBuf,
    pub lyrics: PathBuf,
    /// Downloads' analyses, apart from the copies in Caches.
    pub analyses: PathBuf,
    pub metadata: PathBuf,
    pub caches: PathBuf,
    pub stream_cache: PathBuf,
    pub track_shapes: PathBuf,
    pub seekbar_levels: PathBuf,
    pub lyric_translations: PathBuf,
    pub cached_lyrics: PathBuf,
    pub covers: PathBuf,
    pub catalog: PathBuf,
    pub queue: PathBuf,
}

impl Paths {
    /// `directory` overrides the data root (tests use a temp dir); `cache_directory`
    /// overrides the caches root.
    pub fn new(directory: Option<PathBuf>, cache_directory: Option<PathBuf>) -> Self {
        let folder = "com.milescoviello.Music";
        let root = directory.unwrap_or_else(|| {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(".local/share"))
                .join(folder)
        });
        let caches = cache_directory.unwrap_or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home().join(".cache"))
                .join(folder)
        });
        Self {
            media: root.join("Media"),
            incoming: root.join("Media/incoming"),
            artwork: root.join("Artwork"),
            outbox: root.join("Outbox"),
            lyrics: root.join("Lyrics"),
            analyses: root.join("Analyses"),
            metadata: root.join("Metadata"),
            stream_cache: caches.join("Streams"),
            track_shapes: caches.join("Shapes"),
            seekbar_levels: caches.join("Levels"),
            lyric_translations: caches.join("Translations"),
            cached_lyrics: caches.join("Lyrics"),
            covers: caches.join("Covers"),
            catalog: root.join("catalog.json"),
            queue: root.join("queue.json"),
            root,
            caches,
        }
    }

    /// Creates every directory (the backup-exclusion mark is the platform's business).
    pub fn bootstrap(&self) -> std::io::Result<()> {
        for directory in [
            &self.root,
            &self.media,
            &self.incoming,
            &self.artwork,
            &self.outbox,
            &self.lyrics,
            &self.metadata,
            &self.stream_cache,
            &self.track_shapes,
            &self.seekbar_levels,
            &self.lyric_translations,
            &self.covers,
            &self.cached_lyrics,
        ] {
            std::fs::create_dir_all(directory)?;
        }
        self.remove_abandoned_writes(&self.root, 86_400);
        Ok(())
    }

    /// Linux's Foundation writes a file "atomically" through a hidden `.dat.nosync…` file
    /// beside it, and one cut off half-way stays there: the desktop's data folder had
    /// fourteen, a few weeks old. Any older than a day go; a younger one may be a write
    /// still under way in another copy of the app.
    pub fn remove_abandoned_writes(&self, directory: &Path, age_seconds: i64) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with(".dat.nosync") {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            if let Some(modified) = modified
                && now - modified > age_seconds
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    pub fn media_file(&self, song_id: &str, suffix: &str) -> PathBuf {
        self.media.join(format!("{song_id}.{suffix}"))
    }

    pub fn part_file(&self, song_id: &str, suffix: &str) -> PathBuf {
        self.incoming.join(format!("{song_id}.{suffix}.part"))
    }

    pub fn lyrics_file(&self, song_id: &str) -> PathBuf {
        self.lyrics.join(format!("{song_id}.json"))
    }

    /// What else a download keeps beside its lyrics (`DownloadExtras`), so they work
    /// offline as they do online.
    pub const KEPT_LYRICS: [&'static str; 5] = [
        "words.json",
        "translation.json",
        "readings.json",
        "no-lyrics",
        "no-translation",
    ];

    pub fn kept_lyrics_file(&self, kind: &str, song_id: &str) -> PathBuf {
        self.lyrics.join(format!("{song_id}.{kind}"))
    }

    /// Every file kept for a downloaded song's lyrics, for when the download goes.
    pub fn kept_lyrics_files(&self, song_id: &str) -> Vec<PathBuf> {
        let mut files = vec![self.lyrics_file(song_id)];
        files.extend(
            Self::KEPT_LYRICS
                .iter()
                .map(|kind| self.kept_lyrics_file(kind, song_id)),
        );
        files
    }

    /// Room for something the user explicitly asked for: the free blocks an unprivileged
    /// user may fill, times the block size. (iOS's important-usage figure is the
    /// platform side's to compute; on Linux this is the same question asked of the file
    /// system directly.)
    pub fn available_bytes(&self) -> i64 {
        free_bytes(self.root.as_path())
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `statvfs`: free blocks available to us times the fragment size, through libc's own
/// struct for each platform (Apple's block counts are 32-bit; guessing offsets was wrong).
fn free_bytes(path: &Path) -> i64 {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return 0;
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) } != 0 {
        return 0;
    }
    (stat.f_frsize as i64).saturating_mul(stat.f_bavail as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_directory_is_created_and_named_as_swift_named_it() {
        let temp = std::env::temp_dir().join(format!("music-paths-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp);
        let paths = Paths::new(Some(temp.join("data")), Some(temp.join("cache")));
        paths.bootstrap().unwrap();
        assert!(paths.root.join("Media/incoming").is_dir());
        assert!(paths.caches.join("Streams").is_dir());
        assert!(paths.caches.join("Lyrics").is_dir());
        assert!(paths.catalog.starts_with(&temp));
        std::fs::write(paths.root.join(".dat.nosyncOLD"), b"x").unwrap();
        // Older than a day: gone.
        std::fs::write(paths.root.join(".dat.nosyncNEW"), b"x").unwrap();
        paths.remove_abandoned_writes(&paths.root, -1);
        assert!(!paths.root.join(".dat.nosyncNEW").exists());
        std::fs::remove_dir_all(&temp).ok();
    }

    #[test]
    fn media_and_lyrics_files_are_named_as_swift_named_them() {
        let paths = Paths::new(Some(PathBuf::from("/tmp/x")), Some(PathBuf::from("/tmp/y")));
        assert_eq!(paths.media_file("s1", "flac"), PathBuf::from("/tmp/x/Media/s1.flac"));
        assert_eq!(
            paths.part_file("s1", "flac"),
            PathBuf::from("/tmp/x/Media/incoming/s1.flac.part")
        );
        assert_eq!(paths.lyrics_file("s1"), PathBuf::from("/tmp/x/Lyrics/s1.json"));
        let kept = paths.kept_lyrics_files("s1");
        assert_eq!(kept.len(), 6);
        assert!(kept[1].to_string_lossy().ends_with("s1.words.json"));
    }
}
