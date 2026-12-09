//! A playlist's own cover, chosen on this computer: the server has no way to take one. Kept
//! as `playlist-<id>.jpg` in the artwork folder, square and at most 1024 pixels, as Swift kept
//! it. (Swift: `PlaylistArtwork`.)

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gdk_pixbuf::{self, Pixbuf};
use gtk4::prelude::*;

use crate::env::Env;

const SIDE: i32 = 1024;

fn path(env: &Env, playlist_id: &str) -> std::path::PathBuf {
    env.app
        .paths
        .artwork
        .join(format!("playlist-{}.jpg", playlist_id.replace('/', "_")))
}

pub fn image(env: &Env, playlist_id: &str) -> Option<gdk::Texture> {
    let p = path(env, playlist_id);
    if !p.exists() {
        return None;
    }
    gdk::Texture::from_filename(&p).ok()
}

pub fn has_custom(env: &Env, playlist_id: &str) -> bool {
    path(env, playlist_id).exists()
}

pub fn set_image(env: &Env, data: &[u8], playlist_id: &str) {
    let Some(jpeg) = squared_jpeg(data) else {
        return;
    };
    let p = path(env, playlist_id);
    let _ = std::fs::create_dir_all(&env.app.paths.artwork);
    let temporary = p.with_extension("jpg.new");
    if std::fs::write(&temporary, jpeg).is_ok() && std::fs::rename(&temporary, &p).is_ok() {
        env.hub.update(|h| h.playlist_artwork += 1);
    }
}

pub fn remove(env: &Env, playlist_id: &str) {
    let _ = std::fs::remove_file(path(env, playlist_id));
    env.hub.update(|h| h.playlist_artwork += 1);
}

fn squared_jpeg(data: &[u8]) -> Option<Vec<u8>> {
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader.write(data).ok()?;
    loader.close().ok()?;
    let loaded = loader.pixbuf()?;
    let upright = loaded.apply_embedded_orientation()?;
    let (width, height) = (upright.width(), upright.height());
    let shortest = width.min(height);
    if shortest <= 0 {
        return None;
    }
    let square = upright.new_subpixbuf((width - shortest) / 2, (height - shortest) / 2, shortest, shortest);
    let target = shortest.min(SIDE);
    let scaled: Pixbuf = square.scale_simple(target, target, gdk_pixbuf::InterpType::Bilinear)?;
    scaled.save_to_bufferv("jpeg", &[("quality", "85")]).ok()
}

/// An image file chosen to read. (Swift: `FilePicker.image`.)
pub fn pick_image(title: &str, picked: impl Fn(Vec<u8>) + 'static) {
    let dialog = gtk::FileDialog::new();
    dialog.set_title(title);
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Images"));
    filter.add_mime_type("image/*");
    dialog.set_default_filter(Some(&filter));
    dialog.open(
        crate::dialogs::window().as_ref(),
        gtk::gio::Cancellable::NONE,
        move |result| {
            let Ok(file) = result else { return };
            if let Ok((bytes, _)) = file.load_contents(gtk::gio::Cancellable::NONE) {
                picked(bytes.to_vec());
            }
        },
    );
}
