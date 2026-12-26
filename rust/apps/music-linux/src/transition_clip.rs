use std::path::{Path, PathBuf};
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::prelude::*;
use music_core::models::Song;
use music_engine::app::App;
use music_engine::transition_clip::{self, Which};
use music_pictures::clip::{ClipPicture, Cover, FRAMES_PER_SECOND, SIDE, Side};
use music_player::movie::{self, Movie};

use crate::artwork::{self, Size};
use crate::env::Env;
use crate::lettering::PangoLettering;
use crate::menus::{self, Item};

pub fn menu(env: &Env) -> Item {
    let title = "Share a Transition".to_string();
    let pairs = env
        .engine
        .ask(|e| (e.playback.last_transition(), e.playback.coming_transition()));
    let (last, coming) = pairs.unwrap_or_default();
    let choices: Vec<Item> = [(Which::Last, last), (Which::Coming, coming)]
        .into_iter()
        .filter_map(|(which, pair)| {
            let (from, into) = pair?;
            let when = match which {
                Which::Last => "Last",
                Which::Coming => "Next",
            };
            let label = format!("{when}: {} into {}", from.title, into.title);
            let env = env.clone();
            Some(menus::action(&label, move || save(&env, &from, &into)))
        })
        .collect();
    if choices.is_empty() {
        return Item::Disabled(title);
    }
    Item::Submenu(title, vec![choices])
}

fn save(env: &Env, from: &Song, into: &Song) {
    let dialog = gtk::FileDialog::new();
    dialog.set_title("Save the Transition");
    dialog.set_initial_name(Some(&file_name(from, into)));
    let (env, from, into) = (env.clone(), from.clone(), into.clone());
    dialog.save(
        crate::dialogs::window().as_ref(),
        gtk::gio::Cancellable::NONE,
        move |chosen| {
            if let Some(path) = chosen.ok().and_then(|file| file.path()) {
                make(&env, from, into, path);
            }
        },
    );
}

fn file_name(from: &Song, into: &Song) -> String {
    let name = format!("{} into {}.mp4", from.title, into.title);
    name.replace(['/', '\0'], "-").trim_start_matches('.').to_string()
}

fn make(env: &Env, from: Song, into: Song, path: PathBuf) {
    env.toast("Making the video\u{2026}");
    let e = env.clone();
    let cover_ids = [from.cover_art.clone(), into.cover_art.clone()];
    covers(env, cover_ids, move |covers| {
        let app = e.app.clone();
        let saved = path.clone();
        e.clone().load(
            async move {
                tokio::task::spawn_blocking(move || write(&app, [from, into], covers, &path))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
            move |made| match made {
                Ok(()) => {
                    let name = saved.file_name().unwrap_or_default().to_string_lossy();
                    e.toast(&format!("Saved \u{201c}{name}\u{201d}"));
                }
                Err(why) => e.toast(&format!("No video was made: {why}")),
            },
        );
    });
}

fn covers(env: &Env, ids: [Option<String>; 2], then: impl FnOnce([Option<Cover>; 2]) + 'static) {
    let [from, into] = ids;
    let e = env.clone();
    cover(env, from, move |from| {
        cover(&e, into, move |into| then([from, into]));
    });
}

fn cover(env: &Env, id: Option<String>, then: impl FnOnce(Option<Cover>) + 'static) {
    let Some(id) = id else {
        return then(None);
    };
    artwork::load(env, &id, Size::Full, move |texture| {
        then(texture.map(|t| artwork::pixels(&t)))
    });
}

fn write(app: &Arc<App>, [from, into]: [Song; 2], covers: [Option<Cover>; 2], path: &Path) -> Result<(), String> {
    let recording = transition_clip::record(app, from, into)?;
    let [from_cover, into_cover] = covers;
    let side = |song: &'_ Song, cover| Side {
        title: song.title.clone(),
        artist: song.artist.clone().unwrap_or_default(),
        cover,
    };
    let sides = [side(&recording.from, from_cover), side(&recording.into, into_cover)];
    let picture = ClipPicture::new(sides, &recording.caption, &recording.sound, &PangoLettering)
        .ok_or("the picture could not be drawn")?;
    let movie = Movie {
        sound: &recording.sound,
        side: SIDE,
        frames: picture.frames(),
        frames_per_second: FRAMES_PER_SECOND,
    };
    movie::write(path, &movie, &|index| picture.opaque_rgba(index))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_cannot_leave_the_folder_or_hide_the_file() {
        let song = |title: &str| Song {
            title: title.into(),
            ..Song::default()
        };
        assert_eq!(file_name(&song("..A/B"), &song("C")), "A-B into C.mp4");
    }
}
