//! The light at the start of the codec line, its colour the signal path's verdict, and the
//! popover it opens: each step from the file to the speaker (`App::signal_path`). Playing to
//! another computer, the path is the one it sends with its state, marked as its.

use gtk4 as gtk;
use gtk4::prelude::*;
use music_engine::signal_path::{Effect, SignalPath, StepKind, Verdict};

use crate::env::Env;

pub(super) fn light(env: &Env) -> gtk::MenuButton {
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("signal-light");
    dot.set_valign(gtk::Align::Center);
    dot.set_halign(gtk::Align::Center);
    let button = gtk::MenuButton::new();
    button.set_child(Some(&dot));
    button.add_css_class("flat");
    button.add_css_class("signal-button");
    let popover = gtk::Popover::new();
    popover.add_css_class("signal-popover");
    button.set_popover(Some(&popover));

    let refresh = {
        let (env, dot, button, popover) = (env.clone(), dot.clone(), button.clone(), popover.clone());
        move || {
            let (path, device) = shown(&env);
            for verdict in ["bit-perfect", "lossless", "lossy-source", "lossy"] {
                dot.remove_css_class(verdict);
            }
            if let Some(class) = class(path.verdict) {
                dot.add_css_class(class);
            }
            let tooltip = match &device {
                Some(name) => format!("{} (on {name})", path.summary),
                None => path.summary.clone(),
            };
            button.set_tooltip_text(Some(&tooltip));
            if popover.is_visible() {
                popover.set_child(Some(&steps(&path, device.as_deref())));
            }
        }
    };
    let r = refresh.clone();
    popover.connect_show(move |_| r());
    let r = refresh.clone();
    env.playback.watch(&button, move |_, _| r());
    env.hub.watch(&button, move |_, _| refresh());
    button
}

/// This computer's path, or, playing to another, the one that computer sent and its name.
fn shown(env: &Env) -> (SignalPath, Option<String>) {
    let Some(session) = env.remote.as_ref().and_then(|r| r.session()) else {
        return (env.app.signal_path(None, None), None);
    };
    let sent = session.mirror.lock().unwrap().state().signal_path.clone();
    let path = sent.unwrap_or_else(|| SignalPath {
        verdict: Verdict::NotPlaying,
        high_resolution: false,
        summary: "The other computer doesn't send its signal path: update its app.".into(),
        steps: Vec::new(),
    });
    (path, Some(session.computer.name.clone()))
}

fn class(verdict: Verdict) -> Option<&'static str> {
    match verdict {
        Verdict::NotPlaying => None,
        Verdict::BitPerfect => Some("bit-perfect"),
        Verdict::Lossless => Some("lossless"),
        Verdict::LossySource => Some("lossy-source"),
        Verdict::Lossy => Some("lossy"),
    }
}

fn steps(path: &SignalPath, device: Option<&str>) -> gtk::Widget {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 10);
    list.set_margin_top(10);
    list.set_margin_bottom(10);
    list.set_margin_start(12);
    list.set_margin_end(12);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::new(Some(&match device {
        Some(name) => format!("Signal path on {name}"),
        None => "Signal path".to_string(),
    }));
    title.add_css_class("heading");
    title.set_xalign(0.0);
    title.set_hexpand(true);
    header.append(&title);
    if path.high_resolution {
        let tag = gtk::Label::new(Some("High resolution"));
        tag.add_css_class("signal-tag");
        header.append(&tag);
    }
    list.append(&header);
    let summary = gtk::Label::new(Some(&path.summary));
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    summary.add_css_class("signal-summary");
    if let Some(class) = class(path.verdict) {
        summary.add_css_class(class);
    }
    list.append(&summary);

    for step in &path.steps {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let icon = gtk::Image::from_icon_name(icon(step.kind));
        icon.set_pixel_size(16);
        icon.set_valign(gtk::Align::Start);
        icon.add_css_class(match step.effect {
            Effect::Keeps => "signal-keeps",
            Effect::Changes => "signal-changes",
            Effect::Lossy => "signal-loses",
        });
        row.append(&icon);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let name = gtk::Label::new(Some(&step.title));
        name.set_xalign(0.0);
        name.add_css_class("signal-step");
        let detail = gtk::Label::new(Some(&step.detail));
        detail.set_xalign(0.0);
        detail.set_wrap(true);
        detail.set_max_width_chars(44);
        detail.add_css_class("dim-label");
        text.append(&name);
        text.append(&detail);
        row.append(&text);
        list.append(&row);
    }
    list.upcast()
}

fn icon(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Source => "audio-x-generic-symbolic",
        StepKind::Delivery => "folder-download-symbolic",
        StepKind::Decoder => "system-run-symbolic",
        StepKind::Resampler => "media-playlist-repeat-symbolic",
        StepKind::Speed => "power-profile-performance-symbolic",
        StepKind::Leveling => "audio-volume-medium-symbolic",
        StepKind::Equalizer => "preferences-system-symbolic",
        StepKind::Enhancement => "starred-symbolic",
        StepKind::Limiter => "zoom-fit-best-symbolic",
        StepKind::Fade => "media-seek-forward-symbolic",
        StepKind::Volume => "weather-clear-night-symbolic",
        StepKind::Output => "audio-speakers-symbolic",
    }
}
