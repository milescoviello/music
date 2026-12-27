use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::ObjectSubclassIsExt;
use music_engine::audio_settings::AudioSettings;
use music_engine::models::RepeatMode;
use music_engine::shown_song::ShownSong;
use music_pictures::face::{Action, Face, Now, Picture, Piece, Queue, QueuedSong, Space, Touch};
use music_player::sample_buffer;

use crate::artwork::{self, Size};
use crate::env::Env;
use crate::lettering::PangoLettering;

const LINES_A_NOTCH: f32 = 3.0;
const SHORTEST_FRAME: Duration = Duration::from_micros(16_000);
/// Long enough for a record to run down and a needle to fall; nothing is drawn after that.
const STILL_FOR: Duration = Duration::from_secs(2);
/// A skin takes about 100 ms to draw at a new size: until the window stops changing, the drawings there are
/// stretched.
const RESIZED_FOR: Duration = Duration::from_millis(150);

pub trait WindowActs {
    fn act(&self, action: Action, drag: &gtk::GestureDrag);
    fn face_is(&self, size: (f32, f32));
}

type Asked = Rc<dyn Fn(Action, (f64, f64))>;

#[derive(Default)]
struct Drawn {
    size: Cell<(u32, u32)>,
    wanted: Cell<((u32, u32), i64)>,
}

impl Drawn {
    fn size(&self, canvas: (u32, u32), at: i64) -> (u32, u32) {
        if self.wanted.get().0 != canvas {
            self.wanted.set((canvas, at));
        }
        let is_settled = at - self.wanted.get().1 > RESIZED_FOR.as_micros() as i64;
        if is_settled || self.size.get() == (0, 0) {
            self.size.set(canvas);
        }
        self.size.get()
    }
}

pub struct FaceView {
    pub area: FaceArea,
    behind: Option<FaceArea>,
    drawn: Drawn,
    drawn_behind: Drawn,
    env: Env,
    face: RefCell<Option<Box<dyn Face>>>,
    cover_size: Size,
    cover: RefCell<Option<String>>,
    samples: RefCell<Vec<f32>>,
    queue: RefCell<Arc<Queue>>,
    queue_seen: Cell<Option<(u64, usize)>>,
    song: RefCell<ShownSong>,
    window: RefCell<Option<Rc<dyn WindowActs>>>,
    asked: RefCell<Option<Asked>>,
    is_running: Cell<bool>,
    last_frame: Cell<Option<i64>>,
    still_since: Cell<Option<i64>>,
}

impl FaceView {
    pub fn new(env: &Env, cover_size: Size) -> Rc<FaceView> {
        FaceView::over(env, cover_size, None)
    }

    pub fn over(env: &Env, cover_size: Size, behind: Option<&FaceArea>) -> Rc<FaceView> {
        let area: FaceArea = glib::Object::new();
        area.set_hexpand(true);
        area.set_vexpand(true);
        let view = Rc::new(FaceView {
            area: area.clone(),
            behind: behind.cloned(),
            drawn: Drawn::default(),
            drawn_behind: Drawn::default(),
            env: env.clone(),
            face: RefCell::new(None),
            cover_size,
            cover: RefCell::new(None),
            samples: RefCell::new(vec![0.0; sample_buffer::CAPACITY]),
            queue: RefCell::default(),
            queue_seen: Cell::new(None),
            song: RefCell::default(),
            window: RefCell::new(None),
            asked: RefCell::new(None),
            is_running: Cell::new(false),
            last_frame: Cell::new(None),
            still_since: Cell::new(None),
        });
        crate::reactive::keep(&area, view.clone());
        let weak = Rc::downgrade(&view);
        area.connect_map(move |_| {
            if let Some(view) = weak.upgrade() {
                let buffer = view.env.spectrum_buffer.clone();
                view.env.command(move |p| p.set_spectrum_sink(Some(buffer)));
            }
            run(&weak);
        });
        for area in [Some(&area), behind].into_iter().flatten() {
            let weak = Rc::downgrade(&view);
            *area.imp().on_resize.borrow_mut() = Some(Box::new(move || run(&weak)));
        }
        let weak = Rc::downgrade(&view);
        env.playback.watch(&area, move |_, _| {
            if let Some(view) = weak.upgrade() {
                view.follow_cover();
                view.follow_queue();
            }
            run(&weak);
        });
        view.follow_touches();
        view
    }

    pub fn show(self: &Rc<Self>, face: Option<Box<dyn Face>>) {
        *self.face.borrow_mut() = face;
        *self.cover.borrow_mut() = None;
        self.follow_cover();
        run(&Rc::downgrade(self));
    }

    pub fn has_face(&self) -> bool {
        self.face.borrow().is_some()
    }

    fn follow_cover(self: &Rc<Self>) {
        let song = self.env.playback.with(|s| s.current.clone());
        let cover = song.and_then(|song| song.cover_art);
        if self.face.borrow().is_none() || *self.cover.borrow() == cover {
            return;
        }
        *self.cover.borrow_mut() = cover.clone();
        let Some(id) = cover else {
            self.set_cover(None);
            return;
        };
        let weak = Rc::downgrade(self);
        artwork::load(&self.env, &id.clone(), self.cover_size, move |texture| {
            let Some(view) = weak.upgrade() else { return };
            if view.cover.borrow().as_deref() == Some(id.as_str()) {
                view.set_cover(texture);
            }
        });
    }

    fn set_cover(self: &Rc<Self>, texture: Option<gdk::Texture>) {
        if let Some(face) = self.face.borrow_mut().as_mut() {
            face.set_cover(texture.map(|texture| artwork::pixels(&texture)));
        }
        run(&Rc::downgrade(self));
    }

    pub fn when_asked(&self, asked: impl Fn(Action, (f64, f64)) + 'static) {
        *self.asked.borrow_mut() = Some(Rc::new(asked));
    }

    pub fn stand_in_window(self: &Rc<Self>, window: Rc<dyn WindowActs>) {
        *self.window.borrow_mut() = Some(window);
        self.follow_queue();
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |_, _, lines| {
            if let Some(view) = weak.upgrade() {
                let now = view.now();
                if let Some(face) = view.face.borrow_mut().as_mut() {
                    face.scroll(&now, lines as f32 * LINES_A_NOTCH);
                }
                run(&weak);
            }
            glib::Propagation::Stop
        });
        self.area.add_controller(scroll);
    }

    fn follow_queue(&self) {
        let seen = self.env.playback.with(|state| (state.queue_version, state.position));
        if self.window.borrow().is_none() || self.queue_seen.replace(Some(seen)) == Some(seen) {
            return;
        }
        let queue = self.env.engine.ask(|engine| {
            let queue = engine.playback.queue();
            let songs = queue.order.iter().filter_map(|index| queue.tracks.get(*index));
            Queue {
                at: queue.position,
                songs: songs
                    .map(|song| QueuedSong {
                        title: song.title.clone(),
                        artist: song.artist.clone().unwrap_or_default(),
                        seconds: song.duration.unwrap_or(0) as f64,
                    })
                    .collect(),
            }
        });
        *self.queue.borrow_mut() = Arc::new(queue.unwrap_or_default());
    }

    fn now(&self) -> Now {
        let (mut sample_rate, mut levels) = (48_000.0, [0.0; 2]);
        let mut bands = None;
        if let Ok(mut buffer) = self.env.spectrum_buffer.lock() {
            buffer.snapshot(&mut self.samples.borrow_mut());
            (sample_rate, levels) = (buffer.sample_rate, buffer.levels());
            if let Some(afar) = buffer.watch() {
                (bands, levels) = (Some(afar.bands.to_vec()), afar.levels);
            }
        }
        self.env.playback.with(|state| {
            let song = state.current.as_ref();
            let mut shown = self.song.borrow_mut();
            if self.window.borrow().is_none() {
                shown.follow(&self.env.app, song);
            }
            Now {
                title: song.map(|song| song.title.clone()).unwrap_or_default(),
                artist: song.and_then(|song| song.artist.clone()).unwrap_or_default(),
                album: song.and_then(|song| song.album.clone()).unwrap_or_default(),
                elapsed: self.env.elapsed_now().min(state.duration),
                duration: state.duration,
                is_playing: state.is_playing,
                volume: self.env.volume.get(),
                is_shuffled: state.is_shuffled,
                repeats: state.repeat != RepeatMode::Off,
                kilobits: song.and_then(|song| song.bit_rate).unwrap_or(0).max(0) as u32,
                kilohertz: song.and_then(|song| song.sampling_rate).unwrap_or(0).max(0) as u32 / 1_000,
                is_stereo: song.is_some_and(|song| song.channel_count != Some(1)),
                queue: self.queue.borrow().clone(),
                has_equalizer: self.env.app.audio.state().equalizer,
                samples: self.samples.borrow().clone(),
                levels,
                bands,
                waveform: shown.waveform.clone(),
                format: shown.format.clone(),
                sample_rate,
            }
        })
    }

    fn frame(&self, at: i64) -> glib::ControlFlow {
        let since = self.last_frame.get().map_or(0, |last| at - last);
        if since > 0 && since < SHORTEST_FRAME.as_micros() as i64 {
            return glib::ControlFlow::Continue;
        }
        self.last_frame.set(Some(at));
        let mut face = self.face.borrow_mut();
        let canvas = self.area.canvas();
        let (Some(face), Some(canvas)) = (face.as_mut(), canvas) else {
            return glib::ControlFlow::Break;
        };
        let now = self.now();
        let size = if self.window.borrow().is_some() {
            canvas
        } else {
            self.drawn.size(canvas, at)
        };
        let mut pieces = face.pieces(&now, since as f64 / 1e6, Space::plain(size.0, size.1), &PangoLettering);
        pieces.iter_mut().for_each(|piece| fit_to(piece, size, canvas));
        let is_apart = self.behind.is_some();
        let behind = self.behind.as_ref().unwrap_or(&self.area);
        let mut is_new = false;
        if let Some(whole) = behind.canvas() {
            let size = self.drawn_behind.size(whole, at);
            let piece = face.behind(size.0, size.1).map(|mut piece| {
                let (across, down) = (whole.0 as f32 / size.0 as f32, whole.1 as f32 / size.1 as f32);
                piece.place = [across, 0.0, 0.0, down, 0.0, 0.0];
                piece
            });
            if is_apart {
                is_new = behind.show(piece.into_iter().collect());
            } else {
                pieces.splice(0..0, piece);
            }
        }
        if self.area.show(pieces) || is_new || now.is_playing {
            self.still_since.set(None);
            return glib::ControlFlow::Continue;
        }
        let still_since = self.still_since.get().unwrap_or(at);
        self.still_since.set(Some(still_since));
        if at - still_since > STILL_FOR.as_micros() as i64 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    }

    fn follow_touches(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |drag, x, y| touch(&weak, drag, (x, y), Touch::Began));
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |drag, x, y| touch(&weak, drag, moved(drag, x, y), Touch::Moved));
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |drag, x, y| touch(&weak, drag, moved(drag, x, y), Touch::Ended));
        self.area.add_controller(drag);
    }

    pub fn act(&self, action: Action) {
        let env = &self.env;
        match action {
            Action::PlayPause => env.command(|p| p.toggle_play_pause()),
            Action::Play => env.command(|p| p.play(false)),
            Action::Pause | Action::Stop => env.command(|p| p.pause()),
            Action::Next => env.command(|p| p.next()),
            Action::Previous => env.command(|p| p.previous()),
            Action::Shuffle => env.command(|p| p.toggle_shuffle()),
            Action::Repeat => env.command(|p| p.cycle_repeat()),
            Action::PlayAt(index) => env.command(move |p| p.jump(index)),
            Action::Equalizer => {
                let is_on = env.app.audio.state().equalizer;
                AudioSettings::set_equalizer(&env.app, !is_on);
            }
            Action::MoveWindow
            | Action::Minimize
            | Action::Leave
            | Action::Menu
            | Action::Queue
            | Action::Lyrics
            | Action::Output => {}
            Action::Seek(position) => {
                let to = position * env.playback.with(|state| state.duration);
                env.command(move |p| p.seek(to));
            }
            Action::Volume(level) => match env.remote.as_ref().and_then(|r| r.session()) {
                Some(session) => session.set_volume(level),
                None => env.set_volume(level),
            },
        }
    }
}

fn fit_to(piece: &mut Piece, drawn: (u32, u32), canvas: (u32, u32)) {
    if drawn == canvas {
        return;
    }
    let sides = |(width, height): (u32, u32)| (width as f32, height as f32);
    let ((from_width, from_height), (width, height)) = (sides(drawn), sides(canvas));
    let scale = (width / from_width).min(height / from_height);
    piece.place.iter_mut().for_each(|part| *part *= scale);
    piece.place[4] += (width - from_width * scale) / 2.0;
    piece.place[5] += (height - from_height * scale) / 2.0;
}

fn moved(drag: &gtk::GestureDrag, x: f64, y: f64) -> (f64, f64) {
    let (from_x, from_y) = drag.start_point().unwrap_or_default();
    (from_x + x, from_y + y)
}

fn touch(view: &Weak<FaceView>, drag: &gtk::GestureDrag, (x, y): (f64, f64), touch: Touch) {
    let Some(this) = view.upgrade() else { return };
    let now = this.now();
    let action = this.face.borrow_mut().as_mut().and_then(|face| {
        let scale = this.area.pixels_a_point();
        face.touch(&now, ((x * scale) as f32, (y * scale) as f32), touch)
    });
    let window = this.window.borrow().clone();
    if let Some(window) = &window
        && let Some(size) = this.face.borrow().as_ref().map(|face| face.size())
    {
        window.face_is(size);
    }
    if let Some(action) = action {
        this.act(action);
        if let Some(window) = window {
            window.act(action, drag);
        }
        let asked = this.asked.borrow().clone();
        if let Some(asked) = asked {
            asked(action, (x, y));
        }
    }
    run(view);
}

fn run(view: &Weak<FaceView>) {
    let Some(this) = view.upgrade() else { return };
    this.still_since.set(None);
    if this.is_running.get() || !this.area.is_mapped() || this.face.borrow().is_none() {
        return;
    }
    this.is_running.set(true);
    this.last_frame.set(None);
    let weak = view.clone();
    this.area.add_tick_callback(move |area, clock| {
        let Some(view) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        let flow = if area.is_mapped() {
            view.frame(clock.frame_time())
        } else {
            glib::ControlFlow::Break
        };
        view.is_running.set(flow == glib::ControlFlow::Continue);
        flow
    });
}

glib::wrapper! {
    pub struct FaceArea(ObjectSubclass<drawn::FaceArea>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FaceArea {
    fn pixels_a_point(&self) -> f64 {
        let surface = self.native().and_then(|native| native.surface());
        surface.map_or(1.0, |surface| surface.scale())
    }

    fn canvas(&self) -> Option<(u32, u32)> {
        let scale = self.pixels_a_point();
        let pixels = |points: i32| (points as f64 * scale).round() as u32;
        let canvas = (pixels(self.width()), pixels(self.height()));
        (canvas.0 > 0 && canvas.1 > 0).then_some(canvas)
    }

    fn show(&self, pieces: Vec<Piece>) -> bool {
        let is_new = self.imp().show(pieces);
        if is_new {
            self.queue_draw();
        }
        is_new
    }
}

struct Shared(Arc<Picture>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0.premultiplied_rgba
    }
}

mod drawn {
    use std::collections::HashMap;

    use gtk4::subclass::prelude::*;
    use gtk4::{graphene, gsk};

    use super::*;

    #[derive(Default)]
    pub struct FaceArea {
        pieces: RefCell<Vec<Piece>>,
        textures: RefCell<HashMap<u64, gdk::MemoryTexture>>,
        pub(super) on_resize: RefCell<Option<Box<dyn Fn()>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FaceArea {
        const NAME: &'static str = "SonicFaceArea";
        type Type = super::FaceArea;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FaceArea {}

    impl WidgetImpl for FaceArea {
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            if let Some(on_resize) = self.on_resize.borrow().as_ref() {
                on_resize();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let to_points = 1.0 / widget.pixels_a_point() as f32;
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            snapshot.push_clip(&graphene::Rect::new(0.0, 0.0, width, height));
            snapshot.scale(to_points, to_points);
            let textures = self.textures.borrow();
            for piece in self.pieces.borrow().iter() {
                let Some(texture) = textures.get(&piece.key) else {
                    continue;
                };
                let [xx, yx, xy, yy, x, y] = piece.place;
                snapshot.save();
                snapshot.translate(&graphene::Point::new(x, y));
                let across = xx.hypot(yx);
                snapshot.rotate(yx.atan2(xx).to_degrees());
                snapshot.scale(across, (xx * yy - xy * yx) / across);
                if piece.opacity < 1.0 {
                    snapshot.push_opacity(piece.opacity as f64);
                }
                let picture = &piece.picture;
                let area = graphene::Rect::new(0.0, 0.0, picture.width as f32, picture.height as f32);
                let filter = if piece.is_pixel_art {
                    gsk::ScalingFilter::Nearest
                } else {
                    gsk::ScalingFilter::Linear
                };
                snapshot.append_scaled_texture(texture, filter, &area);
                if piece.opacity < 1.0 {
                    snapshot.pop();
                }
                snapshot.restore();
            }
            snapshot.pop();
        }
    }

    impl FaceArea {
        pub(super) fn show(&self, pieces: Vec<Piece>) -> bool {
            let is_same = |(a, b): (&Piece, &Piece)| a.key == b.key && a.place == b.place && a.opacity == b.opacity;
            let mut shown = self.pieces.borrow_mut();
            if shown.len() == pieces.len() && shown.iter().zip(&pieces).all(is_same) {
                return false;
            }
            let mut textures = self.textures.borrow_mut();
            textures.retain(|key, _| pieces.iter().any(|piece| piece.key == *key));
            for piece in &pieces {
                textures.entry(piece.key).or_insert_with(|| texture(&piece.picture));
            }
            *shown = pieces;
            true
        }
    }

    fn texture(picture: &Arc<Picture>) -> gdk::MemoryTexture {
        gdk::MemoryTexture::new(
            picture.width as i32,
            picture.height as i32,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &glib::Bytes::from_owned(Shared(picture.clone())),
            picture.width as usize * 4,
        )
    }
}
