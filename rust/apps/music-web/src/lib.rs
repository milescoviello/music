//! The web player: the desktop app's pages, player and look in the browser (`rust/apps/music-linux`),
//! over the library server's Subsonic API, served by the library server at `/app/`.
//!
//! The page is built here in Rust (`shell`, `pages`), the music plays through the browser's audio
//! element (`player`), and every click is handled by one listener that reads what the clicked
//! element names in `data-act` (`dom`).

mod api;
mod app;
mod dom;
mod icons;
mod pages;
mod player;
mod shell;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Starts the player: the sign-in when there is no session, else the window.
#[wasm_bindgen(js_name = default)]
pub fn start() {
    let window = web_sys::window().expect("a browser window");
    let document = dom::document();
    listen(&document, "click", |event| {
        let target = event.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok());
        if let Some(acting) = target.and_then(|t| t.closest("[data-act]").ok().flatten()) {
            event.prevent_default();
            app::act(&acting.get_attribute("data-act").unwrap_or_default(), &acting.get_attribute("data-arg").unwrap_or_default());
        }
    });
    listen(&document, "input", |event| {
        if let Some(input) = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
            app::input(&input.get_attribute("data-input").unwrap_or_default(), &input.value());
        }
    });
    listen(&document, "keydown", |event| {
        if let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>() {
            app::key(key);
        }
    });
    listen(&window, "hashchange", |_| app::route_changed());
    match api::saved_session() {
        Some(session) => app::begin(session),
        None => app::sign_in_page(),
    }
}

fn listen(target: &web_sys::EventTarget, event: &str, f: impl FnMut(web_sys::Event) + 'static) {
    let callback = Closure::<dyn FnMut(web_sys::Event)>::new(f);
    let _ = target.add_event_listener_with_callback(event, callback.as_ref().unchecked_ref());
    callback.forget();
}
