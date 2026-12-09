//! The requests' state as the phone's screens read it (rs-extras' bridge): one stable
//! JSON contract -- the requests as one object each, the Soulseek monitor's output as
//! JSON lines, the catalog's search results, and the thin actions over them. The facade
//! (the engine handle through the FFI) sits on these; nothing here knows the phone.

use std::sync::Arc;

use serde_json::{Value, json};

use music_core::grab::{GrabAsk, GrabRequest, SlskdMonitor};
use music_core::sonic::{SonicError, SonicErrorKind};

use crate::app::App;

/// The requests: one JSON object each -- what was asked for, where it stands, how far it
/// has got, and when it was asked -- plus whether the service answers and how many are
/// still open. The phone's list reads this and nothing else.
pub fn snapshot(app: &App) -> Value {
    let view = app.grab.view();
    json!({
        "available": view.is_available,
        "open_count": view.open_count,
        "requests": view.requests.iter().map(request_json).collect::<Vec<_>>(),
        "monitor_failed": view.monitor_failed,
    })
}

fn request_json(request: &GrabRequest) -> Value {
    json!({
        "id": request.id,
        "library": request.library.as_str(),
        "kind": request.kind,
        "artist": request.artist,
        "title": request.title,
        "state": request.state.as_str(),
        "detail": request.detail(),
        "progress": request.progress.as_ref().map(|progress| json!({
            "done": progress.done,
            "total": progress.total,
            "fraction": progress.fraction(),
        })),
        "created": request.created,
    })
}

/// The Soulseek monitor's output as JSON lines, in the order the screen reads them: the
/// slskd status and its lines, the job count, the activity line, every download folder
/// and its files, and every import. Each line carries its section, the raw numbers, and
/// the wording the engine says. Empty while the monitor has never answered.
pub fn monitor_lines(app: &App) -> Vec<Value> {
    match app.grab.monitor() {
        Some(monitor) => lines(&monitor),
        None => Vec::new(),
    }
}

fn lines(monitor: &SlskdMonitor) -> Vec<Value> {
    let now = chrono::Utc::now().timestamp() as f64;
    let mut lines: Vec<Value> = Vec::new();
    let status = &monitor.slskd;
    let mut line = json!({
        "section": "status",
        "headline": status.headline(),
        "reachable": status.reachable,
        "online": status.is_online(),
        "version": status.version,
        "update_available": status.update_available == Some(true),
    });
    if let Some(text) = status.connection_line() {
        line["line"] = json!(text);
    }
    if let Some(text) = status.sharing_line() {
        line["sharing"] = json!(text);
    }
    if let Some(text) = status.uploads_line() {
        line["uploads"] = json!(text);
    }
    lines.push(line);
    lines.push(json!({ "section": "running", "count": monitor.running, "line": running_line(monitor.running) }));
    lines.push(json!({ "section": "activity", "line": monitor.activity_line() }));
    for folder in &monitor.downloads.folders {
        lines.push(json!({
            "section": "download",
            "id": folder.id,
            "user": folder.user,
            "folder": folder.folder,
            "state": folder.state.as_str(),
            "job": folder.job,
            "source": folder.source,
            "files": folder.files,
            "files_done": folder.files_done,
            "files_failed": folder.files_failed,
            "bytes": folder.bytes,
            "bytes_done": folder.bytes_done,
            "speed": folder.speed,
            "line": folder.source_line(),
            "detail": folder.detail_line(now),
        }));
        for file in &folder.items {
            lines.push(json!({
                "section": "file",
                "download": folder.id,
                "name": file.name,
                "state": file.state,
                "bytes": file.bytes,
                "bytes_done": file.bytes_done,
                "failed": file.did_fail(),
                "line": file.state_line(),
            }));
        }
    }
    for import in &monitor.imports {
        lines.push(json!({
            "section": "import",
            "id": import.id,
            "job": import.job,
            "source": import.source,
            "kind": import.kind,
            "artist": import.artist,
            "title": import.title,
            "library": import.library,
            "state": import.state.as_str(),
            "under_way": import.state.is_under_way(),
            "detail": import.detail,
            "flagged": import.flagged,
            "files": import.files,
            "folder": import.folder,
            "at": import.at,
            "subtitle": import.subtitle(),
            "line": import.detail_line(now),
        }));
    }
    lines
}

fn running_line(running: i64) -> String {
    match running {
        0 => "No job running".into(),
        1 => "1 job following its downloads".into(),
        count => format!("{count} jobs following their downloads"),
    }
}

/// The catalog's answer to a search, as JSON: the songs and the albums, each with whether
/// the library has it -- what the Add sheet reads before it asks. Nil when the service is
/// away or the search didn't go through.
pub async fn search(app: &App, query: &str, limit: i64) -> Option<Value> {
    let found = app.sonic.client(app).catalog_search(query, limit).await.ok()?;
    Some(json!({
        "songs": found.songs.iter().map(|song| json!({
            "id": song.id(),
            "title": song.title,
            "artist": song.artist,
            "artists": song.artists,
            "album": song.album,
            "album_id": song.album_id,
            "seconds": song.seconds,
            "video_id": song.video_id,
            "cover": song.cover.as_ref().map(|cover| cover.to_string()),
            "have": song.have,
        })).collect::<Vec<_>>(),
        "albums": found.albums.iter().map(|album| json!({
            "id": album.id(),
            "title": album.title,
            "artist": album.artist,
            "artists": album.artists,
            "year": album.year,
            "kind": album.kind,
            "album_id": album.album_id,
            "cover": album.cover.as_ref().map(|cover| cover.to_string()),
            "have": album.have,
        })).collect::<Vec<_>>(),
    }))
}

/// Ask for it, the way the Add sheet does. The request comes back as JSON. A test copy
/// refuses, as everywhere else the engine writes.
pub async fn request(app: &Arc<App>, ask: &GrabAsk) -> Result<Value, SonicError> {
    let request = app.grab.ask(app, ask).await?;
    Ok(request_json(&request))
}

/// Retry one by its id, as the row's button does.
pub async fn retry(app: &Arc<App>, id: &str) -> Result<(), SonicError> {
    let request = find(app, id)?;
    app.grab.retry(app, &request).await
}

/// Cancel one by its id, as the row's button does.
pub async fn cancel(app: &Arc<App>, id: &str) -> Result<(), SonicError> {
    let request = find(app, id)?;
    app.grab.cancel(app, &request).await
}

fn find(app: &App, id: &str) -> Result<GrabRequest, SonicError> {
    app.grab
        .requests()
        .into_iter()
        .find(|request| request.id == id)
        .ok_or_else(|| SonicError {
            kind: SonicErrorKind::NotFound,
        })
}

/// The Soulseek screen open: slskd watched every few seconds while it is.
pub fn begin_monitoring(app: &Arc<App>) {
    app.grab.begin_monitoring(app);
}

pub fn end_monitoring(app: &Arc<App>) {
    app.grab.end_monitoring();
}

#[cfg(test)]
mod tests {
    use super::*;
    use music_core::grab::{
        FolderState, GrabProgress, ImportState, SlskdDownloads, SlskdFile, SlskdFolder, SlskdImport, SlskdStatus,
    };

    fn request() -> GrabRequest {
        GrabRequest {
            id: "a1".into(),
            created: Some(1_733_000_000.0),
            library: music_core::grab::Library::Music,
            kind: Some("song".into()),
            artist: Some("Glass Harbor".into()),
            title: Some("Low Tide".into()),
            choose: false,
            state: music_core::grab::GrabState::Downloading,
            targets: Vec::new(),
            progress: Some(GrabProgress { done: 50, total: 200 }),
        }
    }

    #[test]
    fn a_request_says_itself() {
        let json = request_json(&request());
        assert_eq!(json["id"], "a1");
        assert_eq!(json["library"], "music");
        assert_eq!(json["kind"], "song");
        assert_eq!(json["artist"], "Glass Harbor");
        assert_eq!(json["title"], "Low Tide");
        assert_eq!(json["state"], "downloading");
        assert_eq!(json["progress"]["done"], 50);
        assert_eq!(json["progress"]["total"], 200);
        assert!((json["progress"]["fraction"].as_f64().unwrap() - 0.25).abs() < 1e-9);
        assert_eq!(json["created"], 1_733_000_000.0);
    }

    fn monitor() -> SlskdMonitor {
        SlskdMonitor {
            slskd: SlskdStatus {
                reachable: true,
                state: None,
                connected: Some(true),
                logged_in: Some(true),
                server: Some("slskd.example".into()),
                username: Some("someone".into()),
                version: Some("0.21.3".into()),
                update_available: Some(false),
                shares: None,
                uploads: None,
                error: None,
            },
            running: 1,
            downloads: SlskdDownloads {
                downloading: 1,
                queued: 0,
                speed: 0.0,
                folders: vec![SlskdFolder {
                    id: "f1".into(),
                    user: "someone".into(),
                    folder: "Salt Year".into(),
                    state: FolderState::Downloading,
                    files: 2,
                    files_done: 1,
                    files_failed: 0,
                    bytes: 400,
                    bytes_done: 200,
                    speed: 100_000.0,
                    at: None,
                    why: None,
                    job: Some("app-a1".into()),
                    source: None,
                    items: vec![SlskdFile {
                        name: "01 Low Tide.flac".into(),
                        state: "InProgress".into(),
                        bytes: 200,
                        bytes_done: 100,
                        why: None,
                    }],
                }],
            },
            imports: vec![SlskdImport {
                id: "i1".into(),
                job: "app-a1".into(),
                source: "soulseek".into(),
                kind: "song".into(),
                artist: Some("Glass Harbor".into()),
                title: Some("Low Tide".into()),
                library: Some("music".into()),
                state: ImportState::Done,
                detail: "imported".into(),
                at: None,
                files: Some(1),
                flagged: 0,
                folder: Some("Music/Salt Year".into()),
            }],
        }
    }

    #[test]
    fn the_monitor_says_its_lines() {
        let lines = lines(&monitor());
        // The status, with its signed-in line.
        assert_eq!(lines[0]["section"], "status");
        assert_eq!(lines[0]["headline"], "Connected as someone");
        assert_eq!(lines[0]["line"], "Signed in at slskd.example");
        // The job count and the activity line.
        assert_eq!(lines[1]["line"], "1 job following its downloads");
        assert_eq!(lines[2]["line"], "1 downloading");
        // The download folder and its file.
        let folder = lines.iter().find(|line| line["section"] == "download").unwrap();
        assert_eq!(folder["user"], "someone");
        assert_eq!(folder["state"], "downloading");
        assert_eq!(folder["detail"], "1 of 2 files · 200 bytes of 400 bytes · 100 KB/s");
        let file = lines.iter().find(|line| line["section"] == "file").unwrap();
        assert_eq!(file["line"], "50% of 200 bytes");
        // The import.
        let import = lines.iter().find(|line| line["section"] == "import").unwrap();
        assert_eq!(import["state"], "done");
        assert_eq!(import["subtitle"], "Glass Harbor · Song · Music · soulseek");
        assert_eq!(import["line"], "imported · 1 file");
    }

    #[test]
    fn the_job_count_says_itself() {
        assert_eq!(running_line(0), "No job running");
        assert_eq!(running_line(1), "1 job following its downloads");
        assert_eq!(running_line(3), "3 jobs following their downloads");
    }
}
