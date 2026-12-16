//! The library's scan: how far it is.

use rusqlite::types::Value as Sql;
use serde_json::json;

use crate::browse::{Answer, one};
use crate::catalogue::Context;
use crate::times;

fn property(context: &Context, id: &str) -> Option<String> {
    context
        .rows("select value from property where id = ?", &[Sql::Text(id.into())])
        .ok()?
        .first()
        .map(|r| r.text("value"))
}

pub fn status(context: &Context) -> Answer {
    let count = context
        .rows(
            &format!(
                "select count(*) as n from media_file where missing = 0 and {}",
                context.in_libraries("library_id")
            ),
            &[],
        )?
        .first()
        .map(|r| r.int("n"))
        .unwrap_or(0);
    let folders = context
        .rows(
            &format!(
                "select count(*) as n from folder where missing = 0 and num_audio_files > 0 and {}",
                context.in_libraries("library_id")
            ),
            &[],
        )?
        .first()
        .map(|r| r.int("n"))
        .unwrap_or(0);
    let last = context
        .rows(
            &format!(
                "select max(last_scan_at) as at from library where {}",
                context.in_libraries("id")
            ),
            &[],
        )?
        .first()
        .map(|r| r.text("at"))
        .unwrap_or_default();
    let mut body = json!({"scanning": context.state.scanning(), "count": count, "folderCount": folders});
    if !last.is_empty() {
        body["lastScan"] = json!(times::api(&last));
    }
    if let Some(kind) = property(context, "LastScanType") {
        body["scanType"] = json!(kind);
    }
    let started = property(context, "LastScanStartTime").and_then(|at| times::nanoseconds(&at.replace('T', " ")));
    if let (Some(started), Some(ended)) = (started, times::nanoseconds(&last)) {
        body["elapsedTime"] = json!((ended - started) as i64);
    }
    one("scanStatus", body)
}
