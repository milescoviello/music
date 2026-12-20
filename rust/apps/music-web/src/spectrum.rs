//! The server's check of where each song's spectrum stops (`getSpectrumCheck`), asked once a
//! song while the page is open, and the rate the browser mixes at (Web Audio's).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use wasm_bindgen_futures::spawn_local;

use crate::signal::Reach;
use crate::{api, app};

thread_local! {
    static KNOWN: RefCell<HashMap<String, Option<Reach>>> = RefCell::default();
    static ASKED: RefCell<HashSet<String>> = RefCell::default();
    static OUTPUT_RATE: Cell<Option<Option<f64>>> = const { Cell::new(None) };
}

pub fn known(id: &str) -> Option<Reach> {
    KNOWN.with(|known| known.borrow().get(id).copied().flatten())
}

pub fn ask(id: &str, then: fn()) {
    if !ASKED.with(|asked| asked.borrow_mut().insert(id.to_string())) {
        return;
    }
    let Some(session) = app::session() else { return };
    let id = id.to_string();
    spawn_local(async move {
        let Ok(answer) = api::call(&session, "getSpectrumCheck", &[("id", &id)]).await else {
            return;
        };
        let reach = Reach::from_json(&answer["spectrumCheck"]["reach"]);
        KNOWN.with(|known| known.borrow_mut().insert(id, reach));
        then();
    });
}

/// Web Audio's rate, read once from a context closed straight after.
pub fn output_rate() -> Option<f64> {
    if let Some(rate) = OUTPUT_RATE.with(Cell::get) {
        return rate;
    }
    let rate = web_sys::AudioContext::new().ok().map(|context| {
        let rate = context.sample_rate() as f64;
        let _ = context.close();
        rate
    });
    OUTPUT_RATE.with(|cell| cell.set(Some(rate)));
    rate
}
