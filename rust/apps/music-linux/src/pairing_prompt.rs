//! The code a phone asking to pair must type in, shown in the window and as a
//! notification, since the computer may be across the room behind other windows.
//! (Swift: `RemotePairingPrompt`.)

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::env::Env;
use crate::remote::News;

const NOTIFICATION_ID: &str = "remote-pairing";

fn application() -> Option<gio::Application> {
    gio::Application::default()
}

/// Listens for the server's pairing news for as long as the engine runs.
pub fn install(env: &Env) {
    let Some(remote) = env.remote.as_ref() else {
        return;
    };
    let news = remote.news.clone();
    let weak = env.weak();
    let shown: Rc<RefCell<Option<adw::AlertDialog>>> = Rc::new(RefCell::new(None));
    glib::spawn_future_local(async move {
        while let Ok(item) = news.recv().await {
            let Some(inner) = weak.upgrade() else { return };
            let env = Env(inner);
            match item {
                News::Paired(device) => paired(&device),
                News::Pairing(pairing) => show(&env, &shown, pairing),
            }
        }
    });
}

/// Someone scanned the QR code: said, since there was nothing to type here.
fn paired(device: &str) {
    let Some(application) = application() else {
        return;
    };
    let notification = gio::Notification::new(&format!("Paired with {device}"));
    notification.set_body(Some("Press play on either one to carry on from the other."));
    application.send_notification(Some("remote-paired"), &notification);
}

fn show(
    env: &Env,
    shown: &Rc<RefCell<Option<adw::AlertDialog>>>,
    pairing: Option<music_engine::remote::server::Pairing>,
) {
    // Forgotten first, so its response is not taken for a refusal of the next one.
    if let Some(dialog) = shown.borrow_mut().take() {
        dialog.close();
    }
    if let Some(application) = application() {
        application.withdraw_notification(NOTIFICATION_ID);
    }
    let Some(pairing) = pairing else { return };

    let code = format!(
        "{} {}",
        &pairing.code[..3.min(pairing.code.len())],
        &pairing.code[pairing.code.len().saturating_sub(3)..]
    );
    let dialog = adw::AlertDialog::new(
        Some(&format!("Pair with {}?", pairing.device)),
        Some(&format!(
            "Type this code on {} to let it control the music here.",
            pairing.device
        )),
    );
    dialog.add_response("cancel", "Don\u{2019}t Allow");
    dialog.set_close_response("cancel");
    let label = gtk::Label::new(Some(&code));
    label.add_css_class("title-1");
    label.add_css_class("numeric");
    label.set_xalign(0.5);
    dialog.set_extra_child(Some(&label));
    {
        let (shown, env) = (shown.clone(), env.clone());
        dialog.connect_response(None, move |dialog, _| {
            // Closed by the person, rather than by the pairing finishing or being replaced.
            let current = shown.borrow().as_ref() == Some(dialog);
            if !current {
                return;
            }
            *shown.borrow_mut() = None;
            if let Some(remote) = env.remote.as_ref() {
                remote.cancel_pairing();
            }
        });
    }
    *shown.borrow_mut() = Some(dialog.clone());
    dialog.present(crate::dialogs::window().as_ref());

    if let Some(application) = application() {
        let notification = gio::Notification::new(&format!("Pair with {}", pairing.device));
        notification.set_body(Some(&format!(
            "Type {code} on {} to let it control the music here.",
            pairing.device
        )));
        notification.set_priority(gio::NotificationPriority::High);
        application.send_notification(Some(NOTIFICATION_ID), &notification);
    }
}
