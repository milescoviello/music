use std::sync::Arc;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::AudioFile;
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, FrameId, Id3v2Tag, Id3v2Version, UnsynchronizedTextFrame};
use lofty::mpeg::MpegFile;
use lofty::tag::{Accessor, TagExt};
use serde_json::json;

use super::super::checksum::of_audio;
use super::*;
use crate::fetch::Failed;

const TIMED: &str = "[00:01.00]First light\n[00:04.50]Over the harbor\n[00:09.00]";
const FIXED: &str = "[00:01.50]First light\n[00:05.00]Over the harbor\n[00:09.50]";
const PLAIN: &str = "First light\nOver the harbor";

struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Folder {
        Folder(tempfile::tempdir().unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.0.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn flac(&self, comments: &[(&str, &str)], audio: &[u8]) -> PathBuf {
        let mut body = 4u32.to_le_bytes().to_vec();
        body.extend(b"test");
        body.extend((comments.len() as u32).to_le_bytes());
        for (name, value) in comments {
            let entry = format!("{name}={value}");
            body.extend((entry.len() as u32).to_le_bytes());
            body.extend(entry.as_bytes());
        }
        let mut bytes = b"fLaC\x00\x00\x00\x22\x10\x00\x10\x00\x00\x00\x00\x00\x00\x00".to_vec();
        bytes.extend(((44100u64 << 44) | (1 << 41) | (15 << 36) | 44100).to_be_bytes());
        bytes.extend([0; 16]);
        bytes.push(0x84);
        bytes.extend(&(body.len() as u32).to_be_bytes()[1..]);
        bytes.extend(body);
        bytes.extend(audio);
        let path = self.file("song.flac");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn mp3(&self, lyrics: &str) -> PathBuf {
        let path = self.file("song.mp3");
        std::fs::write(&path, [&b"\xff\xfb\x90\x64"[..], &[0; 413]].concat().repeat(8)).unwrap();
        let mut tag = Id3v2Tag::new();
        tag.set_title("Glass Harbor".into());
        for (description, text) in [("", lyrics), ("other", "Pale orchid")] {
            tag.insert(Frame::UnsynchronizedText(UnsynchronizedTextFrame::new(
                lofty::TextEncoding::UTF16,
                *b"eng",
                description.into(),
                text.into(),
            )));
        }
        tag.save_to_path(&path, WriteOptions::new().use_id3v23(true)).unwrap();
        path
    }
}

fn comments(path: &Path) -> Vec<(String, String)> {
    let mut file = std::fs::File::open(path).unwrap();
    let song = FlacFile::read_from(&mut file, ParseOptions::new()).unwrap();
    let comments = song.vorbis_comments().unwrap();
    comments
        .items()
        .map(|(name, value)| (name.into(), value.into()))
        .collect()
}

fn fixed(original: &str, was_timed: bool) -> Fixed {
    let starts = [(1500, "First light"), (5000, "Over the harbor"), (9500, "")];
    Fixed {
        id: "a".into(),
        original: original.lines().map(String::from).collect(),
        was_timed,
        lines: starts
            .map(|(start, words)| Line {
                start: Some(start),
                words: words.into(),
            })
            .into(),
        sign_in: SignIn {
            u: "test-user".into(),
            t: "t".into(),
            s: "s".into(),
        },
    }
}

fn save(path: &Path, original: &str, was_timed: bool) -> Result<Vec<String>, Refused> {
    write(path, &fixed(original, was_timed), &|path| {
        of_audio(path, Path::new("/nowhere"))
    })
}

#[test]
fn lyrics_are_written_to_the_hundredth_of_a_second() {
    let line = |start: Option<i64>, words: &str| Line {
        start,
        words: words.into(),
    };
    let lines = [
        line(Some(0), "a"),
        line(Some(61_234), "two\nlines  here"),
        line(Some(3_725_000), ""),
    ];
    assert_eq!(lrc(&lines), "[00:00.00]a\n[01:01.23]two lines here\n[62:05.00]");
    assert_eq!(lrc(&[line(None, "First light"), line(None, "b")]), "First light\nb");
}

#[test]
fn a_request_is_checked() {
    let body = |change: Value| {
        let mut body = json!({"id": "abc", "original": ["First light"], "synced": false,
            "lines": [{"start": 0, "value": "First light"}], "auth": {"u": "test-user", "t": "x", "s": "y"}});
        for (name, value) in change.as_object().unwrap() {
            body[name] = value.clone();
        }
        Fixed::read(&body)
    };
    let good = body(json!({})).unwrap();
    assert_eq!((good.id.as_str(), good.is_timed()), ("abc", true));
    let words = body(json!({"lines": [{"value": "First light"}, {"start": null, "value": "b"}]})).unwrap();
    assert!(!words.is_timed());
    for (change, status) in [
        (json!({"id": ""}), 400),
        (json!({"id": "x".repeat(65)}), 400),
        (json!({"original": "First light"}), 400),
        (json!({"synced": 1}), 400),
        (json!({"lines": []}), 400),
        (
            json!({"lines": [{"start": 2000, "value": "b"}, {"start": 1000, "value": "a"}]}),
            400,
        ),
        (json!({"lines": [{"start": 0, "value": "a"}, {"value": "b"}]}), 400),
        (json!({"lines": [{"start": -1, "value": "a"}]}), 400),
        (json!({"lines": [{"start": 1.5, "value": "a"}]}), 400),
        (json!({"lines": [{"start": true, "value": "a"}]}), 400),
        (json!({"auth": {"u": "test-user"}}), 401),
    ] {
        assert_eq!(
            body(change.clone()).err().map(|refused| refused.status),
            Some(status),
            "{change}"
        );
    }
}

#[test]
fn only_an_admin_may_change_files() {
    let asked = |answer: Result<Value, Failed>| {
        let fetch: Fetch = Arc::new(move |url| {
            assert!(
                url.starts_with("http://library/rest/getUser.view?u=test-user&t=t&s=s&"),
                "{url}"
            );
            answer.clone()
        });
        only_an_admin("http://library/", &fixed("", false).sign_in, &fetch)
            .err()
            .map(|refused| refused.status)
    };
    let user = |admin: bool| json!({"subsonic-response": {"status": "ok", "user": {"adminRole": admin}}});
    assert_eq!(asked(Ok(user(true))), None);
    assert_eq!(asked(Ok(user(false))), Some(403));
    assert_eq!(asked(Ok(json!({"subsonic-response": {"status": "failed"}}))), Some(401));
    let unanswered = Failed {
        status: None,
        message: "no route".into(),
    };
    assert_eq!(asked(Err(unanswered)), Some(502));
}

#[test]
fn a_flacs_lyrics_change_in_their_place_and_its_audio_does_not() {
    let folder = Folder::new();
    let audio: Vec<u8> = (0..=255).cycle().take(1024).collect();
    let path = folder.flac(
        &[("TITLE", "Glass Harbor"), ("Lyrics", TIMED), ("ARTIST", "The Lanterns")],
        &audio,
    );
    assert_eq!(save(&path, PLAIN, true).unwrap(), ["LYRICS"]);
    let expected = [("TITLE", "Glass Harbor"), ("Lyrics", FIXED), ("ARTIST", "The Lanterns")];
    assert_eq!(
        comments(&path),
        expected.map(|(name, value)| (name.to_string(), value.to_string()))
    );
    assert!(std::fs::read(&path).unwrap().ends_with(&audio));
    assert_eq!(folder.names(), ["song.flac"]);
}

#[test]
fn only_the_lyrics_on_screen_are_changed() {
    let folder = Folder::new();
    let tags = [
        ("LYRICS", TIMED),
        ("UNSYNCEDLYRICS", PLAIN),
        ("LYRICS", "[00:01.00]Primera luz"),
        ("LYRICIST", PLAIN),
    ];
    let path = folder.flac(&tags, b"audio");
    assert_eq!(save(&path, PLAIN, false).unwrap(), ["UNSYNCEDLYRICS"]);
    let values: Vec<String> = comments(&path).into_iter().map(|(_, value)| value).collect();
    assert_eq!(values, [TIMED, FIXED, "[00:01.00]Primera luz", PLAIN]);
}

#[test]
fn words_that_changed_or_audio_that_would_are_refused() {
    let folder = Folder::new();
    let path = folder.flac(&[("LYRICS", PLAIN)], b"audio");
    let before = std::fs::read(&path).unwrap();
    assert_eq!(save(&path, "Something else", false).unwrap_err().status, 409);
    let changing = |path: &Path| Ok(path.display().to_string());
    assert_eq!(write(&path, &fixed(PLAIN, false), &changing).unwrap_err().status, 500);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(folder.names(), ["song.flac"]);
    assert_eq!(save(&folder.file("gone.flac"), PLAIN, false).unwrap_err().status, 404);
}

#[test]
fn an_mp3_keeps_its_id3_version_and_its_other_tags() {
    let folder = Folder::new();
    let path = folder.mp3(PLAIN);
    assert_eq!(save(&path, PLAIN, false).unwrap(), ["USLT:eng"]);
    let mut file = std::fs::File::open(&path).unwrap();
    let song = MpegFile::read_from(&mut file, ParseOptions::new()).unwrap();
    let tag = song.id3v2().unwrap();
    assert_eq!(tag.original_version(), Id3v2Version::V3);
    assert_eq!(tag.get_text(&FrameId::Valid("TIT2".into())), Some("Glass Harbor"));
    let texts: Vec<&str> = tag.unsync_text().map(|frame| frame.content.as_str()).collect();
    assert_eq!(texts.len(), 2);
    assert!(texts.contains(&"Pale orchid") && texts.contains(&FIXED), "{texts:?}");
}

#[test]
fn the_checksum_is_of_the_audio_alone() {
    let folder = Folder::new();
    let of = |path: &Path| of_audio(path, Path::new("/nowhere")).unwrap();
    let long = "a much longer set of words ".repeat(400);
    let audio: Vec<u8> = (0..200).collect();
    let first = of(&folder.flac(&[("LYRICS", "short")], &audio));
    assert_eq!(of(&folder.flac(&[("LYRICS", &long)], &audio)), first);
    assert_ne!(of(&folder.flac(&[("LYRICS", "short")], &audio[1..])), first);
    let first = of(&folder.mp3("short"));
    let path = folder.mp3(&long);
    assert_eq!(of(&path), first);
    let mut bytes = std::fs::read(&path).unwrap();
    let mut ended = [b"TAG".to_vec(), vec![b'x'; 125]].concat();
    bytes.append(&mut ended);
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(of(&path), first);
    let at = bytes.len() - 300;
    bytes[at] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    assert_ne!(of(&path), first);
}

#[test]
fn a_file_beside_the_song_comes_first_and_keeps_its_headers() {
    let folder = Folder::new();
    let path = folder.flac(&[("LYRICS", PLAIN)], b"audio");
    let before = std::fs::read(&path).unwrap();
    let beside = folder.file("song.lrc");
    let headers = "[ti:Glass Harbor]\n[ar:The Lanterns]\n";
    std::fs::write(&beside, format!("\u{feff}{headers}[offset:+300]\n{TIMED}\n")).unwrap();
    assert_eq!(save(&path, PLAIN, true).unwrap(), [".lrc beside the song"]);
    assert_eq!(std::fs::read_to_string(&beside).unwrap(), format!("{headers}{FIXED}\n"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(folder.names(), ["song.flac", "song.lrc"]);

    std::fs::write(&beside, "[00:01.00]Pale orchid").unwrap();
    assert_eq!(save(&path, PLAIN, true).unwrap_err().status, 409);
    std::fs::write(&beside, headers).unwrap();
    assert_eq!(save(&path, PLAIN, false).unwrap(), ["LYRICS"]);
    assert_eq!(std::fs::read_to_string(&beside).unwrap(), headers);
}

#[test]
fn a_folder_that_cannot_be_written_to_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let path = folder.flac(&[("LYRICS", PLAIN)], b"audio");
    let allow = |mode: u32| std::fs::set_permissions(folder.0.path(), std::fs::Permissions::from_mode(mode)).unwrap();
    allow(0o555);
    let is_root = std::fs::write(folder.file("x"), "").is_ok();
    let refused = save(&path, PLAIN, false);
    allow(0o755);
    if !is_root {
        assert_eq!(refused.unwrap_err().status, 403);
    }
}
