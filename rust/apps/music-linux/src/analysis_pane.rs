//! The player's Analysis mode: what the analysis found in the song playing. The whole song
//! as a timeline (spectrogram, sections, chords, beat grid; a click moves there), the
//! figures for tempo, key, loudness and sound, the curves, the tags, the sections and the
//! file. Every value is estimated from the audio, and the pane says so.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use music_core::analysis::{Analysis, Fetched, PITCH_CLASSES};
use music_core::models::Song;
use music_engine::track_analyses::TrackAnalyses;

use crate::env::Env;
use crate::seek_bar::clock;

pub(crate) mod charts;
mod facts;
mod zoom;

pub struct AnalysisPane {
    pub root: gtk::Stack,
    content: gtk::Box,
    status: adw::StatusPage,
    env: Env,
    song: RefCell<Option<Song>>,
    analysis: Rc<RefCell<Option<Rc<Analysis>>>>,
    image: Rc<RefCell<Option<cairo::ImageSurface>>>,
    position: Rc<Cell<f64>>,
    timeline: gtk::DrawingArea,
    /// Holds the timeline for the pane's whole life; put back in the content each time.
    frame: gtk::Frame,
    zoom: zoom::Zoom,
}

impl AnalysisPane {
    pub fn new(env: &Env) -> Rc<AnalysisPane> {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
        content.set_margin_start(18);
        content.set_margin_end(18);
        content.set_margin_top(18);
        content.set_margin_bottom(24);
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(960);
        clamp.set_child(Some(&content));
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_child(Some(&clamp));
        scroller.set_vexpand(true);
        scroller.set_hscrollbar_policy(gtk::PolicyType::Never);
        let status = adw::StatusPage::new();
        status.set_icon_name(Some("music-chart-symbolic"));
        let root = gtk::Stack::new();
        root.add_named(&scroller, Some("analysis"));
        root.add_named(&status, Some("status"));
        root.set_vexpand(true);

        let analysis: Rc<RefCell<Option<Rc<Analysis>>>> = Rc::new(RefCell::new(None));
        let image: Rc<RefCell<Option<cairo::ImageSurface>>> = Rc::new(RefCell::new(None));
        let position = Rc::new(Cell::new(0.0));
        let timeline = {
            let (a, i, p) = (analysis.clone(), image.clone(), position.clone());
            charts::area(220, move |cr, w, h| {
                if let Some(found) = a.borrow().as_ref() {
                    charts::timeline(cr, w, h, found, i.borrow().as_ref(), p.get());
                }
            })
        };
        timeline.add_css_class("analysis-timeline");
        timeline.set_cursor_from_name(Some("pointer"));
        let click = gtk::GestureClick::new();
        let (a, e) = (analysis.clone(), env.clone());
        click.connect_released(move |g, _, x, _| {
            let Some(widget) = g.widget() else { return };
            if let Some(found) = a.borrow().as_ref() {
                let target = charts::time_at(x, widget.width() as f64, found.duration);
                e.command(move |p| p.seek(target));
            }
        });
        timeline.add_controller(click);
        let labels = {
            let a = analysis.clone();
            charts::area(220, move |cr, _, h| {
                if let Some(found) = a.borrow().as_ref() {
                    let s = &found.spectrogram;
                    charts::frequency_labels(cr, (h * charts::SPECTRUM).floor(), s.low_hz as f64, s.high_hz as f64);
                }
            })
        };
        labels.set_hexpand(false);
        let zoom = zoom::Zoom::new(&timeline, &labels);
        let frame = gtk::Frame::new(None);
        frame.set_child(Some(&zoom.root));
        frame.add_css_class("analysis-frame");

        let pane = Rc::new(AnalysisPane {
            root,
            content,
            status,
            env: env.clone(),
            song: RefCell::new(None),
            analysis,
            image,
            position,
            timeline,
            frame,
            zoom,
        });
        pane.follow();
        pane
    }

    /// The song playing, its analysis when it comes, and the playhead.
    fn follow(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.env.playback.watch(&self.root, move |_, snap| {
            let Some(pane) = weak.upgrade() else { return };
            pane.position.set(snap.elapsed);
            pane.timeline.queue_draw();
            let id = snap.current.as_ref().map(|c| c.id.clone());
            let shown = pane.song.borrow().as_ref().map(|s| s.id.clone());
            if id != shown {
                *pane.song.borrow_mut() = snap.current.clone();
                pane.show_reading();
                if let Some(id) = &id {
                    TrackAnalyses::request(&pane.env.app, id);
                }
                pane.refresh();
            }
        });
        let weak = Rc::downgrade(self);
        let seen = Cell::new(u64::MAX);
        self.env.hub.watch(&self.root, move |_, hub| {
            if seen.replace(hub.track_analysis) != hub.track_analysis
                && let Some(pane) = weak.upgrade()
            {
                pane.refresh();
            }
        });
        // The playhead moves between the engine's answers while the song plays.
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            let Some(pane) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if pane.root.is_mapped() && pane.analysis.borrow().is_some() {
                let snap = pane.env.engine.snapshot();
                if snap.is_playing {
                    pane.position.set(snap.elapsed);
                    pane.timeline.queue_draw();
                }
            }
            glib::ControlFlow::Continue
        });
        let source = RefCell::new(Some(id));
        self.root.connect_destroy(move |_| {
            if let Some(id) = source.borrow_mut().take() {
                id.remove();
            }
        });
    }

    fn show_status(&self, title: &str, description: &str) {
        self.status.set_title(title);
        self.status.set_description(Some(description));
        self.root.set_visible_child_name("status");
    }

    fn show_reading(&self) {
        *self.analysis.borrow_mut() = None;
        *self.image.borrow_mut() = None;
        if self.song.borrow().is_some() {
            self.show_status("Reading the Analysis", "");
        } else {
            self.show_status("Nothing Playing", "Play a song to see what it is made of.");
        }
    }

    fn refresh(&self) {
        let Some(song) = self.song.borrow().clone() else { return };
        let app = &self.env.app;
        match app.track_analyses.get(&song.id).as_deref() {
            Some(Fetched::Server(found)) => self.show(&song, found, "Estimated from the audio"),
            Some(Fetched::Kept(found)) => self.show(
                &song,
                found,
                "Estimated from the audio · the copy kept on this computer, as the server can't be reached",
            ),
            Some(Fetched::Here(found)) => self.show(
                &song,
                found,
                "Estimated from the audio on this computer, as the server hasn't analysed it yet · no tags or voice",
            ),
            Some(Fetched::NotYet) => self.show_status(
                "Not Analysed Yet",
                "The music server hasn't reached this song yet. This computer analyses it as it plays; it shows here when done.",
            ),
            None if app.track_analyses.failed(&song.id) => self.show_status(
                "Can't Reach the Server",
                "The analysis comes from the music server, which isn't answering.",
            ),
            None => {}
        }
    }

    fn show(&self, song: &Song, found: &Analysis, caption: &str) {
        let same = self.analysis.borrow().as_ref().is_some_and(|a| **a == *found);
        if same {
            self.root.set_visible_child_name("analysis");
            return;
        }
        *self.image.borrow_mut() = charts::spectrogram_image(found);
        *self.analysis.borrow_mut() = Some(Rc::new(found.clone()));
        self.zoom.reset();
        while let Some(child) = self.content.first_child() {
            self.content.remove(&child);
        }
        let caption = gtk::Label::new(Some(caption));
        caption.add_css_class("dim-label");
        caption.add_css_class("caption");
        caption.set_xalign(0.0);
        caption.set_wrap(true);
        self.content.append(&caption);
        self.content.append(&self.frame);
        for group in facts::groups(song, found) {
            self.content.append(&group);
        }
        self.content.append(&self.charts(found));
        self.content.append(&facts::sections(&self.env, found));
        self.content.append(&self.more_like_this(song));
        self.root.set_visible_child_name("analysis");
        self.timeline.queue_draw();
    }

    /// The pitch classes, the energy over the song and where it changes.
    /// More like this, from the server: near in sound, then in tempo and key, each with why.
    /// Filled in when the answer comes.
    fn more_like_this(&self, song: &Song) -> gtk::Widget {
        let group = adw::PreferencesGroup::new();
        group.set_title("More Like This");
        group.set_description(Some("Near in sound, then in tempo and key"));
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        group.add(&holder);
        let (env, app, id) = (self.env.clone(), self.env.app.clone(), song.id.clone());
        self.env.load(
            async move { app.sonic.more_like_this(&app, &id, 12).await },
            move |found| {
                let Some(found) = found else {
                    let none = gtk::Label::new(Some("Nothing from the server for this song yet"));
                    none.add_css_class("dim-label");
                    none.set_xalign(0.0);
                    holder.append(&none);
                    return;
                };
                let songs: Vec<Song> = found.iter().map(|(s, _)| s.clone()).collect();
                let reasons: std::collections::HashMap<String, String> = found
                    .into_iter()
                    .map(|(s, why)| {
                        let shown: Vec<String> = why.into_iter().filter(|w| w != "a similar sound").collect();
                        (s.id, shown.join(" · "))
                    })
                    .collect();
                let trailing = move |s: &Song| reasons.get(&s.id).filter(|r| !r.is_empty()).cloned();
                holder.append(&crate::components::song_list(
                    &env,
                    &songs,
                    "More Like This",
                    crate::components::RowStyle::Artwork,
                    Some(&trailing),
                ));
            },
        );
        group.upcast()
    }

    fn charts(&self, found: &Analysis) -> gtk::Widget {
        let group = adw::PreferencesGroup::new();
        group.set_title("Over the Song");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let caption = |text: &str| {
            let l = gtk::Label::new(Some(text));
            l.add_css_class("dim-label");
            l.add_css_class("caption");
            l.set_xalign(0.0);
            l
        };
        let pitches = found.summary.pitch_classes.clone();
        column.append(&caption("How much each note sounds"));
        column.append(&charts::area(90, move |cr, w, h| {
            charts::bars(cr, w, h, &pitches, &PITCH_CLASSES)
        }));
        let energy = found.energy.clone();
        let floor = energy.values.iter().cloned().fold(f32::MAX, f32::min).max(-60.0);
        let top = energy.values.iter().cloned().fold(f32::MIN, f32::max);
        column.append(&caption(&format!(
            "Energy, {} to {}",
            clock(0.0),
            clock(found.duration)
        )));
        column.append(&charts::area(70, move |cr, w, h| {
            charts::curve(cr, w, h, &energy, floor, top)
        }));
        let novelty = found.novelty.clone();
        column.append(&caption("Where the music changes"));
        column.append(&charts::area(50, move |cr, w, h| {
            charts::curve(cr, w, h, &novelty, 0.0, 1.0)
        }));
        group.add(&column);
        group.upcast()
    }
}
