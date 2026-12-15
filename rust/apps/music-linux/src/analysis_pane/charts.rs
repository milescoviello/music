//! The Analysis pane's pictures: the timeline (the spectrogram, the sections, the chords,
//! the beat grid and the playhead), the curves and the bars.

use gtk4 as gtk;
use gtk4::cairo;

use music_core::analysis::{Analysis, Curve};

/// Shares of the timeline's height, top to bottom.
pub const SPECTRUM: f64 = 0.58;
const SECTIONS: f64 = 0.15;
/// The time axis along the bottom, in pixels.
const AXIS: f64 = 18.0;
/// Seconds between time labels: the smallest of these that keeps them apart.
const LABEL_STEPS: [f64; 10] = [1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0];
const LABEL_SPACING: f64 = 64.0;
const GAP: f64 = 4.0;
const ACCENT: (f64, f64, f64) = (0.98, 0.28, 0.36);

/// A colour for each group of sections that sound alike.
pub fn group_colour(group: &str) -> (f64, f64, f64) {
    const COLOURS: [(f64, f64, f64); 8] = [
        (0.36, 0.62, 0.98),
        (0.98, 0.62, 0.28),
        (0.46, 0.82, 0.52),
        (0.80, 0.48, 0.92),
        (0.96, 0.82, 0.32),
        (0.32, 0.82, 0.84),
        (0.96, 0.46, 0.62),
        (0.70, 0.70, 0.72),
    ];
    let index = group.bytes().next().map_or(0, |b| b.saturating_sub(b'A') as usize);
    COLOURS[index % COLOURS.len()]
}

/// Quiet to loud: near black through deep red and orange to pale yellow.
fn heat(value: u8) -> (u8, u8, u8) {
    const STOPS: [(f64, (f64, f64, f64)); 5] = [
        (0.0, (8.0, 6.0, 20.0)),
        (0.3, (84.0, 16.0, 110.0)),
        (0.55, (190.0, 50.0, 80.0)),
        (0.8, (250.0, 140.0, 40.0)),
        (1.0, (252.0, 245.0, 180.0)),
    ];
    let x = value as f64 / 255.0;
    let i = STOPS
        .iter()
        .rposition(|(at, _)| *at <= x)
        .unwrap_or(0)
        .min(STOPS.len() - 2);
    let ((a, ca), (b, cb)) = (STOPS[i], STOPS[i + 1]);
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    let mix = |p: f64, q: f64| (p + (q - p) * t).round() as u8;
    (mix(ca.0, cb.0), mix(ca.1, cb.1), mix(ca.2, cb.2))
}

/// The spectrogram as an image, one pixel a cell, low frequencies at the bottom.
pub fn spectrogram_image(analysis: &Analysis) -> Option<cairo::ImageSurface> {
    let cells = analysis.spectrogram.cells();
    let bands = analysis.spectrogram.bands as usize;
    if bands == 0 || cells.len() < bands {
        return None;
    }
    let columns = cells.len() / bands;
    let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, columns as i32, bands as i32).ok()?;
    let stride = surface.stride() as usize;
    {
        let mut data = surface.data().ok()?;
        for column in 0..columns {
            for band in 0..bands {
                let (r, g, b) = heat(cells[column * bands + band]);
                let at = (bands - 1 - band) * stride + column * 4;
                data[at] = b;
                data[at + 1] = g;
                data[at + 2] = r;
                data[at + 3] = 255;
            }
        }
    }
    Some(surface)
}

fn label(cr: &cairo::Context, text: &str, x: f64, y: f64, size: f64, alpha: f64) {
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(size);
    cr.set_source_rgba(1.0, 1.0, 1.0, alpha);
    cr.move_to(x, y);
    let _ = cr.show_text(text);
}

fn text_width(cr: &cairo::Context, text: &str, size: f64) -> f64 {
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(size);
    cr.text_extents(text).map_or(0.0, |e| e.x_advance())
}

/// The whole song across the width: the spectrogram, the sections under it, the chords
/// under those, the beat grid over the sections, and where the song is.
pub fn timeline(
    cr: &cairo::Context,
    width: f64,
    height: f64,
    analysis: &Analysis,
    image: Option<&cairo::ImageSurface>,
    position: f64,
) {
    let duration = analysis.duration.max(0.001);
    let x_of = |t: f64| (t / duration).clamp(0.0, 1.0) * width;
    let spectrum_height = (height * SPECTRUM).floor();
    if let Some(image) = image {
        cr.save().ok();
        cr.rectangle(0.0, 0.0, width, spectrum_height);
        cr.clip();
        cr.scale(
            width / image.width().max(1) as f64,
            spectrum_height / image.height().max(1) as f64,
        );
        let _ = cr.set_source_surface(image, 0.0, 0.0);
        cr.source().set_filter(cairo::Filter::Good);
        let _ = cr.paint();
        cr.restore().ok();
    }
    let sections_top = spectrum_height + GAP;
    let sections_height = (height * SECTIONS).floor();
    for section in &analysis.sections {
        let (x0, x1) = (x_of(section.start as f64), x_of(section.end as f64));
        let (r, g, b) = group_colour(&section.group);
        cr.set_source_rgba(r, g, b, 0.85);
        cr.rectangle(x0 + 0.5, sections_top, (x1 - x0 - 1.0).max(1.0), sections_height);
        let _ = cr.fill();
        let name = format!("{} {}", section.group, section.name);
        if text_width(cr, &name, 10.0) + 8.0 < x1 - x0 {
            label(cr, &name, x0 + 4.0, sections_top + sections_height - 5.0, 10.0, 0.95);
        }
    }
    if let Some(tempo) = &analysis.tempo {
        let per_beat = width / (tempo.beats.len().max(1) as f64);
        let show_beats = per_beat >= 3.0;
        cr.set_line_width(1.0);
        for beat in tempo.beats.iter().filter(|_| show_beats) {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
            let x = x_of(*beat as f64).floor() + 0.5;
            cr.move_to(x, sections_top);
            cr.line_to(x, sections_top + 4.0);
            let _ = cr.stroke();
        }
        for bar in &tempo.downbeats {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.45);
            let x = x_of(*bar as f64).floor() + 0.5;
            cr.move_to(x, sections_top);
            cr.line_to(x, sections_top + 7.0);
            let _ = cr.stroke();
        }
    }
    let chords_baseline = (sections_top + sections_height + GAP + 12.0).min(height - AXIS - 3.0);
    let mut last_end = f64::MIN;
    for chord in analysis.chords.iter().filter(|c| c.label != "N") {
        let x = x_of(chord.start as f64);
        if x < last_end + 4.0 {
            continue;
        }
        label(cr, &chord.label, x, chords_baseline, 11.0, 0.8);
        last_end = x + text_width(cr, &chord.label, 11.0);
    }
    time_axis(cr, width, height, duration);
    let x = x_of(position).floor() + 0.5;
    cr.set_source_rgb(ACCENT.0, ACCENT.1, ACCENT.2);
    cr.set_line_width(2.0);
    cr.move_to(x, 0.0);
    cr.line_to(x, sections_top + sections_height);
    let _ = cr.stroke();
}

/// The seconds between time labels at this width.
pub fn label_step(duration: f64, width: f64) -> f64 {
    let wanted = if width > 0.0 {
        duration * LABEL_SPACING / width
    } else {
        f64::MAX
    };
    LABEL_STEPS
        .into_iter()
        .find(|step| *step >= wanted)
        .unwrap_or(LABEL_STEPS[LABEL_STEPS.len() - 1])
}

/// Minutes and seconds along the bottom, ticked.
fn time_axis(cr: &cairo::Context, width: f64, height: f64, duration: f64) {
    let step = label_step(duration, width);
    let top = height - AXIS;
    cr.set_line_width(1.0);
    let mut seconds = 0.0;
    while seconds <= duration {
        let x = (seconds / duration * width).floor() + 0.5;
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.35);
        cr.move_to(x, top);
        cr.line_to(x, top + 4.0);
        let _ = cr.stroke();
        label(cr, &crate::seek_bar::clock(seconds), x + 2.0, height - 3.0, 10.0, 0.6);
        seconds += step;
    }
}

/// 100 Hz, 1 kHz and 10 kHz where they fall on a spectrogram `height` tall, whose bands are
/// spaced evenly in log frequency: drawn over the timeline's left edge, so they stay as it
/// scrolls.
pub fn frequency_labels(cr: &cairo::Context, height: f64, low_hz: f64, high_hz: f64) {
    if low_hz <= 0.0 || high_hz <= low_hz {
        return;
    }
    for (hertz, text) in [(100.0, "100 Hz"), (1_000.0, "1 kHz"), (10_000.0, "10 kHz")] {
        if !(low_hz..=high_hz).contains(&hertz) {
            continue;
        }
        let y = height * (1.0 - (hertz / low_hz).ln() / (high_hz / low_hz).ln());
        let w = text_width(cr, text, 9.0) + 8.0;
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.45);
        cr.new_sub_path();
        cr.arc(
            4.0 + 6.0,
            y,
            6.0,
            std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2,
        );
        cr.arc(
            4.0 + w - 6.0,
            y,
            6.0,
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        );
        cr.close_path();
        let _ = cr.fill();
        label(cr, text, 8.0, y + 3.0, 9.0, 0.9);
    }
}

/// The song time at `x` in a timeline `width` wide.
pub fn time_at(x: f64, width: f64, duration: f64) -> f64 {
    if width <= 0.0 {
        0.0
    } else {
        (x / width).clamp(0.0, 1.0) * duration
    }
}

/// A curve as a filled line, `low` at the bottom and `high` at the top.
pub fn curve(cr: &cairo::Context, width: f64, height: f64, curve: &Curve, low: f32, high: f32) {
    let values = &curve.values;
    if values.len() < 2 || high <= low {
        return;
    }
    let y_of = |v: f32| height - ((v - low) / (high - low)).clamp(0.0, 1.0) as f64 * (height - 2.0);
    let step = width / (values.len() - 1) as f64;
    cr.move_to(0.0, height);
    for (i, v) in values.iter().enumerate() {
        cr.line_to(i as f64 * step, y_of(*v));
    }
    cr.line_to(width, height);
    cr.close_path();
    cr.set_source_rgba(ACCENT.0, ACCENT.1, ACCENT.2, 0.35);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(ACCENT.0, ACCENT.1, ACCENT.2, 0.9);
    cr.set_line_width(1.5);
    let _ = cr.stroke();
}

/// Bars of `values` (0 to 1) with a label under each.
pub fn bars(cr: &cairo::Context, width: f64, height: f64, values: &[f32], labels: &[&str]) {
    if values.is_empty() {
        return;
    }
    let slot = width / values.len() as f64;
    let room = height - 16.0;
    for (i, v) in values.iter().enumerate() {
        let h = (*v as f64).clamp(0.0, 1.0) * room;
        cr.set_source_rgba(ACCENT.0, ACCENT.1, ACCENT.2, 0.4 + 0.6 * *v as f64);
        cr.rectangle(i as f64 * slot + slot * 0.15, room - h, slot * 0.7, h.max(1.0));
        let _ = cr.fill();
        if let Some(name) = labels.get(i) {
            let w = text_width(cr, name, 10.0);
            label(cr, name, i as f64 * slot + (slot - w) / 2.0, height - 3.0, 10.0, 0.7);
        }
    }
}

/// A drawing area of a given height that redraws with `draw`.
pub fn area(height: i32, draw: impl Fn(&cairo::Context, f64, f64) + 'static) -> gtk::DrawingArea {
    use gtk4::prelude::*;
    let canvas = gtk::DrawingArea::new();
    canvas.set_content_height(height);
    canvas.set_hexpand(true);
    canvas.set_draw_func(move |_, cr, w, h| draw(cr, w as f64, h as f64));
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_labels_stay_apart_at_any_zoom() {
        assert_eq!(label_step(240.0, 640.0), 30.0);
        assert_eq!(label_step(240.0, 640.0 * 8.0), 5.0);
        assert_eq!(label_step(3_600.0, 100.0), 600.0);
    }

    #[test]
    fn the_heat_scale_runs_from_dark_to_bright_and_groups_keep_their_colour() {
        let (dark, bright) = (heat(0), heat(255));
        assert!((dark.0 as u32 + dark.1 as u32 + dark.2 as u32) < 60);
        assert!((bright.0 as u32 + bright.1 as u32 + bright.2 as u32) > 600);
        assert_eq!(group_colour("B"), group_colour("B"));
        assert_ne!(group_colour("A"), group_colour("B"));
        assert!((time_at(50.0, 100.0, 200.0) - 100.0).abs() < 1e-9);
    }
}
