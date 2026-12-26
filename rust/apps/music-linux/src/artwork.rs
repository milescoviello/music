//! Three sizes only, so this cache and the server's both stay hot. A cover's bytes come from
//! the copy kept with downloads (`Artwork/<id>@<size>.jpg`), then the cache of seen covers
//! (`<caches>/Artwork/<id>@<size>`), then the server -- the same files the Swift app wrote.
//! Decoded off the main thread; a cover already in memory is drawn at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::prelude::*;

use music_pictures::clip::Cover;

use crate::env::Env;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Thumb = 160,
    Card = 512,
    Full = 1200,
}

impl Size {
    pub fn for_side(side: i32) -> Size {
        if side * 2 <= 160 {
            Size::Thumb
        } else if side * 2 <= 512 {
            Size::Card
        } else {
            Size::Full
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Thumb,
    Card,
    Player,
    Round,
}

const MEMORY_BUDGET: usize = 256 << 20;

struct Budgeted<T> {
    entries: HashMap<String, (T, usize, u64)>,
    total: usize,
    clock: u64,
    budget: usize,
}

impl<T: Clone> Budgeted<T> {
    fn new(budget: usize) -> Self {
        Budgeted {
            entries: HashMap::new(),
            total: 0,
            clock: 0,
            budget,
        }
    }

    fn get(&mut self, key: &str) -> Option<T> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(key).map(|(value, _, used)| {
            *used = clock;
            value.clone()
        })
    }

    fn insert(&mut self, key: String, value: T, bytes: usize) {
        self.clock += 1;
        if let Some((_, old, _)) = self.entries.insert(key, (value, bytes, self.clock)) {
            self.total -= old;
        }
        self.total += bytes;
        while self.total > self.budget && self.entries.len() > 1 {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((_, bytes, _)) = self.entries.remove(&oldest) {
                self.total -= bytes;
            }
        }
    }
}

thread_local! {
    static MEMORY: RefCell<Budgeted<gdk::Texture>> = RefCell::new(Budgeted::new(MEMORY_BUDGET));
    static WAITING: RefCell<HashMap<String, Vec<Box<dyn FnOnce(Option<gdk::Texture>)>>>> = RefCell::new(HashMap::new());
}

fn key(id: &str, size: Size) -> String {
    format!("{id}@{}", size as i32)
}

fn safe(id: &str) -> String {
    id.replace('/', "_")
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_max_idle_per_host(4)
            .build()
            .expect("an HTTP client")
    })
}

pub fn cached(id: &str, size: Size) -> Option<gdk::Texture> {
    MEMORY.with(|m| m.borrow_mut().get(&key(id, size)))
}

/// The cover's bytes, from the same three places `load` reads them: the copy kept with the
/// download, the cache of seen covers, then the server. (MPRIS's `mpris:artUrl` hands a
/// client a file, not pixels, so the bytes go to the engine's publisher.)
pub async fn fetch(_id: &str, kept: PathBuf, cache: PathBuf, remote: Option<String>) -> Option<Vec<u8>> {
    if let Ok(bytes) = std::fs::read(&kept) {
        return Some(bytes);
    }
    if let Ok(bytes) = std::fs::read(&cache) {
        return Some(bytes);
    }
    let url = remote?;
    for attempt in 0..3 {
        match http().get(&url).send().await {
            Ok(response) => {
                let is_image = response
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|t| t.starts_with("image/"));
                if response.status().is_success()
                    && is_image
                    && let Ok(bytes) = response.bytes().await
                {
                    if let Some(dir) = cache.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&cache, &bytes);
                    return Some(bytes.to_vec());
                }
                return None;
            }
            Err(_) if attempt < 2 => tokio::time::sleep(std::time::Duration::from_secs(2)).await,
            Err(_) => return None,
        }
    }
    None
}

pub fn load(env: &Env, id: &str, size: Size, then: impl FnOnce(Option<gdk::Texture>) + 'static) {
    if let Some(hit) = cached(id, size) {
        then(Some(hit));
        return;
    }
    let k = key(id, size);
    let first = WAITING.with(|w| {
        let mut w = w.borrow_mut();
        let list = w.entry(k.clone()).or_default();
        list.push(Box::new(then));
        list.len() == 1
    });
    if !first {
        return;
    }
    let kept: PathBuf = env.app.paths.artwork.join(format!("{}@{}.jpg", safe(id), size as i32));
    let cache: PathBuf = env
        .app
        .paths
        .caches
        .join("Artwork")
        .join(format!("{}@{}", safe(id), size as i32));
    let remote = env.app.cover_url(id, size as u32);
    let id = id.to_string();
    env.load(
        async move {
            let bytes = fetch(&id, kept, cache, remote).await;
            bytes.and_then(|b| gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(b)).ok())
        },
        move |texture| {
            if let Some(t) = &texture {
                let bytes = t.width().max(0) as usize * t.height().max(0) as usize * 4;
                MEMORY.with(|m| m.borrow_mut().insert(k.clone(), t.clone(), bytes));
            }
            let waiting = WAITING.with(|w| w.borrow_mut().remove(&k)).unwrap_or_default();
            for f in waiting {
                f(texture.clone());
            }
        },
    );
}

/// A cover from a full URL (the catalog's own, not the server's), decoded off the main
/// thread and handed to `then`; nothing is kept, being someone else's picture.
pub fn load_url(env: &Env, url: &str, then: impl FnOnce(Option<gdk::Texture>) + 'static) {
    let url = url.to_string();
    env.load(
        async move {
            let response = http().get(&url).send().await.ok()?;
            let bytes = response.bytes().await.ok()?;
            gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(bytes)).ok()
        },
        then,
    );
}

pub fn pixels(texture: &gdk::Texture) -> Cover {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let rows = bytes.chunks(stride).take(height);
    Cover {
        straight_rgba: rows.flat_map(|row| &row[..width * 4]).copied().collect(),
        width: width as u32,
        height: height as u32,
    }
}

pub fn monogram(text: &str) -> String {
    text.split(' ')
        .filter(|w| !w.is_empty())
        .take(2)
        .filter_map(|w| w.chars().next())
        .collect::<String>()
        .to_uppercase()
}

#[derive(Clone)]
pub struct ArtworkView {
    pub root: gtk::Overlay,
    image: Option<gtk::Image>,
    picture: Option<gtk::Picture>,
    monogram: gtk::Label,
    icon: gtk::Image,
    points: i32,
    token: Rc<std::cell::Cell<u64>>,
}

impl ArtworkView {
    pub fn new(side: Option<i32>, shape: Shape) -> Self {
        let monogram = gtk::Label::new(None);
        monogram.add_css_class("monogram");
        monogram.set_xalign(0.5);
        monogram.set_halign(gtk::Align::Center);
        monogram.set_valign(gtk::Align::Center);
        let icon = gtk::Image::from_icon_name("audio-x-generic-symbolic");
        icon.set_pixel_size((side.unwrap_or(64) / 3).max(16));
        icon.set_opacity(0.4);
        icon.set_halign(gtk::Align::Center);
        icon.set_valign(gtk::Align::Center);
        let placeholder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        placeholder.add_css_class("artwork-placeholder");
        let centre = gtk::Overlay::new();
        centre.set_child(Some(&placeholder));
        centre.add_overlay(&icon);
        centre.add_overlay(&monogram);
        let root = gtk::Overlay::new();
        root.set_child(Some(&centre));
        let (image, picture) = match side {
            Some(side) => {
                let image = gtk::Image::new();
                image.set_pixel_size(side);
                root.add_overlay(&image);
                (Some(image), None)
            }
            None => {
                let picture = gtk::Picture::new();
                picture.set_content_fit(gtk::ContentFit::Cover);
                root.add_overlay(&picture);
                (None, Some(picture))
            }
        };
        root.set_overflow(gtk::Overflow::Hidden);
        root.add_css_class("artwork");
        match shape {
            Shape::Thumb => root.add_css_class("thumb"),
            Shape::Card => {}
            Shape::Player => root.add_css_class("player"),
            Shape::Round => root.add_css_class("round"),
        }
        let points = side.map(|s| ((s as f64 * 0.32) as i32).max(9)).unwrap_or(24);
        if let Some(side) = side {
            root.set_size_request(side, side);
            root.set_halign(gtk::Align::Center);
            root.set_valign(gtk::Align::Center);
        }
        ArtworkView {
            root,
            image,
            picture,
            monogram,
            icon,
            points,
            token: Rc::new(std::cell::Cell::new(0)),
        }
    }

    fn set(&self, texture: Option<&gdk::Texture>) {
        if let Some(image) = &self.image {
            match texture {
                Some(t) => image.set_paintable(Some(t)),
                None => image.clear(),
            }
        }
        if let Some(picture) = &self.picture {
            picture.set_paintable(texture);
        }
    }

    fn set_fallback(&self, text: &str) {
        let letters = monogram(text);
        if letters.is_empty() {
            self.monogram.set_markup("");
        } else {
            self.monogram.set_markup(&format!(
                "<span size=\"{}\">{}</span>",
                self.points * 1024,
                gtk::glib::markup_escape_text(&letters)
            ));
        }
        self.icon.set_visible(letters.is_empty());
    }

    pub fn show_playlist(&self, env: &Env, cover_art: Option<&str>, playlist_id: &str, size: Size, fallback: &str) {
        if let Some(custom) = crate::playlist_artwork::image(env, playlist_id) {
            self.token.set(self.token.get() + 1);
            self.set_fallback(fallback);
            self.set(Some(&custom));
            return;
        }
        self.show(env, cover_art, size, fallback);
    }

    /// A cover from a fetch of its own — a show's poster, a radar cover the service
    /// sends with its own token: the bytes decoded off the main thread and drawn.
    /// Nothing kept, as Swift's `showRemote` keeps nothing: every visit asks again.
    /// (Swift: `ArtworkView.showRemote`.)
    pub fn show_remote(
        &self,
        env: &Env,
        fallback: &str,
        work: impl std::future::Future<Output = Option<Vec<u8>>> + Send + 'static,
    ) {
        let token = self.token.get() + 1;
        self.token.set(token);
        self.set_fallback(fallback);
        self.set(None);
        let me = self.clone();
        env.load(
            async move {
                let bytes = work.await;
                bytes.and_then(|b| gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(b)).ok())
            },
            move |texture| {
                if me.token.get() == token {
                    me.set(texture.as_ref());
                }
            },
        );
    }

    pub fn show(&self, env: &Env, cover_art: Option<&str>, size: Size, fallback: &str) {
        let token = self.token.get() + 1;
        self.token.set(token);
        self.set_fallback(fallback);
        let Some(id) = cover_art else {
            self.set(None);
            return;
        };
        if let Some(hit) = cached(id, size) {
            self.set(Some(&hit));
            return;
        }
        self.set(None);
        let me = self.clone();
        load(env, id, size, move |texture| {
            if me.token.get() == token {
                me.set(texture.as_ref());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_covers_stay_within_their_budget_dropping_the_least_recently_drawn() {
        let mut kept = Budgeted::new(10);
        kept.insert("a".into(), "cover a", 4);
        kept.insert("b".into(), "cover b", 4);
        assert_eq!(kept.get("a"), Some("cover a"));
        kept.insert("c".into(), "cover c", 4);
        assert_eq!(kept.get("b"), None);
        assert_eq!(kept.get("a"), Some("cover a"));
        assert_eq!(kept.get("c"), Some("cover c"));
        assert_eq!(kept.total, 8);
    }
}
