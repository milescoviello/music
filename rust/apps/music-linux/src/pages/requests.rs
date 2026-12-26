use gtk4 as gtk;
use gtk4::prelude::*;
use music_core::grab::{FolderState, GrabState, ImportState, SlskdMonitor};

use crate::components;

mod add;
mod catalog;
mod detail;
mod list;
mod monitor;

pub use add::show_add;
pub use catalog::{catalog_view, missing_albums};
pub use detail::request_page;
pub use list::requests_page;
pub use monitor::soulseek_page;

fn now() -> f64 {
    chrono::Utc::now().timestamp() as f64
}

fn icon(name: &str, classes: &[&str]) -> gtk::Image {
    let image = gtk::Image::from_icon_name(name);
    image.set_pixel_size(16);
    for c in classes {
        image.add_css_class(c);
    }
    image
}

fn line(text: &str, classes: &[&str]) -> gtk::Label {
    components::label(text, classes)
}

fn state_icon(state: GrabState) -> gtk::Widget {
    match state {
        GrabState::Searching | GrabState::Queued | GrabState::Importing => components::spinner(20),
        GrabState::Downloading => icon("folder-download-symbolic", &["accent"]).upcast(),
        GrabState::Choosing => icon("view-list-symbolic", &["accent"]).upcast(),
        GrabState::Done => icon("object-select-symbolic", &["success"]).upcast(),
        GrabState::Failed => icon("dialog-error-symbolic", &["error"]).upcast(),
        GrabState::Cancelled => icon("dialog-warning-symbolic", &["warning"]).upcast(),
    }
}

fn monitor_icon(monitor: Option<&SlskdMonitor>, failed: bool) -> gtk::Widget {
    match monitor {
        Some(monitor) => {
            if monitor.slskd.is_online() {
                icon("object-select-symbolic", &["success"]).upcast()
            } else if monitor.slskd.reachable {
                icon("dialog-warning-symbolic", &["warning"]).upcast()
            } else {
                icon("dialog-error-symbolic", &["error"]).upcast()
            }
        }
        None => {
            if failed {
                icon("dialog-error-symbolic", &["error"]).upcast()
            } else {
                components::spinner(20)
            }
        }
    }
}

fn folder_icon(state: FolderState) -> gtk::Widget {
    match state {
        FolderState::Downloading => icon("folder-download-symbolic", &["accent"]).upcast(),
        FolderState::Queued => icon("document-open-recent-symbolic", &["dim-label"]).upcast(),
        FolderState::Done => icon("object-select-symbolic", &["success"]).upcast(),
        FolderState::Partial => icon("dialog-warning-symbolic", &["warning"]).upcast(),
        FolderState::Failed => icon("dialog-error-symbolic", &["error"]).upcast(),
    }
}

fn import_icon(state: ImportState) -> gtk::Widget {
    match state {
        ImportState::Importing | ImportState::Indexing => components::spinner(20),
        ImportState::Done => icon("object-select-symbolic", &["success"]).upcast(),
        ImportState::Failed => icon("dialog-error-symbolic", &["error"]).upcast(),
        ImportState::Held => icon("media-playback-pause-symbolic", &["warning"]).upcast(),
    }
}
