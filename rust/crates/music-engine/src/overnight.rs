//! Overnight, on the charger with a network: what the app does while it is open, done while
//! it isn't -- what is owed sent, downloaded playlists followed, the most played downloaded,
//! every download's lyrics, translation and covers filled in -- so the phone is ready before
//! leaving the house (Swift: `OvernightSync`, `AppState.overnightSync`). The scheduling
//! itself (iOS's `BGProcessingTaskRequest`, the timer on Linux) is the platform's; the
//! window and the work are here.

use std::sync::Arc;

use chrono::{DateTime, Local, LocalResult, NaiveTime};

use crate::app::App;

/// One in the morning, local.
pub const HOUR: u32 = 1;

/// When the overnight run asks to run next: tonight's one in the morning if that is still
/// to come, else tomorrow's. The platform picks the moment after that, once the device is
/// on a charger with a network.
pub fn next_after(now: DateTime<Local>) -> DateTime<Local> {
    let at = |day: chrono::NaiveDate| {
        day.and_time(NaiveTime::from_hms_opt(HOUR, 0, 0).unwrap())
            .and_local_timezone(Local)
    };
    if let LocalResult::Single(today) = at(now.date_naive()) {
        if today > now {
            return today;
        }
    }
    let tomorrow = now
        .date_naive()
        .succ_opt()
        .unwrap_or_else(|| now.date_naive() + chrono::Duration::days(1));
    match at(tomorrow) {
        LocalResult::Single(t) => t,
        _ => now + chrono::Duration::days(1),
    }
}

/// Everything the app catches up on while it is open, and every download's extras filled
/// in. False when there was no server, or the time ran out.
pub async fn sync(app: &Arc<App>) -> bool {
    if app.sign_in_secret().is_none() {
        return false;
    }
    app.log("app", "overnight sync: started");
    if !app.server_answers_quickly().await {
        app.log("app", "overnight sync: the server isn't answering");
        return false;
    }
    app.flush_outbox();
    crate::playlist_sync::PlaylistSync::sync(app).await;
    crate::most_played::MostPlayed::refresh(app, false).await;
    crate::downloads::DownloadCenter::resume_waiting(app);
    crate::download_extras::DownloadExtras::sweep(app, true).await;
    let finished = crate::download_extras::DownloadExtras::idle(app).await;
    app.log(
        "app",
        &format!(
            "overnight sync: {}, {} downloads still arriving",
            if finished { "done" } else { "stopped before the end" },
            app.downloads_center.active_count()
        ),
    );
    finished
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn the_window_is_one_in_the_morning() {
        let late = Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 7)
                    .unwrap()
                    .and_hms_opt(0, 30, 0)
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(next_after(late).format("%H:%M").to_string(), "01:00");
        assert_eq!(
            next_after(late).date_naive(),
            late.date_naive(),
            "tonight's, still to come"
        );
        let after = Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 7)
                    .unwrap()
                    .and_hms_opt(2, 0, 0)
                    .unwrap(),
            )
            .unwrap();
        let next = next_after(after);
        assert_eq!(next.format("%H:%M").to_string(), "01:00");
        assert_eq!(
            next.date_naive(),
            after.date_naive() + chrono::Duration::days(1),
            "tomorrow's"
        );
        // Exactly one in the morning: tonight's has come, so tomorrow's.
        let sharp = Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 7)
                    .unwrap()
                    .and_hms_opt(1, 0, 0)
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(
            next_after(sharp).date_naive(),
            sharp.date_naive() + chrono::Duration::days(1)
        );
        // Before midnight: tomorrow's.
        let midnight = Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 7)
                    .unwrap()
                    .and_hms_opt(23, 59, 0)
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(
            next_after(midnight).date_naive(),
            midnight.date_naive() + chrono::Duration::days(1)
        );
    }
}
