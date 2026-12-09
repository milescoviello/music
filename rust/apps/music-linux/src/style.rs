//! The look: forced dark, the bundled Inter font, the app's stylesheet, and the accent the
//! playing song's cover sets. (Swift: `Style`, `BundledIcons`.)
//!
//! The stylesheet is Style.swift's own, byte for byte (resources/style.css), so the Rust app
//! looks the same widget for widget. A machine with two cores or fewer gets the lighter
//! shadows (resources/lighter.css), as before.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use gtk4 as gtk;
use gtk4::gdk;
use libadwaita as adw;

const CSS: &str = include_str!("../resources/style.css");
const LIGHTER: &str = include_str!("../resources/lighter.css");

thread_local! {
    static INSTALLED: Cell<bool> = const { Cell::new(false) };
    static ACCENT: RefCell<Option<(gtk::CssProvider, String)>> = const { RefCell::new(None) };
}

/// The app's resources (fonts, icons): beside an installed binary, else in the source tree.
pub fn resources_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".local/share/com.milescoviello.Music/resources"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("resources"));
        candidates.push(dir.join("../share/com.milescoviello.Music/resources"));
    }
    candidates.push(PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../Linux/Resources"
    )));
    candidates
        .into_iter()
        .find(|p| p.join("fonts").exists() || p.join("icons").exists())
}

pub fn is_slow_machine() -> bool {
    std::thread::available_parallelism()
        .map(|n| n.get() <= 2)
        .unwrap_or(false)
}

pub fn install() {
    if INSTALLED.with(|i| i.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else {
        INSTALLED.with(|i| i.set(false));
        return;
    };
    // The phone forces dark; a music app's artwork reads best on black.
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    install_fonts();
    let provider = gtk::CssProvider::new();
    if is_slow_machine() {
        provider.load_from_string(&format!("{CSS}{LIGHTER}"));
    } else {
        provider.load_from_string(CSS);
    }
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    if let Some(dir) = resources_dir() {
        let icons = dir.join("icons");
        if icons.exists() {
            gtk::IconTheme::for_display(&display).add_search_path(icons);
        }
    }
}

/// Inter, the phone's look, registered for this process only (fontconfig's app fonts).
fn install_fonts() {
    let mut folders: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        folders.push(PathBuf::from(home).join(".local/share/com.milescoviello.Music/fonts"));
    }
    if let Some(dir) = resources_dir() {
        folders.push(dir.join("fonts"));
    }
    for name in ["InterVariable.ttf", "InterVariable-Italic.ttf"] {
        let Some(path) = folders.iter().map(|f| f.join(name)).find(|p| p.exists()) else {
            continue;
        };
        let Ok(c) = std::ffi::CString::new(path.to_string_lossy().as_bytes()) else {
            continue;
        };
        unsafe {
            fontconfig_sys::FcConfigAppFontAddFile(std::ptr::null_mut(), c.as_ptr() as *const u8);
        }
    }
}

/// The accent from the playing song's cover: hue kept, saturation and lightness set so text
/// and fills read on the dark pages. `None` goes back to the stylesheet's.
pub fn set_accent(colour: Option<(f64, f64, f64)>) {
    let css = match colour {
        None => String::new(),
        Some(rgb) => {
            let (h, s, _) = hsl(rgb);
            let saturation = s.clamp(0.45, 0.85);
            let text = from_hsl(h, saturation, 0.7);
            let fill = from_hsl(h, saturation, 0.42);
            let f = |c: (f64, f64, f64)| {
                format!(
                    "rgb({}, {}, {})",
                    (c.0 * 255.0) as i64,
                    (c.1 * 255.0) as i64,
                    (c.2 * 255.0) as i64
                )
            };
            format!(
                ":root {{ --accent-color: {}; --accent-bg-color: {}; }}",
                f(text),
                f(fill)
            )
        }
    };
    ACCENT.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.is_none() {
            let Some(display) = gdk::Display::default() else {
                return;
            };
            let provider = gtk::CssProvider::new();
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
            );
            *cell = Some((provider, String::new()));
        }
        if let Some((provider, last)) = cell.as_mut() {
            // Only when it differs: every load restyles every widget the window has.
            if *last != css {
                provider.load_from_string(&css);
                *last = css;
            }
        }
    });
}

/// 0...255 components in, hue/saturation/lightness 0...1 out.
pub fn hsl(c: (f64, f64, f64)) -> (f64, f64, f64) {
    let (r, g, b) = (c.0 / 255.0, c.1 / 255.0, c.2 / 255.0);
    let high = r.max(g).max(b);
    let low = r.min(g).min(b);
    let l = (high + low) / 2.0;
    if high == low {
        return (0.0, 0.0, l);
    }
    let d = high - low;
    let s = if l > 0.5 {
        d / (2.0 - high - low)
    } else {
        d / (high + low)
    };
    let h = if high == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if high == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

pub fn from_hsl(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    if s == 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0))
}
