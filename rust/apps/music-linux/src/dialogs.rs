//! Alerts, prompts and sheets over the window. (Swift: `Dialogs`.)

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

pub fn window() -> Option<gtk::Window> {
    gtk::gio::Application::default()
        .and_then(|a| a.downcast::<gtk::Application>().ok())
        .and_then(|a| a.active_window().or_else(|| a.windows().into_iter().next()))
}

/// An alert with `responses` (id, label, appearance); `done` gets the id chosen.
pub fn alert(
    heading: &str,
    body: Option<&str>,
    responses: &[(&str, &str, adw::ResponseAppearance)],
    default: Option<&str>,
    extra: Option<&gtk::Widget>,
    done: impl Fn(&str) + 'static,
) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(heading), body);
    for (id, label, look) in responses {
        dialog.add_response(id, label);
        dialog.set_response_appearance(id, *look);
    }
    if let Some(first) = responses.first() {
        dialog.set_close_response(first.0);
    }
    if let Some(d) = default {
        dialog.set_default_response(Some(d));
    }
    if let Some(extra) = extra {
        dialog.set_extra_child(Some(extra));
    }
    dialog.connect_response(None, move |_, response| done(response));
    dialog.present(window().as_ref());
    dialog
}

/// A line of text asked for; `entered` gets it trimmed, when it is not empty.
pub fn prompt(
    heading: &str,
    body: Option<&str>,
    placeholder: &str,
    text: &str,
    confirm: &str,
    entered: impl Fn(String) + 'static,
) {
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.set_text(text);
    entry.set_activates_default(true);
    let e = entry.clone();
    alert(
        heading,
        body,
        &[
            ("cancel", "Cancel", adw::ResponseAppearance::Default),
            ("ok", confirm, adw::ResponseAppearance::Suggested),
        ],
        Some("ok"),
        Some(entry.upcast_ref()),
        move |response| {
            if response != "ok" {
                return;
            }
            let value = e.text().trim().to_string();
            if !value.is_empty() {
                entered(value);
            }
        },
    );
    entry.grab_focus();
}

/// A dialog with a header bar and `content`.
pub fn sheet(title: &str, content: &impl IsA<gtk::Widget>, width: i32, height: i32) -> adw::Dialog {
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(content));
    let dialog = adw::Dialog::new();
    dialog.set_title(title);
    dialog.set_content_width(width);
    dialog.set_content_height(height);
    dialog.set_child(Some(&toolbar));
    dialog.present(window().as_ref());
    dialog
}
