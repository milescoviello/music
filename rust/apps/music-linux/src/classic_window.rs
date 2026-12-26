use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use music_pictures::classic::Classic;
use music_pictures::face::Action;
use music_pictures::face::Face;

use crate::artwork::Size;
use crate::env::Env;
use crate::face_view::{FaceView, WindowActs};

const DOUBLE_KEY: &str = "classic.double";
const PLAYLIST_KEY: &str = "classic.playlist";
const MAIN_HEIGHT: f32 = 116.0;

thread_local! {
    static OPEN: RefCell<Option<Rc<ClassicWindow>>> = const { RefCell::new(None) };
}

struct ClassicWindow {
    env: Env,
    window: gtk::Window,
    view: Rc<FaceView>,
    behind: Option<gtk::Window>,
    is_double: Cell<bool>,
    face: Cell<(f32, f32)>,
}

pub fn open(env: &Env) {
    if let Some(open) = OPEN.with(|open| open.borrow().clone()) {
        open.window.present();
        return;
    }
    let behind = crate::dialogs::window();
    let window = gtk::Window::new();
    window.set_title(Some("Sonic"));
    window.set_decorated(false);
    window.set_resizable(false);
    if let Some(app) = behind.as_ref().and_then(|window| window.application()) {
        window.set_application(Some(&app));
    }
    let view = FaceView::new(env, Size::Thumb);
    window.set_child(Some(&view.area));
    let made = Rc::new(ClassicWindow {
        env: env.clone(),
        window,
        view,
        behind,
        is_double: Cell::new(env.app.settings.bool_or(DOUBLE_KEY, false)),
        face: Cell::new((0.0, 0.0)),
    });
    made.view.stand_in_window(made.clone());
    made.put_on(crate::skins::classic(env));
    made.follow_keys();
    let weak = Rc::downgrade(&made);
    made.window.connect_close_request(move |_| {
        close(&weak);
        glib::Propagation::Proceed
    });
    made.window.present();
    if let Some(behind) = &made.behind {
        behind.set_visible(false);
    }
    OPEN.with(|open| *open.borrow_mut() = Some(made));
}

pub fn wear(env: &Env) {
    if let Some(open) = OPEN.with(|open| open.borrow().clone()) {
        open.put_on(crate::skins::classic(env));
    }
}

fn close(window: &Weak<ClassicWindow>) {
    if let Some(this) = window.upgrade()
        && let Some(behind) = &this.behind
    {
        behind.present();
    }
    OPEN.with(|open| open.borrow_mut().take());
}

impl ClassicWindow {
    fn put_on(&self, mut face: Classic) {
        face.show_playlist(self.env.app.settings.bool_or(PLAYLIST_KEY, true));
        let size = face.size();
        self.view.show(Some(Box::new(face)));
        self.face_is(size);
    }

    fn resize(&self) {
        let scale = if self.is_double.get() { 2.0 } else { 1.0 };
        let (width, height) = self.face.get();
        self.view
            .area
            .set_size_request((width * scale) as i32, (height * scale) as i32);
        self.window.set_default_size(-1, -1);
    }

    fn follow_keys(self: &Rc<Self>) {
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, held| {
            let Some(this) = weak
                .upgrade()
                .filter(|_| !held.contains(gdk::ModifierType::CONTROL_MASK))
            else {
                return glib::Propagation::Proceed;
            };
            let action = match key.to_lower() {
                gdk::Key::z => Action::Previous,
                gdk::Key::x => Action::Play,
                gdk::Key::c | gdk::Key::space => Action::PlayPause,
                gdk::Key::v => Action::Stop,
                gdk::Key::b => Action::Next,
                gdk::Key::s => Action::Shuffle,
                gdk::Key::r => Action::Repeat,
                gdk::Key::d => {
                    this.is_double.set(!this.is_double.get());
                    this.env.app.settings.set(DOUBLE_KEY, this.is_double.get());
                    this.resize();
                    return glib::Propagation::Stop;
                }
                gdk::Key::Escape => {
                    this.window.close();
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            this.view.act(action);
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
    }

    fn follow_the_pointer(&self, drag: &gtk::GestureDrag) {
        let surface = self.window.surface();
        let toplevel = surface.and_then(|surface| surface.downcast::<gdk::Toplevel>().ok());
        let (Some(toplevel), Some(device), Some((x, y))) = (toplevel, drag.device(), drag.start_point()) else {
            return;
        };
        toplevel.begin_move(&device, drag.current_button() as i32, x, y, drag.current_event_time());
        drag.reset();
    }
}

impl WindowActs for ClassicWindow {
    fn act(&self, action: Action, drag: &gtk::GestureDrag) {
        match action {
            Action::MoveWindow => self.follow_the_pointer(drag),
            Action::Minimize => self.window.minimize(),
            Action::Leave => self.window.close(),
            _ => {}
        }
    }

    fn face_is(&self, size: (f32, f32)) {
        if self.face.replace(size) != size {
            self.env.app.settings.set(PLAYLIST_KEY, size.1 > MAIN_HEIGHT);
            self.resize();
        }
    }
}
