//! A song's bytes over HTTP, downloaded straight through to a temporary file while the
//! demuxer reads it like a file.
//!
//! (Swift on Linux let FFmpeg open the URL, reading only as fast as it played, with
//! `reconnect` and `rw_timeout 15 s`; every seek and every jump past a cover was a new
//! request. Measured 12-07 over a remote link, 78 ms from the server: each new request 159 ms,
//! a stream's start 0.54 s, a seek ~1 s.)
//!
//! Here one request downloads the whole file as fast as the link allows -- ~6 MB/s on that
//! link, about fifty times faster than a FLAC plays -- into a temporary file, and reads are
//! served from it as the bytes arrive. So:
//! - a stream starts on its first bytes, with one request;
//! - the demuxer skipping a cover waits for bytes already on their way instead of a request;
//! - once the file is down, a seek anywhere is instant -- even in a transcode that refuses
//!   ranges;
//! - a far seek into a part not yet down starts the download again from there (one request),
//!   and the gap behind is filled in afterwards.
//!
//! A dropped connection resumes where it was, a few times, waiting up to four seconds between
//! tries. A refused, reset or timed-out connection, or a 5xx, is **unreachable**: worth
//! trying again, never worth skipping, since every other stream from that server would fail
//! the same way. A 404 or a 401 is this song's problem.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use symphonia::core::io::MediaSource;

/// Why a stream could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpFailure {
    /// The server did not answer, or answered with a 5xx: try again later.
    Unreachable(String),
    /// The server answered, and the answer was no (404, 401, ...), or the body made no sense.
    Refused(String),
    /// Let go on purpose.
    Cancelled,
}

impl std::fmt::Display for HttpFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpFailure::Unreachable(why) => write!(f, "the server did not answer: {why}"),
            HttpFailure::Refused(why) => write!(f, "the server refused: {why}"),
            HttpFailure::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for HttpFailure {}

/// The `io::Error` a failure travels in through the demuxer, and back out of it.
pub fn io_error(failure: HttpFailure) -> io::Error {
    let kind = match failure {
        HttpFailure::Unreachable(_) => io::ErrorKind::ConnectionAborted,
        HttpFailure::Refused(_) => io::ErrorKind::InvalidData,
        HttpFailure::Cancelled => io::ErrorKind::Interrupted,
    };
    io::Error::new(kind, failure)
}

/// The failure an `io::Error` carries, when it carries one of ours.
pub fn failure_of(error: &io::Error) -> Option<HttpFailure> {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<HttpFailure>())
        .cloned()
}

/// The pool every stream shares.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(15)))
            .max_idle_connections_per_host(4)
            .max_idle_age(Duration::from_secs(60))
            .user_agent("Music (Rust)")
            .build();
        ureq::Agent::new_with_config(config)
    })
}

/// `MUSIC_HTTP_DEBUG=1`: every request to stderr, with its timing.
fn debug() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MUSIC_HTTP_DEBUG").is_some())
}

/// Where partial downloads live while they play: `MUSIC_STREAM_DIR`, else on the phone the
/// app's own temporary directory, else the user cache.
fn partial_dir() -> PathBuf {
    partial_dir_from(
        cfg!(target_os = "ios"),
        std::env::var_os("MUSIC_STREAM_DIR"),
        std::env::var_os("XDG_CACHE_HOME"),
        std::env::var_os("HOME"),
        std::env::temp_dir(),
    )
}

/// On iOS `$HOME/.cache` is the top of the app's container, where iOS refuses to create
/// anything: every stream failed with "Operation not permitted". The app's temporary
/// directory (`$TMPDIR`) is its own to write.
fn partial_dir_from(
    ios: bool,
    explicit: Option<std::ffi::OsString>,
    xdg_cache: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    temp: PathBuf,
) -> PathBuf {
    if let Some(dir) = explicit {
        return PathBuf::from(dir);
    }
    if ios {
        return temp.join("streaming");
    }
    let base = xdg_cache
        .map(PathBuf::from)
        .or_else(|| home.map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or(temp);
    base.join("com.milescoviello.Music").join("streaming")
}

const RECONNECTS: u32 = 4;
const RECONNECT_DELAY_MAX: Duration = Duration::from_secs(4);
/// A read this far ahead of the download waits for it rather than starting a new request:
/// at the link's speed the bytes come sooner than a new request's answer would.
const WAIT_AHEAD: u64 = 2 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;

/// Byte ranges on disk, sorted and merged.
#[derive(Default, Debug)]
struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    fn add(&mut self, start: u64, end: u64) {
        if end <= start {
            return;
        }
        self.0.push((start, end));
        self.0.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(self.0.len());
        for &(s, e) in &self.0 {
            match merged.last_mut() {
                Some(last) if s <= last.1 => last.1 = last.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        self.0 = merged;
    }

    /// How many bytes from `at` are on disk without a break.
    fn run_from(&self, at: u64) -> u64 {
        self.0
            .iter()
            .find(|&&(s, e)| s <= at && at < e)
            .map(|&(_, e)| e - at)
            .unwrap_or(0)
    }

    /// The first byte not on disk at or after `from`, below `length`.
    fn first_gap(&self, from: u64, length: u64) -> Option<u64> {
        let mut at = from;
        for &(s, e) in &self.0 {
            if s > at {
                break;
            }
            if e > at {
                at = e;
            }
        }
        (at < length).then_some(at)
    }
}

struct State {
    length: Option<u64>,
    seekable: bool,
    content_type: Option<String>,
    have: Ranges,
    /// Where the download is writing now.
    cursor: u64,
    /// A read waiting at a byte the download is not heading for: start again from there.
    jump_to: Option<u64>,
    /// The download reached the end of what it was asked for.
    done: bool,
    failure: Option<HttpFailure>,
    /// The first answer came (or failed).
    answered: bool,
    /// When the current request was answered and where it started: its speed so far.
    request_answered: Option<(std::time::Instant, u64)>,
    /// How long a request took to be answered, for deciding whether to wait or jump.
    answer_latency: Duration,
}

impl State {
    /// Whether to start a new request at `target` rather than wait for the download.
    fn quicker_to_jump(&self, target: u64) -> bool {
        // Measured 12-07 over a 78 ms link: deciding by the download's speed so far jumped
        // too eagerly during a FLAC seek's search and made seeks slower; waiting for anything
        // within 2 MB ahead was better on both starts and seeks.
        !self.seekable || target < self.cursor || target - self.cursor > WAIT_AHEAD
    }
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.cancelled.load(Ordering::Relaxed)
    }
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// The caller's cancel: the whole track let go.
    cancelled: Arc<AtomicBool>,
    /// This source's own stop, set when it is dropped (the track may open the URL again).
    stop: AtomicBool,
    path: PathBuf,
    url: String,
    /// Bytes downloaded, for the log and tests.
    downloaded: AtomicU64,
}

/// One song's bytes: a download running ahead, and a reader behind it.
pub struct HttpSource {
    shared: Arc<Shared>,
    file: File,
    position: u64,
    /// The MIME type the server gave, for the demuxer's hint when the URL has no extension.
    pub content_type: Option<String>,
}

impl HttpSource {
    /// Starts the download and waits for the server's first answer, which says how long the
    /// file is and whether it can seek.
    pub fn open(url: &str, cancelled: Arc<AtomicBool>) -> Result<Self, HttpFailure> {
        let dir = partial_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| HttpFailure::Refused(format!("no room to stream into {}: {e}", dir.display())))?;
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let name = format!("{}-{}.part", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed));
        let path = dir.join(name);
        let writer = File::create(&path)
            .map_err(|e| HttpFailure::Refused(format!("cannot stream into {}: {e}", path.display())))?;
        let file = File::open(&path).map_err(|e| HttpFailure::Refused(e.to_string()))?;
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                length: None,
                seekable: false,
                content_type: None,
                have: Ranges::default(),
                cursor: 0,
                jump_to: None,
                done: false,
                failure: None,
                answered: false,
                request_answered: None,
                answer_latency: Duration::from_millis(150),
            }),
            changed: Condvar::new(),
            cancelled,
            stop: AtomicBool::new(false),
            path,
            url: url.to_string(),
            downloaded: AtomicU64::new(0),
        });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("stream download".into())
            .spawn(move || download(worker, writer))
            .map_err(|e| HttpFailure::Refused(e.to_string()))?;

        let mut state = shared.state.lock().unwrap();
        while !state.answered {
            state = shared.changed.wait(state).unwrap();
        }
        if let Some(failure) = state.failure.clone()
            && state.have.0.is_empty()
        {
            drop(state);
            return Err(failure);
        }
        let content_type = state.content_type.clone();
        drop(state);
        Ok(HttpSource {
            shared,
            file,
            position: 0,
            content_type,
        })
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.stopped()
    }

    /// Bytes downloaded so far.
    pub fn downloaded(&self) -> u64 {
        self.shared.downloaded.load(Ordering::Relaxed)
    }

    /// Whether every byte is on disk.
    pub fn is_complete(&self) -> bool {
        let state = self.shared.state.lock().unwrap();
        match state.length {
            Some(length) => state.have.run_from(0) >= length,
            None => state.done && state.failure.is_none(),
        }
    }
}

impl Drop for HttpSource {
    fn drop(&mut self) {
        // Stops the download, which removes the file when it ends.
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.changed.notify_all();
        let _ = std::fs::remove_file(&self.shared.path);
    }
}

/// A transport error, sorted: no answer is unreachable; anything else is a refusal.
fn classify(error: ureq::Error) -> HttpFailure {
    match error {
        ureq::Error::Io(e) => HttpFailure::Unreachable(e.to_string()),
        ureq::Error::Timeout(t) => HttpFailure::Unreachable(format!("timed out ({t})")),
        ureq::Error::HostNotFound => HttpFailure::Unreachable("host not found".into()),
        ureq::Error::ConnectionFailed => HttpFailure::Unreachable("connection failed".into()),
        ureq::Error::StatusCode(code) if code >= 500 => HttpFailure::Unreachable(format!("HTTP {code}")),
        other => HttpFailure::Refused(other.to_string()),
    }
}

/// The download thread: from the start to the end, jumping when a read waits far ahead,
/// then filling any gaps left behind.
fn download(shared: Arc<Shared>, mut writer: File) {
    use std::io::Write;
    let mut from = 0u64;
    let mut tries = 0u32;
    let mut delay = Duration::from_millis(250);
    let mut buffer = vec![0u8; CHUNK];
    'requests: loop {
        if shared.stopped() {
            break;
        }
        let started = std::time::Instant::now();
        let first = !shared.state.lock().unwrap().answered;
        let request = agent().get(&shared.url).header("Range", format!("bytes={from}-"));
        let response = match request.call().map_err(classify) {
            Ok(r) => r,
            Err(failure) => {
                if fail_or_retry(&shared, failure, &mut tries, &mut delay, first) {
                    continue;
                }
                break;
            }
        };
        let status = response.status().as_u16();
        if debug() {
            eprintln!(
                "http: GET from byte {from}: {status} in {:.0} ms",
                started.elapsed().as_secs_f64() * 1e3
            );
        }
        let failure = match status {
            200 | 206 => None,
            500..=599 => Some(HttpFailure::Unreachable(format!("HTTP {status}"))),
            _ => Some(HttpFailure::Refused(format!("HTTP {status}"))),
        };
        if let Some(failure) = failure {
            if fail_or_retry(&shared, failure, &mut tries, &mut delay, first) {
                continue;
            }
            break;
        }
        {
            let headers = response.headers();
            let mut state = shared.state.lock().unwrap();
            if state.content_type.is_none() {
                state.content_type = headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.split(';').next().unwrap_or(v).trim().to_string());
            }
            if status == 206 {
                state.seekable = true;
                if let Some(total) = headers
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.rsplit('/').next())
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    state.length = Some(total);
                }
            } else {
                // A whole answer, from the start, whatever was asked: no ranges here.
                from = 0;
                if state.length.is_none() {
                    state.length = response.body().content_length();
                }
            }
            state.cursor = from;
            state.answered = true;
            state.request_answered = Some((std::time::Instant::now(), from));
            state.answer_latency = started.elapsed();
            shared.changed.notify_all();
        }
        let mut reader = response.into_body().into_reader();
        let mut at = from;
        if writer.seek(SeekFrom::Start(at)).is_err() {
            break;
        }
        loop {
            if shared.stopped() {
                break 'requests;
            }
            // A read waiting where this request is not heading: start again from there.
            {
                let mut state = shared.state.lock().unwrap();
                if let Some(target) = state.jump_to.take()
                    && state.seekable
                    && state.have.run_from(target) == 0
                    && state.quicker_to_jump(target)
                {
                    from = target;
                    continue 'requests;
                }
            }
            let n = match reader.read(&mut buffer) {
                Ok(n) => n,
                Err(e) => {
                    // A drop: resume from here.
                    from = at;
                    if fail_or_retry(
                        &shared,
                        HttpFailure::Unreachable(e.to_string()),
                        &mut tries,
                        &mut delay,
                        false,
                    ) {
                        continue 'requests;
                    }
                    break 'requests;
                }
            };
            if n == 0 {
                break;
            }
            if writer.write_all(&buffer[..n]).is_err() {
                let mut state = shared.state.lock().unwrap();
                state.failure = Some(HttpFailure::Refused("could not write the stream to disk".into()));
                state.done = true;
                shared.changed.notify_all();
                break 'requests;
            }
            tries = 0;
            delay = Duration::from_millis(250);
            shared.downloaded.fetch_add(n as u64, Ordering::Relaxed);
            let mut state = shared.state.lock().unwrap();
            state.have.add(at, at + n as u64);
            at += n as u64;
            state.cursor = at;
            shared.changed.notify_all();
            // Reached bytes already on disk (filling a gap): on to the next gap, if any.
            if let Some(length) = state.length
                && at < length
                && state.have.run_from(at) > 0
            {
                match state
                    .have
                    .first_gap(at, length)
                    .or_else(|| state.have.first_gap(0, length))
                {
                    Some(gap) => {
                        from = gap;
                        continue 'requests;
                    }
                    None => {
                        state.done = true;
                        shared.changed.notify_all();
                        break 'requests;
                    }
                }
            }
        }
        // This request ended: the end of the file, or the server stopped early.
        let mut state = shared.state.lock().unwrap();
        match state.length {
            Some(length) => match state.have.first_gap(0, length) {
                Some(gap) if state.seekable => {
                    from = gap;
                    if at < length && gap == at {
                        // Stopped short with no gap filled: a drop, retried.
                        drop(state);
                        if fail_or_retry(
                            &shared,
                            HttpFailure::Unreachable("the connection dropped".into()),
                            &mut tries,
                            &mut delay,
                            false,
                        ) {
                            continue 'requests;
                        }
                        break 'requests;
                    }
                    continue 'requests;
                }
                _ => {
                    state.done = true;
                    shared.changed.notify_all();
                    break;
                }
            },
            None => {
                // No length: the end of the body is the end of the file.
                state.length = Some(at);
                state.done = true;
                shared.changed.notify_all();
                break;
            }
        }
    }
    let mut state = shared.state.lock().unwrap();
    state.done = true;
    state.answered = true;
    if shared.stopped() && state.failure.is_none() {
        state.failure = Some(HttpFailure::Cancelled);
    }
    shared.changed.notify_all();
}

/// Records a failure, or waits and says to try again. True to try again.
fn fail_or_retry(shared: &Shared, failure: HttpFailure, tries: &mut u32, delay: &mut Duration, first: bool) -> bool {
    let retryable = matches!(failure, HttpFailure::Unreachable(_)) && *tries < RECONNECTS && !first;
    if retryable && !shared.stopped() {
        *tries += 1;
        std::thread::sleep(*delay);
        *delay = (*delay * 2).min(RECONNECT_DELAY_MAX);
        return true;
    }
    let mut state = shared.state.lock().unwrap();
    state.failure = Some(failure);
    state.done = true;
    state.answered = true;
    shared.changed.notify_all();
    false
}

impl Read for HttpSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let available = {
            let mut state = self.shared.state.lock().unwrap();
            loop {
                if self.shared.stopped() {
                    return Err(io_error(HttpFailure::Cancelled));
                }
                if let Some(length) = state.length
                    && self.position >= length
                {
                    return Ok(0);
                }
                let run = state.have.run_from(self.position);
                if run > 0 {
                    break run;
                }
                if state.done {
                    if let Some(failure) = state.failure.clone() {
                        return Err(io_error(failure));
                    }
                    if state.length.is_none_or(|l| self.position >= l) {
                        return Ok(0);
                    }
                    // Done, with a gap here: the download must come back for it.
                    if !state.seekable {
                        return Ok(0);
                    }
                }
                // Not here yet. Quicker to ask for it than to wait: ask the download to jump.
                if state.jump_to != Some(self.position) && state.quicker_to_jump(self.position) {
                    state.jump_to = Some(self.position);
                }
                let (next, _) = self
                    .shared
                    .changed
                    .wait_timeout(state, Duration::from_millis(50))
                    .unwrap();
                state = next;
            }
        };
        let want = (buf.len() as u64).min(available) as usize;
        self.file.seek(SeekFrom::Start(self.position))?;
        let n = self.file.read(&mut buf[..want])?;
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for HttpSource {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let (length, seekable) = {
            let state = self.shared.state.lock().unwrap();
            (state.length, state.seekable)
        };
        let target = match to {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::Current(d) => self.position as i128 + d as i128,
            SeekFrom::End(d) => match length {
                Some(length) => length as i128 + d as i128,
                None => {
                    return Err(io::Error::new(io::ErrorKind::Unsupported, "no length to seek from"));
                }
            },
        };
        if target < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "before the start"));
        }
        let target = target as u64;
        if !seekable && target > self.position {
            // No ranges: forward means waiting for the download, which reads on.
        }
        if debug() && target != self.position {
            eprintln!("http: seek {} -> {target}", self.position);
        }
        self.position = target;
        Ok(target)
    }
}

impl MediaSource for HttpSource {
    fn is_seekable(&self) -> bool {
        // Seekable either way: what is on disk can always be reread. Without ranges a jump
        // ahead waits for the download instead of a new request.
        true
    }

    fn byte_len(&self) -> Option<u64> {
        self.shared.state.lock().unwrap().length
    }
}

#[cfg(test)]
mod tests {
    use super::{PathBuf, Ranges, partial_dir_from};

    #[test]
    fn on_the_phone_streams_go_in_the_apps_temporary_directory_not_home() {
        let temp = PathBuf::from("/container/tmp");
        let home = Some("/container".into());
        assert_eq!(
            partial_dir_from(true, None, None, home.clone(), temp.clone()),
            temp.join("streaming")
        );
        assert_eq!(
            partial_dir_from(false, None, None, home, temp.clone()),
            PathBuf::from("/container/.cache/com.milescoviello.Music/streaming")
        );
        assert_eq!(
            partial_dir_from(true, Some("/chosen".into()), None, None, temp),
            PathBuf::from("/chosen")
        );
    }

    #[test]
    fn ranges_merge_and_answer() {
        let mut r = Ranges::default();
        r.add(0, 10);
        r.add(20, 30);
        r.add(10, 15);
        assert_eq!(r.0, vec![(0, 15), (20, 30)]);
        assert_eq!(r.run_from(5), 10);
        assert_eq!(r.run_from(15), 0);
        assert_eq!(r.first_gap(0, 40), Some(15));
        r.add(15, 20);
        assert_eq!(r.first_gap(0, 30), None);
        assert_eq!(r.first_gap(0, 40), Some(30));
    }
}
