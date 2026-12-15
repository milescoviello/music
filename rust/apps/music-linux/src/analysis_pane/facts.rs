//! The Analysis pane's figures, as rows: rhythm and harmony, loudness, sound, voice and
//! tags, the file; and the sections, one row each, a click moving there.

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_core::analysis::{Analysis, section_title};
use music_core::models::Song;

use crate::env::Env;
use crate::seek_bar::clock;

fn row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.add_css_class("property");
    row.set_title(title);
    row.set_subtitle(value);
    row.set_subtitle_selectable(true);
    row
}

/// A titled group of the rows that have a value; `None` when none has.
fn group(title: &str, rows: Vec<(&str, Option<String>)>) -> Option<gtk::Widget> {
    let present: Vec<(&str, String)> = rows.into_iter().filter_map(|(t, v)| v.map(|v| (t, v))).collect();
    if present.is_empty() {
        return None;
    }
    let group = adw::PreferencesGroup::new();
    group.set_title(title);
    for (title, value) in present {
        group.add(&row(title, &value));
    }
    Some(group.upcast())
}

/// The analysis's figures, in the core's groups, and the file's.
pub fn groups(song: &Song, a: &Analysis) -> Vec<gtk::Widget> {
    let mut widgets: Vec<gtk::Widget> = music_core::analysis::facts(a)
        .into_iter()
        .filter_map(|g| group(g.title, g.rows.into_iter().map(|f| (f.title, Some(f.value))).collect()))
        .collect();
    let file = group(
        "File",
        vec![
            ("Format", song.suffix.as_ref().map(|s| s.to_uppercase())),
            (
                "Bit rate",
                song.bit_rate.filter(|b| *b > 0).map(|b| format!("{b} kbps")),
            ),
            (
                "Sample rate",
                song.sampling_rate
                    .filter(|r| *r > 0)
                    .map(|r| format!("{:.1} kHz", r as f64 / 1000.0)),
            ),
            (
                "Bit depth",
                song.bit_depth.filter(|d| *d > 0).map(|d| format!("{d}-bit")),
            ),
            ("Channels", song.channel_count.filter(|c| *c > 0).map(|c| c.to_string())),
            (
                "Size",
                song.size
                    .filter(|s| *s > 0)
                    .map(|s| format!("{:.1} MB", s as f64 / 1_000_000.0)),
            ),
        ],
    );
    widgets.extend(file);
    widgets
}

/// The sections in order; a click moves the song there.
pub fn sections(env: &Env, a: &Analysis) -> gtk::Widget {
    let group = adw::PreferencesGroup::new();
    group.set_title("Sections");
    group.set_description(Some("Parts that sound alike share a letter"));
    for section in &a.sections {
        let row = adw::ActionRow::new();
        row.set_title(&section_title(&section.name, &section.group));
        row.set_subtitle(&format!(
            "{} – {}",
            clock(section.start as f64),
            clock(section.end as f64)
        ));
        row.set_activatable(true);
        let (e, start) = (env.clone(), section.start as f64);
        row.connect_activated(move |_| e.command(move |p| p.seek(start)));
        group.add(&row);
    }
    group.upcast()
}
