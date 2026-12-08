//! Play On, the phone's: this computer, and every other one running Music with Remote
//! Control on, to play to. (Swift: `PlayOn`.) The other computers come with the remote
//! players' port; until then the picker has this computer alone.

use gtk4 as gtk;
use gtk4::prelude::*;

use crate::env::Env;

/// The player's button, tinted while another computer is being played to.
pub fn button(env: &Env) -> gtk::Button {
    let b = gtk::Button::from_icon_name("video-display-symbolic");
    b.add_css_class("flat");
    b.add_css_class("np-small");
    b.set_tooltip_text(Some("Play On"));
    let e = env.clone();
    b.connect_clicked(move |_| present(&e));
    b
}

pub fn present(_env: &Env) {
    let rows = gtk::ListBox::new();
    rows.add_css_class("boxed-list");
    rows.set_selection_mode(gtk::SelectionMode::None);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let icon = gtk::Image::from_icon_name("computer-symbolic");
    icon.set_pixel_size(20);
    line.append(&icon);
    let title = gtk::Label::new(Some("This Computer"));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    line.append(&title);
    let check = gtk::Image::from_icon_name("object-select-symbolic");
    check.add_css_class("accent");
    line.append(&check);
    line.set_margin_top(10);
    line.set_margin_bottom(10);
    line.set_margin_start(12);
    line.set_margin_end(12);
    rows.append(&line);
    let note = gtk::Label::new(Some("Your devices signed in to this account appear here, on this network, over Tailscale or through the home server, with nothing to pair. A computer signed in as someone else shows a code to type in."));
    note.add_css_class("caption");
    note.add_css_class("dim");
    note.set_wrap(true);
    note.set_xalign(0.0);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&rows);
    body.append(&note);
    for m in 0..4 {
        match m {
            0 => body.set_margin_top(18),
            1 => body.set_margin_bottom(18),
            2 => body.set_margin_start(18),
            _ => body.set_margin_end(18),
        }
    }
    let scroller = gtk::ScrolledWindow::new();
    scroller.set_child(Some(&body));
    scroller.set_vexpand(true);
    crate::dialogs::sheet("Play On", &scroller, 440, 520);
}
