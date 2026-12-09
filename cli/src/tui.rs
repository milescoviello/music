//! The full-screen app: the desktop app's pages in tabs across the top, the player at the
//! bottom, every row's menu on `m` and every page's actions on `a`. Pages come from the
//! engine and are drawn as they come; the engine's events say when something changed, and
//! only then is anything asked again or drawn.

use crate::cli::{rows as page_rows, setting_text};
use crate::engine::Engine;
use crate::term::{self, Key, Rgb, Screen, Style};
use crate::text;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

// The app's own colours (`Style.swift`): the rose accent on its deep violet.
const ACCENT: Rgb = Rgb(0xff, 0x6b, 0x7c);
const ACCENT_BG: Rgb = Rgb(0xfa, 0x47, 0x5c);
const BAR: Rgb = Rgb(0x1d, 0x13, 0x3d);
const SELECTED: Rgb = Rgb(0x3b, 0x1f, 0x4e);
const DIM: Rgb = Rgb(0x9c, 0x92, 0xb4);
const TEXT: Rgb = Rgb(0xf2, 0xee, 0xf8);
const GOOD: Rgb = Rgb(0x66, 0xf2, 0xd9);

const TABS: [(&str, &str); 8] = [
    ("Home", "home"),
    ("Library", "library"),
    ("Search", "search"),
    ("Queue", "queue"),
    ("Now", "now"),
    ("Lyrics", "lyrics"),
    ("Devices", "devices"),
    ("Settings", "settings"),
];

enum Msg {
    Event(String, Value),
    Page {
        tab: usize,
        serial: u64,
        page: Result<Value, String>,
    },
    Done(Result<Value, String>),
    Menu {
        title: String,
        menu: Result<Value, String>,
    },
    Art(String, u32, Option<Vec<u8>>),
    Levels(Vec<f64>),
    EventsLost(String),
}

enum Job {
    Page { tab: usize, serial: u64, route: String },
    Act(Value),
    Menu { title: String, ask: Value },
    Art(String, u32),
}

struct View {
    route: String,
    page: Option<Value>,
    selected: usize,
    scroll: usize,
    serial: u64,
    loading: bool,
    error: Option<String>,
}

impl View {
    fn new(route: &str) -> View {
        View {
            route: route.to_string(),
            page: None,
            selected: 0,
            scroll: 0,
            serial: 0,
            loading: false,
            error: None,
        }
    }
}

enum Overlay {
    Menu {
        title: String,
        items: Vec<Value>,
        selected: usize,
    },
    Prompt {
        action: Value,
        label: String,
        text: String,
    },
    Confirm {
        action: Value,
        label: String,
    },
    Help,
}

struct Player {
    state: Value,
    at: Instant,
}

impl Player {
    fn elapsed(&self) -> f64 {
        let base = self.state["elapsed"].as_f64().unwrap_or(0.0);
        if self.state["isPlaying"].as_bool() == Some(true) && self.state["isBuffering"].as_bool() != Some(true) {
            let speed = self.state["speed"].as_f64().unwrap_or(1.0);
            (base + self.at.elapsed().as_secs_f64() * speed).min(self.state["duration"].as_f64().unwrap_or(f64::MAX))
        } else {
            base
        }
    }
    fn playing(&self) -> bool {
        self.state["isPlaying"].as_bool() == Some(true)
    }
    fn song_id(&self) -> String {
        self.state["song"]["id"].as_str().unwrap_or("").to_string()
    }
}

struct App {
    engine: Engine,
    tabs: Vec<Vec<View>>,
    tab: usize,
    serial: u64,
    overlay: Option<Overlay>,
    toast: Option<(String, Instant)>,
    player: Player,
    art: HashMap<String, Option<Vec<u8>>>,
    jobs: Sender<Job>,
    levels: Vec<f64>,
    spectrum: Option<Arc<AtomicBool>>,
    wake: RawFd,
    sender: Sender<Msg>,
    quit: bool,
    stop_engine: bool,
    events_ok: bool,
    /// Rows a page was drawn with, by line, for the mouse-free keys to move over.
    selectable: usize,
}

pub fn run(engine: Engine) -> crate::engine::Result<()> {
    let (sender, receiver) = channel::<Msg>();
    let mut pipe = [0i32; 2];
    unsafe {
        libc::pipe(pipe.as_mut_ptr());
        libc::fcntl(pipe[0], libc::F_SETFL, libc::O_NONBLOCK);
        libc::fcntl(pipe[1], libc::F_SETFL, libc::O_NONBLOCK);
    }
    let (wake_read, wake) = (pipe[0], pipe[1]);
    install_resize(wake);

    // The engine's events: hello, queue, state, changed.
    let follower = engine.clone();
    let events = sender.clone();
    std::thread::spawn(move || loop {
        let result = follower.follow("/v1/events", |name, data| {
            let ok = events.send(Msg::Event(name.to_string(), data)).is_ok();
            poke(wake);
            ok
        });
        let message = match result {
            Ok(()) => "the engine closed its events".to_string(),
            Err(e) => e.to_string(),
        };
        if events.send(Msg::EventsLost(message)).is_err() {
            return;
        }
        poke(wake);
        std::thread::sleep(Duration::from_secs(2));
    });

    // Two workers for the engine's requests, so a slow page never holds up a press.
    let (jobs, queue) = channel::<Job>();
    let queue = Arc::new(std::sync::Mutex::new(queue));
    for _ in 0..2 {
        let queue = queue.clone();
        let engine = engine.clone();
        let results = sender.clone();
        std::thread::spawn(move || loop {
            let job = match queue.lock().unwrap().recv() {
                Ok(job) => job,
                Err(_) => return,
            };
            let message = match job {
                Job::Page { tab, serial, route } => Msg::Page {
                    tab,
                    serial,
                    page: engine.page(&route).map_err(|e| e.to_string()),
                },
                Job::Act(action) => Msg::Done(engine.act(&action).map_err(|e| e.to_string())),
                Job::Menu { title, ask } => Msg::Menu {
                    title,
                    menu: engine.menu(&ask).map_err(|e| e.to_string()),
                },
                Job::Art(id, size) => Msg::Art(id.clone(), size, engine.art(&id, size)),
            };
            if results.send(message).is_err() {
                return;
            }
            poke(wake);
        });
    }

    let player = Player {
        state: engine.get("/v1/now").map(|v| v["state"].clone()).unwrap_or(Value::Null),
        at: Instant::now(),
    };
    let mut app = App {
        engine,
        tabs: TABS.iter().map(|(_, route)| vec![View::new(route)]).collect(),
        tab: 0,
        serial: 0,
        overlay: None,
        toast: None,
        player,
        art: HashMap::new(),
        jobs,
        levels: Vec::new(),
        spectrum: None,
        wake,
        sender,
        quit: false,
        stop_engine: false,
        events_ok: true,
        selectable: 0,
    };
    let _raw = term::Raw::enter().map_err(|e| crate::engine::Failure(format!("not a terminal: {e}")))?;
    let (w, h) = term::size();
    let mut screen = Screen::new(w, h);
    app.load(0);
    let mut out = std::io::stdout();
    loop {
        app.draw(&mut screen);
        let _ = screen.draw(&mut out);
        if app.quit {
            break;
        }
        let timeout = app.tick();
        let ready = term::wait(&[wake_read], timeout);
        if ready.contains(&0) {
            let mut bytes = term::read_stdin();
            // A lone Escape, or the start of a sequence still arriving.
            if bytes == [0x1b] && !term::wait(&[], 25).is_empty() {
                bytes.extend(term::read_stdin());
            }
            for key in term::decode(&bytes) {
                app.key(key);
            }
        }
        if ready.contains(&wake_read) {
            let mut sink = [0u8; 256];
            unsafe { while libc::read(wake_read, sink.as_mut_ptr() as *mut libc::c_void, sink.len()) > 0 {} }
            if RESIZED.swap(false, Ordering::SeqCst) {
                let (w, h) = term::size();
                screen.resize(w, h);
            }
        }
        app.drain(&receiver);
    }
    drop(_raw);
    if app.stop_engine && app.engine.headless {
        let _ = app.engine.command(json!({"action": "quit"}));
    }
    Ok(())
}

static RESIZED: AtomicBool = AtomicBool::new(false);
static mut WAKE: RawFd = -1;

fn install_resize(wake: RawFd) {
    extern "C" fn on_resize(_: libc::c_int) {
        RESIZED.store(true, Ordering::SeqCst);
        unsafe {
            let byte = 1u8;
            libc::write(WAKE, &byte as *const u8 as *const libc::c_void, 1);
        }
    }
    unsafe {
        WAKE = wake;
        libc::signal(libc::SIGWINCH, on_resize as *const () as libc::sighandler_t);
    }
}

fn poke(fd: RawFd) {
    let byte = 1u8;
    unsafe {
        libc::write(fd, &byte as *const u8 as *const libc::c_void, 1);
    }
}

fn s(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

impl App {
    fn view(&self) -> &View {
        self.tabs[self.tab].last().unwrap()
    }
    fn view_mut(&mut self) -> &mut View {
        self.tabs[self.tab].last_mut().unwrap()
    }

    /// Ask for the page on top of a tab.
    fn load(&mut self, tab: usize) {
        self.serial += 1;
        let serial = self.serial;
        let view = self.tabs[tab].last_mut().unwrap();
        if view.route == "spectrum" {
            return;
        }
        view.serial = serial;
        view.loading = true;
        let _ = self.jobs.send(Job::Page {
            tab,
            serial,
            route: view.route.clone(),
        });
    }

    fn open(&mut self, route: &str) {
        let route = route.trim_start_matches('/').to_string();
        // A tab's own page opens that tab.
        if let Some(index) = TABS.iter().position(|(_, r)| *r == route) {
            self.leave_view();
            self.tab = index;
            self.tabs[index].truncate(1);
            self.load(index);
            return;
        }
        self.leave_view();
        self.tabs[self.tab].push(View::new(&route));
        if route == "spectrum" {
            self.start_spectrum();
        } else {
            let tab = self.tab;
            self.load(tab);
        }
    }

    /// What leaving a page undoes: Rank Songs' no-skip, the spectrum's stream.
    fn leave_view(&mut self) {
        let route = self.view().route.clone();
        if route.starts_with("rank") {
            let _ = self.jobs.send(Job::Act(json!({"do": "rankDone"})));
        }
        if route == "spectrum" {
            if let Some(stop) = self.spectrum.take() {
                stop.store(true, Ordering::SeqCst);
            }
        }
    }

    fn back(&mut self) {
        if self.tabs[self.tab].len() > 1 {
            self.leave_view();
            self.tabs[self.tab].pop();
            let tab = self.tab;
            self.load(tab);
        }
    }

    fn start_spectrum(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        self.spectrum = Some(stop.clone());
        let engine = self.engine.clone();
        let sender = self.sender.clone();
        let wake = self.wake;
        std::thread::spawn(move || {
            let _ = engine.follow("/v1/local/spectrum", |_, data| {
                if stop.load(Ordering::SeqCst) {
                    return false;
                }
                let bands = data["bands"]
                    .as_array()
                    .map(|b| b.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_default();
                let ok = sender.send(Msg::Levels(bands)).is_ok();
                poke(wake);
                ok
            });
        });
    }

    fn say(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// How long to sleep: a beat while lyrics follow the song, a second while the bar's
    /// clock moves, for ever when nothing does.
    fn tick(&mut self) -> i32 {
        if let Some((_, at)) = &self.toast {
            if at.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            }
        }
        if !self.player.playing() {
            return if self.toast.is_some() { 1000 } else { -1 };
        }
        if self.view().route == "lyrics" {
            200
        } else {
            1000
        }
    }

    fn drain(&mut self, receiver: &Receiver<Msg>) {
        while let Ok(message) = receiver.try_recv() {
            match message {
                Msg::Event(name, data) => self.event(&name, data),
                Msg::EventsLost(why) => {
                    if self.events_ok {
                        self.say(format!("Lost the engine: {why}"));
                    }
                    self.events_ok = false;
                }
                Msg::Page { tab, serial, page } => {
                    if let Some(view) = self.tabs[tab].iter_mut().find(|v| v.serial == serial) {
                        view.loading = false;
                        match page {
                            Ok(page) => {
                                view.error = None;
                                view.page = Some(compact(page));
                            }
                            Err(e) => view.error = Some(e),
                        }
                        if let Some(art) = view.page.as_ref().and_then(|p| p["art"].as_str()).map(String::from) {
                            if tab == self.tab && (view.route == "now" || view.route.starts_with("album/")) {
                                self.want_art(&art, 48);
                            }
                        }
                    }
                }
                Msg::Done(result) => match result {
                    Ok(done) => {
                        if done["ok"].as_bool() == Some(false) {
                            self.say(s(&done, "message"));
                        } else if let Some(message) = done["message"].as_str() {
                            let shown = match done["value"].as_str() {
                                Some(v) => format!("{message} {v}"),
                                None => message.to_string(),
                            };
                            self.say(shown);
                        }
                        if let Some(route) = done["open"].as_str() {
                            self.open(route);
                        } else {
                            let tab = self.tab;
                            self.load(tab);
                        }
                    }
                    Err(e) => self.say(e),
                },
                Msg::Menu { title, menu } => match menu {
                    Ok(menu) => {
                        let items: Vec<Value> = menu
                            .as_array()
                            .into_iter()
                            .flatten()
                            .enumerate()
                            .flat_map(|(i, section)| {
                                let mut items = section.as_array().cloned().unwrap_or_default();
                                if i > 0 && !items.is_empty() {
                                    items.insert(0, json!({"label": "", "do": "separator"}));
                                }
                                items
                            })
                            .collect();
                        if !items.is_empty() {
                            self.overlay = Some(Overlay::Menu {
                                title,
                                items,
                                selected: 0,
                            });
                            self.skip_separators(1);
                        }
                    }
                    Err(e) => self.say(e),
                },
                Msg::Art(id, size, bytes) => {
                    self.art.insert(format!("{id}/{size}"), bytes);
                }
                Msg::Levels(bands) => self.levels = bands,
            }
        }
    }

    fn event(&mut self, name: &str, data: Value) {
        match name {
            "hello" => self.events_ok = true,
            "state" => {
                let changed_song = data["song"]["id"] != self.player.state["song"]["id"];
                self.player = Player {
                    state: data,
                    at: Instant::now(),
                };
                let route = self.view().route.clone();
                if changed_song
                    && (route == "now" || route == "lyrics" || route == "queue" || route.starts_with("rank"))
                {
                    let tab = self.tab;
                    self.load(tab);
                }
            }
            "queue" => {
                if self.view().route == "queue" {
                    let tab = self.tab;
                    self.load(tab);
                }
            }
            "changed" => {
                let tab = self.tab;
                if !self.view().loading {
                    self.load(tab);
                }
            }
            _ => {}
        }
    }

    fn want_art(&mut self, id: &str, size: u32) {
        let key = format!("{id}/{size}");
        if !self.art.contains_key(&key) {
            self.art.insert(key.clone(), None);
            let _ = self.jobs.send(Job::Art(id.to_string(), size));
        }
    }

    fn rows(&self) -> Vec<Value> {
        self.view().page.as_ref().map(page_rows).unwrap_or_default()
    }

    fn selected_row(&self) -> Option<Value> {
        self.rows().get(self.view().selected).cloned()
    }

    // MARK: - Doing

    /// An action as a page or menu gave it: asked for what it needs first.
    fn perform(&mut self, action: Value) {
        let name = s(&action, "do");
        let label = s(&action, "label");
        match name.as_str() {
            "separator" | "none" | "" => return,
            "open" if action["ask"].is_null() => {
                self.open(&s(&action, "route"));
                return;
            }
            _ => {}
        }
        match s(&action, "ask").as_str() {
            "text" | "path" | "number" => {
                let preset = action["text"].as_str().unwrap_or("").to_string();
                let prompt = s(&action, "prompt");
                self.overlay = Some(Overlay::Prompt {
                    action,
                    label: if prompt.is_empty() { label } else { prompt },
                    text: preset,
                });
            }
            "confirm" => {
                let prompt = s(&action, "prompt");
                self.overlay = Some(Overlay::Confirm {
                    action,
                    label: if prompt.is_empty() { format!("{label}?") } else { prompt },
                });
            }
            "choice" => {
                let items: Vec<Value> = action["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|choice| {
                        let mut picked = action.clone();
                        picked["ask"] = Value::Null;
                        picked["value"] = choice["value"].clone();
                        picked["label"] = choice["label"].clone();
                        picked
                    })
                    .collect();
                let title = {
                    let p = s(&action, "prompt");
                    if p.is_empty() {
                        label
                    } else {
                        p
                    }
                };
                self.overlay = Some(Overlay::Menu {
                    title,
                    items,
                    selected: 0,
                });
            }
            _ => self.send(action),
        }
    }

    fn send(&mut self, action: Value) {
        if s(&action, "do") == "open" {
            // A search or a filter typed into an Open: the route takes the words.
            let mut route = s(&action, "route");
            if let Some(text) = action["text"].as_str() {
                let joiner = if route.contains('?') { '&' } else { '?' };
                route = format!("{route}{joiner}q={}", crate::engine::percent(text));
            }
            self.open(&route);
            return;
        }
        let _ = self.jobs.send(Job::Act(action));
    }

    fn activate(&mut self) {
        let Some(row) = self.selected_row() else { return };
        if let Some(setting) = row.get("setting").filter(|v| !v.is_null()).cloned() {
            self.change_setting(&setting, 0);
            return;
        }
        if let Some(route) = row["open"].as_str() {
            self.open(route);
        } else if row["do"].is_object() {
            self.perform(row["do"].clone());
        } else if !row["item"].is_null() {
            self.menu();
        }
    }

    /// A setting's row: a toggle flips, a choice steps (or opens its list with 0), a number
    /// steps or is typed, text is typed.
    fn change_setting(&mut self, setting: &Value, step: i32) {
        let key = s(setting, "key");
        let value = &setting["value"];
        let set = |value: Value| json!({"do": "set", "key": key, "value": value, "label": key});
        match s(setting, "type").as_str() {
            "toggle" => self.send(set(json!(!value.as_bool().unwrap_or(false)))),
            "choice" => {
                let choices = setting["choices"].as_array().cloned().unwrap_or_default();
                if step == 0 {
                    let items: Vec<Value> = choices
                        .iter()
                        .map(|c| json!({"do": "set", "key": key, "value": c["value"], "label": c["label"]}))
                        .collect();
                    self.overlay = Some(Overlay::Menu {
                        title: key.clone(),
                        items,
                        selected: choices.iter().position(|c| c["value"] == *value).unwrap_or(0),
                    });
                } else if !choices.is_empty() {
                    let at = choices.iter().position(|c| c["value"] == *value).unwrap_or(0) as i32;
                    let next = (at + step).rem_euclid(choices.len() as i32) as usize;
                    self.send(set(choices[next]["value"].clone()));
                }
            }
            "number" => {
                if step == 0 {
                    let current = value.as_f64().map(|v| format!("{v}")).unwrap_or_default();
                    self.overlay = Some(Overlay::Prompt {
                        action: json!({"do": "set", "key": key}),
                        label: key,
                        text: current,
                    });
                } else {
                    let by = setting["step"].as_f64().unwrap_or(1.0) * step as f64;
                    let min = setting["min"].as_f64().unwrap_or(f64::MIN);
                    let max = setting["max"].as_f64().unwrap_or(f64::MAX);
                    let next = ((value.as_f64().unwrap_or(0.0) + by) * 10.0).round() / 10.0;
                    self.send(set(json!(next.clamp(min, max))));
                }
            }
            "text" | "secret" => {
                let current = if s(setting, "type") == "secret" {
                    String::new()
                } else {
                    value.as_str().unwrap_or("").to_string()
                };
                self.overlay = Some(Overlay::Prompt {
                    action: json!({"do": "set", "key": key}),
                    label: key,
                    text: current,
                });
            }
            _ => {}
        }
    }

    fn menu(&mut self) {
        let Some(row) = self.selected_row() else { return };
        if row["item"].is_null() {
            return self.page_actions();
        }
        let ask = json!({"item": row["item"], "list": row["list"], "index": row["index"]});
        let _ = self.jobs.send(Job::Menu {
            title: s(&row, "title"),
            ask,
        });
    }

    /// The page's own actions, and the selected row's section's.
    fn page_actions(&mut self) {
        let Some(page) = self.view().page.clone() else { return };
        let mut items: Vec<Value> = page["actions"].as_array().cloned().unwrap_or_default();
        if let Some(section) = self.section_of_selected(&page) {
            if let Some(more) = section["actions"].as_array() {
                if !items.is_empty() {
                    items.push(json!({"label": "", "do": "separator"}));
                }
                items.extend(more.iter().cloned());
            }
            if let Some(route) = section["more"].as_str() {
                items.push(json!({"label": "See All", "do": "open", "route": route}));
            }
        }
        if !page["item"].is_null() {
            items.push(json!({"label": "More…", "do": "pageMenu"}));
        }
        if items.is_empty() {
            return self.say("Nothing to do here");
        }
        self.overlay = Some(Overlay::Menu {
            title: s(&page, "title"),
            items,
            selected: 0,
        });
    }

    fn section_of_selected(&self, page: &Value) -> Option<Value> {
        let mut count = 0;
        for section in page["sections"].as_array().into_iter().flatten() {
            let n = section["rows"].as_array().map(Vec::len).unwrap_or(0);
            if self.view().selected < count + n || (n == 0 && self.view().selected == count) {
                return Some(section.clone());
            }
            count += n;
        }
        None
    }

    fn press(&mut self, action: Value) {
        if let Err(e) = self.engine.command(action) {
            self.say(e.to_string());
        }
    }

    fn rank_pick(&mut self, result: &str) {
        let Some(page) = self.view().page.clone() else { return };
        let scope = page["sections"][0]["actions"][0]["scope"].clone();
        if scope.is_null() {
            return;
        }
        let action = if result == "undo" {
            json!({"do": "unpick", "scope": scope})
        } else {
            json!({"do": "pick", "result": result, "scope": scope})
        };
        self.send(action);
    }

    // MARK: - Keys

    fn key(&mut self, key: Key) {
        if self.overlay.is_some() {
            return self.overlay_key(key);
        }
        let count = self.rows().len();
        let route = self.view().route.clone();
        let on_setting = self
            .selected_row()
            .and_then(|r| r.get("setting").filter(|v| !v.is_null()).cloned());
        match key {
            Key::Char('q') => self.quit = true,
            Key::Char('Q') => {
                self.quit = true;
                self.stop_engine = true;
            }
            Key::Ctrl('c') => self.quit = true,
            Key::Char(c @ '1'..='8') => {
                self.leave_view();
                self.tab = c as usize - '1' as usize;
                let tab = self.tab;
                self.load(tab);
            }
            Key::Tab | Key::BackTab => {
                self.leave_view();
                self.tab = if key == Key::Tab {
                    (self.tab + 1) % TABS.len()
                } else {
                    (self.tab + TABS.len() - 1) % TABS.len()
                };
                let tab = self.tab;
                self.load(tab);
            }
            Key::Down | Key::Char('j') => self.move_by(1, count),
            Key::Up | Key::Char('k') => self.move_by(-1, count),
            Key::PageDown | Key::Ctrl('d') => self.move_by(10, count),
            Key::PageUp | Key::Ctrl('u') => self.move_by(-10, count),
            Key::Home | Key::Char('g') => self.view_mut().selected = 0,
            Key::End | Key::Char('G') => self.view_mut().selected = count.saturating_sub(1),
            Key::Enter => {
                if route.starts_with("rank") && !route.contains("tab=ranking") {
                    if let Some(row) = self.selected_row() {
                        if row["do"]["do"] == "pick" {
                            return self.perform(row["do"].clone());
                        }
                    }
                }
                self.activate()
            }
            Key::Escape | Key::Backspace | Key::Char('h') => self.back(),
            Key::Char('m') => self.menu(),
            Key::Char('a') => self.page_actions(),
            Key::Char('/') => {
                self.leave_view();
                self.tab = 2;
                self.tabs[2].truncate(1);
                self.overlay = Some(Overlay::Prompt {
                    action: json!({"do": "open", "route": "search"}),
                    label: "Search".into(),
                    text: String::new(),
                });
            }
            Key::Char(':') => {
                self.overlay = Some(Overlay::Prompt {
                    action: json!({"do": "goto"}),
                    label: "Open a page (a route)".into(),
                    text: String::new(),
                })
            }
            Key::Char('?') => self.overlay = Some(Overlay::Help),
            Key::Char(' ') => self.press(json!({"action": "toggle"})),
            Key::Char('n') => self.press(json!({"action": "next"})),
            Key::Char('p') => self.press(json!({"action": "previous"})),
            Key::Left | Key::Right if on_setting.is_some() => {
                let setting = on_setting.unwrap();
                self.change_setting(&setting, if key == Key::Right { 1 } else { -1 });
            }
            Key::Right | Key::Char('l') => self.press(json!({"action": "skip", "seconds": 10})),
            Key::Left => self.press(json!({"action": "skip", "seconds": -10})),
            Key::Char('+') | Key::Char('=') if !route.starts_with("rank") => {
                let level = (self.player.state["volume"].as_f64().unwrap_or(1.0) + 0.05).min(1.0);
                self.press(json!({"action": "volume", "value": level}));
            }
            Key::Char('-') => {
                let level = (self.player.state["volume"].as_f64().unwrap_or(1.0) - 0.05).max(0.0);
                self.press(json!({"action": "volume", "value": level}));
            }
            Key::Char('<') | Key::Char('>') => {
                let speed =
                    self.player.state["speed"].as_f64().unwrap_or(1.0) + if key == Key::Char('>') { 0.1 } else { -0.1 };
                self.send(json!({"do": "speed", "value": ((speed * 10.0).round() / 10.0).clamp(0.5, 2.0)}));
            }
            Key::Char('s') => self.send(json!({"do": "transport", "what": "shuffle"})),
            Key::Char('r') => self.send(json!({"do": "transport", "what": "repeat"})),
            Key::Char('f') => {
                let id = self.player.song_id();
                if !id.is_empty() {
                    let starred = !self.player.state["song"]["starred"].is_null();
                    self.send(json!({"do": "favourite", "kind": "song", "id": id, "on": !starred}));
                }
            }
            Key::Char('R') => {
                let id = self.player.song_id();
                if !id.is_empty() {
                    self.open(&format!("rate/song/{}", crate::engine::percent(&id)));
                }
            }
            Key::Char('w') => {
                let route = self.view().route.clone();
                self.send(json!({"do": "window", "route": route}));
            }
            Key::Char('v') => self.open("spectrum"),
            Key::Ctrl('r') => {
                let tab = self.tab;
                self.load(tab);
            }
            Key::Ctrl('l') => {
                let (w, h) = term::size();
                let _ = (w, h);
                RESIZED.store(true, Ordering::SeqCst);
                poke(self.wake);
            }
            // Rank Songs' own: About the Same, Can't Say, Undo.
            Key::Char('=') => self.rank_pick("tie"),
            Key::Char('x') if route.starts_with("rank") => self.rank_pick("skip"),
            Key::Char('u') if route.starts_with("rank") => self.rank_pick("undo"),
            _ => {}
        }
    }

    fn move_by(&mut self, by: i64, count: usize) {
        if count == 0 {
            return;
        }
        let view = self.view_mut();
        view.selected = (view.selected as i64 + by).clamp(0, count as i64 - 1) as usize;
    }

    fn skip_separators(&mut self, direction: i64) {
        if let Some(Overlay::Menu { items, selected, .. }) = &mut self.overlay {
            let n = items.len() as i64;
            let mut at = *selected as i64;
            for _ in 0..n {
                if items[at as usize]["do"] != "separator" {
                    break;
                }
                at = (at + direction).rem_euclid(n);
            }
            *selected = at as usize;
        }
    }

    fn overlay_key(&mut self, key: Key) {
        let Some(overlay) = self.overlay.take() else { return };
        match overlay {
            Overlay::Help => {}
            Overlay::Menu {
                title,
                items,
                mut selected,
            } => match key {
                Key::Escape | Key::Char('q') | Key::Backspace => {}
                Key::Down | Key::Char('j') | Key::Tab => {
                    selected = (selected + 1) % items.len();
                    self.overlay = Some(Overlay::Menu { title, items, selected });
                    self.skip_separators(1);
                }
                Key::Up | Key::Char('k') | Key::BackTab => {
                    selected = (selected + items.len() - 1) % items.len();
                    self.overlay = Some(Overlay::Menu { title, items, selected });
                    self.skip_separators(-1);
                }
                Key::Enter => {
                    let action = items[selected].clone();
                    if s(&action, "do") == "pageMenu" {
                        if let Some(page) = self.view().page.clone() {
                            let _ = self.jobs.send(Job::Menu {
                                title: s(&page, "title"),
                                ask: json!({"item": page["item"]}),
                            });
                        }
                    } else {
                        self.perform(action);
                    }
                }
                Key::Char(c) => {
                    // The first item starting with the letter.
                    let lower = c.to_lowercase().to_string();
                    let found = items
                        .iter()
                        .position(|i| s(i, "label").to_lowercase().starts_with(&lower));
                    self.overlay = Some(Overlay::Menu {
                        title,
                        items,
                        selected: found.unwrap_or(selected),
                    });
                }
                _ => self.overlay = Some(Overlay::Menu { title, items, selected }),
            },
            Overlay::Confirm { action, label } => match key {
                Key::Char('y') | Key::Char('Y') | Key::Enter => self.send(action),
                Key::Char('n') | Key::Escape | Key::Char('q') => {}
                _ => self.overlay = Some(Overlay::Confirm { action, label }),
            },
            Overlay::Prompt {
                mut action,
                label,
                mut text,
            } => match key {
                Key::Escape => {}
                Key::Enter => {
                    if s(&action, "do") == "goto" {
                        self.open(text.trim());
                        return;
                    }
                    if s(&action, "do") == "set" {
                        action["value"] = text
                            .trim()
                            .parse::<f64>()
                            .map(|n| json!(n))
                            .unwrap_or(json!(text.clone()));
                    } else {
                        action["text"] = json!(text.clone());
                        if let Ok(number) = text.trim().parse::<f64>() {
                            action["value"] = json!(number);
                        }
                    }
                    action["ask"] = Value::Null;
                    self.send(action);
                }
                Key::Backspace => {
                    text.pop();
                    self.overlay = Some(Overlay::Prompt { action, label, text });
                }
                Key::Ctrl('u') => {
                    self.overlay = Some(Overlay::Prompt {
                        action,
                        label,
                        text: String::new(),
                    })
                }
                Key::Ctrl('w') => {
                    let trimmed = text.trim_end();
                    let cut = trimmed.rfind(' ').map(|i| i + 1).unwrap_or(0);
                    text.truncate(cut);
                    self.overlay = Some(Overlay::Prompt { action, label, text });
                }
                Key::Char(c) => {
                    text.push(c);
                    self.overlay = Some(Overlay::Prompt { action, label, text });
                }
                Key::Paste(pasted) => {
                    text.push_str(&pasted.replace(['\n', '\r'], " "));
                    self.overlay = Some(Overlay::Prompt { action, label, text });
                }
                _ => self.overlay = Some(Overlay::Prompt { action, label, text }),
            },
        }
    }

    // MARK: - Drawing

    fn draw(&mut self, screen: &mut Screen) {
        let (w, h) = (screen.width, screen.height);
        screen.clear(Style::fg(TEXT));
        if w < 20 || h < 8 {
            screen.put(0, 0, "Make the terminal bigger", Style::fg(ACCENT), w);
            return;
        }
        self.draw_tabs(screen);
        let body_top = 1;
        let body_bottom = h - 3;
        let route = self.view().route.clone();
        if route == "spectrum" {
            self.draw_spectrum(screen, body_top, body_bottom);
        } else if route == "now" {
            self.draw_now(screen, body_top, body_bottom);
        } else {
            self.draw_page(screen, 0, body_top, w, body_bottom);
        }
        self.draw_player(screen, h - 3);
        self.draw_status(screen, h - 1);
        self.draw_overlay(screen);
    }

    fn draw_tabs(&self, screen: &mut Screen) {
        let w = screen.width;
        screen.fill(0, 0, w, 1, Style::fg(TEXT).on(BAR));
        let mut x = 1;
        for (i, (name, _)) in TABS.iter().enumerate() {
            let label = if w < 72 {
                name.chars().take(4).collect::<String>()
            } else {
                name.to_string()
            };
            let style = if i == self.tab {
                Style::fg(Rgb(255, 255, 255)).on(ACCENT_BG).bold()
            } else {
                Style::fg(DIM).on(BAR)
            };
            let shown = format!(" {label} ");
            if x + text::width(&shown) >= w {
                break;
            }
            x += screen.put(x, 0, &shown, style, w - x);
        }
        if !self.events_ok {
            let note = " engine lost ";
            screen.put(
                w.saturating_sub(text::width(note) + 1),
                0,
                note,
                Style::fg(ACCENT).on(BAR),
                text::width(note),
            );
        }
    }

    /// The page on screen: title, banner and actions, then its sections, scrolled to keep
    /// the selected row in view.
    fn draw_page(&mut self, screen: &mut Screen, left: usize, top: usize, width: usize, bottom: usize) {
        let view = self.view();
        let Some(page) = view.page.clone() else {
            let message = view.error.clone().unwrap_or_else(|| "Loading…".into());
            screen.put(left + 2, top + 1, &message, Style::fg(DIM), width.saturating_sub(4));
            return;
        };
        let selected = view.selected;
        let route = view.route.clone();
        let mut y = top;
        let title = s(&page, "title");
        let mut header = title.clone();
        if view.loading {
            header.push_str("  …");
        }
        screen.put(left + 1, y, &header, Style::fg(TEXT).bold(), width - 2);
        y += 1;
        let subtitle = s(&page, "subtitle");
        if !subtitle.is_empty() {
            screen.put(left + 1, y, &subtitle, Style::fg(DIM), width - 2);
            y += 1;
        }
        let banner = s(&page, "banner");
        if !banner.is_empty() {
            screen.put(left + 1, y, &banner, Style::fg(ACCENT), width - 2);
            y += 1;
        }
        let actions: Vec<String> = page["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| s(a, "label"))
            .collect();
        if !actions.is_empty() {
            let line = format!("a  {}", actions.join(" · "));
            screen.put(left + 1, y, &line, Style::fg(DIM), width - 2);
            y += 1;
        }
        y += 1;

        // The lines of the body, each a header, a row or text, then scrolled.
        enum Line {
            Header(String),
            Row(usize, Value, String),
            Text(String, Style),
        }
        let mut lines: Vec<Line> = Vec::new();
        let mut index = 0;
        let lyrics_now = self.player.elapsed();
        let mut current_lyric: Option<usize> = None;
        for section in page["sections"].as_array().into_iter().flatten() {
            let heading = s(section, "title");
            if !lines.is_empty() {
                lines.push(Line::Text(String::new(), Style::PLAIN));
            }
            if !heading.is_empty() {
                lines.push(Line::Header(heading));
            }
            let style = s(section, "style");
            let body = s(section, "text");
            if !body.is_empty() {
                for line in text::wrap(&body, width.saturating_sub(4)) {
                    lines.push(Line::Text(line, Style::fg(TEXT)));
                }
            }
            for row in section["rows"].as_array().into_iter().flatten() {
                if style == "lyrics" {
                    if let Some(time) = row["time"].as_f64() {
                        if time <= lyrics_now {
                            current_lyric = Some(index);
                        }
                    }
                }
                lines.push(Line::Row(index, row.clone(), style.clone()));
                if let Some(under) = row["lines"].as_array() {
                    for extra in under.iter().filter_map(Value::as_str) {
                        lines.push(Line::Text(format!("    {extra}"), Style::fg(DIM)));
                    }
                }
                index += 1;
            }
            let footer = s(section, "footer");
            if !footer.is_empty() {
                for line in text::wrap(&footer, width.saturating_sub(6)) {
                    lines.push(Line::Text(format!("  {line}"), Style::fg(DIM)));
                }
            }
            if let Some(more) = section["more"].as_str().filter(|m| !m.is_empty()) {
                let _ = more;
                lines.push(Line::Text("  See All  (a)".into(), Style::fg(DIM)));
            }
        }
        let empty = s(&page, "empty");
        if !empty.is_empty() {
            for line in text::wrap(&empty, width.saturating_sub(4)) {
                lines.push(Line::Text(line, Style::fg(DIM)));
            }
        }
        self.selectable = index;
        let height = bottom.saturating_sub(y);
        // Lyrics follow the song: the line being sung a third of the way down.
        let focus = if route == "lyrics" {
            current_lyric.unwrap_or(0)
        } else {
            selected
        };
        let focus_line = lines
            .iter()
            .position(|l| matches!(l, Line::Row(i, _, _) if *i == focus))
            .unwrap_or(0);
        let mut scroll = self.view().scroll;
        if route == "lyrics" {
            scroll = focus_line.saturating_sub(height / 3);
        } else if focus_line < scroll {
            scroll = focus_line.saturating_sub(1);
        } else if focus_line >= scroll + height {
            scroll = focus_line + 1 - height;
        }
        if focus == 0 {
            scroll = 0;
        }
        self.view_mut().scroll = scroll;
        for (offset, line) in lines.iter().skip(scroll).take(height).enumerate() {
            let row_y = y + offset;
            match line {
                Line::Header(heading) => {
                    screen.put(left + 1, row_y, heading, Style::fg(ACCENT).bold(), width - 2);
                }
                Line::Text(content, style) => {
                    screen.put(left + 2, row_y, content, *style, width - 3);
                }
                Line::Row(i, row, style) => {
                    let is_selected = *i == selected && route != "lyrics";
                    let lyric = style == "lyrics";
                    let is_current = lyric && Some(*i) == current_lyric;
                    self.draw_row(screen, left, row_y, width, row, style, is_selected, is_current);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &self,
        screen: &mut Screen,
        left: usize,
        y: usize,
        width: usize,
        row: &Value,
        style: &str,
        selected: bool,
        current: bool,
    ) {
        let base = if selected {
            Style::fg(Rgb(255, 255, 255)).on(SELECTED)
        } else {
            Style::fg(TEXT)
        };
        if selected {
            screen.fill(left, y, width, 1, base);
            screen.put(left, y, "▌", Style::fg(ACCENT).on(SELECTED), 1);
        }
        let marks: Vec<String> = row["marks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect();
        let playing = marks.iter().any(|m| m == "playing");
        let mut detail = s(row, "detail");
        if let Some(setting) = row.get("setting").filter(|v| !v.is_null()) {
            detail = match s(setting, "type").as_str() {
                "toggle" => {
                    if setting["value"].as_bool() == Some(true) {
                        "● on".into()
                    } else {
                        "○ off".into()
                    }
                }
                "choice" => format!("‹ {} ›", setting_text(setting)),
                "number" => format!("‹ {} ›", setting_text(setting)),
                _ => setting_text(setting),
            };
        }
        let mut badges = String::new();
        if marks.iter().any(|m| m == "favourite") {
            badges.push_str(" ♥");
        }
        if marks.iter().any(|m| m == "downloaded") {
            badges.push_str(" ↓");
        }
        if marks.iter().any(|m| m == "downloading") {
            badges.push_str(" ⇣");
        }
        if marks.iter().any(|m| m == "selected" || m == "next") {
            badges.push_str(" ◆");
        }
        let title = s(row, "title");
        let subtitle = s(row, "subtitle");
        let x = left + 2;
        let room = width.saturating_sub(4);
        if style == "lyrics" {
            let line_style = if current {
                Style::fg(ACCENT).bold()
            } else {
                Style::fg(TEXT)
            };
            screen.put(x, y, &title, line_style, room);
            return;
        }
        if style == "bars" {
            let share = row["value"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0);
            let label_width = (room / 4).clamp(4, 14);
            screen.put(x, y, &text::pad(&title, label_width), base, label_width);
            let bar_width = room.saturating_sub(label_width + 10);
            let filled = (share * bar_width as f64).round() as usize;
            screen.put(
                x + label_width + 1,
                y,
                &"█".repeat(filled),
                Style::fg(ACCENT),
                bar_width,
            );
            screen.put(
                x + room.saturating_sub(8),
                y,
                &text::right(&detail, 8),
                Style::fg(DIM),
                8,
            );
            return;
        }
        let prefix = if playing { "▶ " } else { "" };
        let detail_width = text::width(&detail).min(room / 2);
        let main_width = room.saturating_sub(detail_width + 2 + text::width(&badges));
        let used = screen.put(
            x,
            y,
            &format!("{prefix}{title}"),
            if playing { Style::fg(ACCENT).bold() } else { base },
            main_width,
        );
        if !subtitle.is_empty() && used + 4 < main_width {
            let sub_style = if selected {
                Style::fg(Rgb(0xd8, 0xd0, 0xe8)).on(SELECTED)
            } else {
                Style::fg(DIM)
            };
            screen.put(x + used + 2, y, &subtitle, sub_style, main_width - used - 2);
        }
        if !badges.is_empty() {
            screen.put(
                x + main_width,
                y,
                &badges,
                Style {
                    fg: Some(ACCENT),
                    bg: base.bg,
                    ..Style::PLAIN
                },
                text::width(&badges),
            );
        }
        if !detail.is_empty() {
            let detail_style = if selected { base } else { Style::fg(DIM) };
            screen.put(
                x + room - detail_width,
                y,
                &text::fit(&detail, detail_width),
                detail_style,
                detail_width,
            );
        }
    }

    /// Now playing: the cover in half blocks beside the page (facts and actions).
    fn draw_now(&mut self, screen: &mut Screen, top: usize, bottom: usize) {
        let w = screen.width;
        let height = bottom - top;
        let art = self
            .view()
            .page
            .as_ref()
            .and_then(|p| p["art"].as_str())
            .map(String::from);
        let side = (height.saturating_sub(1) * 2).min(w / 2).min(48) / 2 * 2;
        if let (Some(art), true) = (art, side >= 12 && w >= 70) {
            self.want_art(&art, 48);
            if let Some(Some(pixels)) = self.art.get(&format!("{art}/48")) {
                // 48 pixels square, shown as `side` columns by `side / 2` rows.
                let scaled = scale(pixels, 48, side);
                screen.pixels(1, top + 1, &scaled, side, side / 2);
            }
            self.draw_page(screen, side + 2, top, w - side - 2, bottom);
        } else {
            self.draw_page(screen, 0, top, w, bottom);
        }
    }

    fn draw_spectrum(&self, screen: &mut Screen, top: usize, bottom: usize) {
        let w = screen.width;
        screen.put(1, top, "Spectrum", Style::fg(TEXT).bold(), w - 2);
        screen.put(1, top + 1, "Esc to go back", Style::fg(DIM), w - 2);
        let height = bottom.saturating_sub(top + 3);
        if self.levels.is_empty() || height == 0 {
            screen.put(
                2,
                top + 3,
                if self.player.playing() {
                    "Listening…"
                } else {
                    "Nothing playing"
                },
                Style::fg(DIM),
                w - 4,
            );
            return;
        }
        let bands = self.levels.len();
        let column = ((w - 2) / bands).max(1);
        let blocks = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
        for (b, level) in self.levels.iter().enumerate() {
            let eighths = (level.clamp(0.0, 1.0) * (height * 8) as f64).round() as usize;
            for row in 0..height {
                let fill = eighths.saturating_sub((height - 1 - row) * 8).min(8);
                let shade = Rgb(0xff, (0x6b as f64 + 120.0 * row as f64 / height as f64) as u8, 0x7c);
                let glyph = blocks[fill].repeat(column.saturating_sub(1).max(1));
                screen.put(1 + b * column, top + 3 + row, &glyph, Style::fg(shade), column);
            }
        }
    }

    fn draw_player(&self, screen: &mut Screen, y: usize) {
        let w = screen.width;
        screen.fill(0, y, w, 2, Style::fg(TEXT).on(BAR));
        let state = &self.player.state;
        let song = &state["song"];
        if song.is_null() {
            screen.put(1, y, "Nothing playing", Style::fg(DIM).on(BAR), w - 2);
            screen.put(
                1,
                y + 1,
                "space play · n next · / search · ? help",
                Style::fg(DIM).on(BAR),
                w - 2,
            );
            return;
        }
        let icon = if state["isBuffering"].as_bool() == Some(true) {
            "…"
        } else if self.player.playing() {
            "▶"
        } else {
            "⏸"
        };
        let mut right = String::new();
        if !song["starred"].is_null() {
            right.push_str("♥ ");
        }
        let volume = (state["volume"].as_f64().unwrap_or(1.0) * 100.0).round();
        right.push_str(&format!("vol {volume}%"));
        let line = format!(
            "{icon} {} — {}",
            s(song, "title"),
            [s(song, "artist"), s(song, "album")]
                .iter()
                .filter(|v| !v.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" · ")
        );
        let right_width = text::width(&right);
        screen.put(
            1,
            y,
            &line,
            Style::fg(TEXT).on(BAR).bold(),
            w.saturating_sub(right_width + 3),
        );
        screen.put(w - right_width - 1, y, &right, Style::fg(ACCENT).on(BAR), right_width);

        let elapsed = self.player.elapsed();
        let duration = state["duration"].as_f64().unwrap_or(0.0);
        let left = text::clock(elapsed);
        let total = text::clock(duration);
        let mut flags = String::new();
        if state["speed"].as_f64().map(|v| (v - 1.0).abs() > 0.01).unwrap_or(false) {
            flags.push_str(&format!(" {:.1}×", state["speed"].as_f64().unwrap_or(1.0)));
        }
        match state["repeatMode"].as_str() {
            Some("all") => flags.push_str(" ↻"),
            Some("one") => flags.push_str(" ↻1"),
            _ => {}
        }
        let bar_width = w.saturating_sub(text::width(&left) + text::width(&total) + text::width(&flags) + 6);
        let filled = if duration > 0.0 {
            ((elapsed / duration) * bar_width as f64).round() as usize
        } else {
            0
        };
        let mut x = 1;
        x += screen.put(x, y + 1, &left, Style::fg(DIM).on(BAR), 8);
        x += 1;
        screen.put(
            x,
            y + 1,
            &"━".repeat(filled.min(bar_width)),
            Style::fg(ACCENT).on(BAR),
            bar_width,
        );
        screen.put(
            x + filled.min(bar_width),
            y + 1,
            &"─".repeat(bar_width - filled.min(bar_width)),
            Style::fg(Rgb(0x55, 0x4a, 0x70)).on(BAR),
            bar_width,
        );
        x += bar_width + 1;
        x += screen.put(x, y + 1, &total, Style::fg(DIM).on(BAR), 8);
        screen.put(x, y + 1, &flags, Style::fg(GOOD).on(BAR), w.saturating_sub(x + 1));
    }

    fn draw_status(&self, screen: &mut Screen, y: usize) {
        let w = screen.width;
        if let Some((message, _)) = &self.toast {
            screen.put(1, y, message, Style::fg(ACCENT), w - 2);
            return;
        }
        let route = self.view().route.clone();
        let wide = w >= 100;
        let hints = if route.starts_with("rank") && !route.contains("tab=ranking") {
            "enter This One · = same · x can't say · u undo · m menu · a actions · esc back"
        } else if route.starts_with("settings") || route.starts_with("rate") {
            "enter change · ←/→ step · a actions · esc back · ? help"
        } else if wide {
            "enter open · m menu · a actions · / search · space play · n/p next/prev · ←/→ seek · esc back · ? help · q quit"
        } else {
            "enter open · m menu · a actions · / search · esc back · ? help · q quit"
        };
        screen.put(1, y, hints, Style::fg(DIM), w - 2);
    }

    fn draw_overlay(&self, screen: &mut Screen) {
        let (w, h) = (screen.width, screen.height);
        match &self.overlay {
            None => {}
            Some(Overlay::Help) => {
                let lines = [
                    "Keys",
                    "",
                    "1-8 / tab     the tabs: Home Library Search Queue Now Lyrics Devices Settings",
                    "j k ↑ ↓       move      pgup pgdn  a page      g G  top, bottom",
                    "enter         open the row, or do it      esc  back",
                    "m             the row's menu (what the window's right-click has)",
                    "a             the page's actions (Play, Shuffle, Radio, sort, ...)",
                    "/             search    :  open any page by its route",
                    "space n p     play/pause, next, previous",
                    "← →           seek 10 s (on a setting: change it)",
                    "+ -  < >      volume, speed       s  shuffle   r  repeat",
                    "f  R          favourite, rate the song playing",
                    "v             the spectrum         w  open this in the window",
                    "Rank Songs    enter picks, = about the same, x can't say, u undo",
                    "ctrl-r        ask for the page again",
                    "q             quit (the music plays on)    Q  quit and stop a headless engine",
                    "",
                    "Any key to close",
                ];
                let box_w = lines.iter().map(|l| text::width(l)).max().unwrap_or(40).min(w - 4) + 4;
                let box_h = (lines.len() + 2).min(h - 2);
                let x = (w - box_w) / 2;
                let y = (h - box_h) / 2;
                screen.fill(x, y, box_w, box_h, Style::fg(TEXT).on(BAR));
                for (i, line) in lines.iter().take(box_h - 2).enumerate() {
                    let style = if i == 0 {
                        Style::fg(ACCENT).on(BAR).bold()
                    } else {
                        Style::fg(TEXT).on(BAR)
                    };
                    screen.put(x + 2, y + 1 + i, line, style, box_w - 4);
                }
            }
            Some(Overlay::Menu { title, items, selected }) => {
                let box_w = items
                    .iter()
                    .map(|i| text::width(&s(i, "label")))
                    .chain(std::iter::once(text::width(title)))
                    .max()
                    .unwrap_or(20)
                    .clamp(20, w.saturating_sub(4).max(20))
                    + 6;
                let box_w = box_w.max(34).min(w);
                let visible = items.len().min(h.saturating_sub(6)).max(1);
                let box_h = visible + 3;
                let x = (w - box_w) / 2;
                let y = (h.saturating_sub(box_h)) / 2;
                screen.fill(x, y, box_w, box_h, Style::fg(TEXT).on(BAR));
                screen.put(
                    x + 2,
                    y,
                    &format!(" {title} "),
                    Style::fg(ACCENT).on(BAR).bold(),
                    box_w - 4,
                );
                let start = selected.saturating_sub(visible.saturating_sub(1));
                for (row, (i, item)) in items.iter().enumerate().skip(start).take(visible).enumerate() {
                    let label = s(item, "label");
                    let line_y = y + 1 + row;
                    if s(item, "do") == "separator" {
                        screen.put(
                            x + 2,
                            line_y,
                            &"─".repeat(box_w - 4),
                            Style::fg(Rgb(0x55, 0x4a, 0x70)).on(BAR),
                            box_w - 4,
                        );
                        continue;
                    }
                    let mut style = if i == *selected {
                        Style::fg(Rgb(255, 255, 255)).on(ACCENT_BG).bold()
                    } else {
                        Style::fg(TEXT).on(BAR)
                    };
                    if item["destructive"].as_bool() == Some(true) && i != *selected {
                        style = Style::fg(ACCENT).on(BAR);
                    }
                    let check = if item["checked"].as_bool() == Some(true) {
                        "✓ "
                    } else {
                        "  "
                    };
                    screen.fill(x + 1, line_y, box_w - 2, 1, style);
                    screen.put(x + 2, line_y, &format!("{check}{label}"), style, box_w - 4);
                }
                screen.put(
                    x + 2,
                    y + box_h - 1,
                    "enter choose · esc close",
                    Style::fg(DIM).on(BAR),
                    box_w - 4,
                );
            }
            Some(Overlay::Prompt { label, text: typed, .. }) => {
                let box_w = (w - 4).min(76);
                let x = (w - box_w) / 2;
                let y = h / 2 - 2;
                screen.fill(x, y, box_w, 4, Style::fg(TEXT).on(BAR));
                screen.put(
                    x + 2,
                    y,
                    &format!(" {} ", label),
                    Style::fg(ACCENT).on(BAR).bold(),
                    box_w - 4,
                );
                let field = box_w - 4;
                let shown: String = {
                    let width = text::width(typed);
                    if width < field {
                        typed.clone()
                    } else {
                        typed
                            .chars()
                            .rev()
                            .take(field - 1)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect()
                    }
                };
                screen.fill(x + 2, y + 1, field, 1, Style::fg(Rgb(255, 255, 255)).on(SELECTED));
                let used = screen.put(x + 2, y + 1, &shown, Style::fg(Rgb(255, 255, 255)).on(SELECTED), field);
                screen.cursor = Some((x + 2 + used, y + 1));
                screen.put(
                    x + 2,
                    y + 2,
                    "enter ok · esc cancel · ctrl-u clear",
                    Style::fg(DIM).on(BAR),
                    box_w - 4,
                );
            }
            Some(Overlay::Confirm { label, .. }) => {
                let lines = text::wrap(label, (w - 8).min(70));
                let box_w = lines.iter().map(|l| text::width(l)).max().unwrap_or(20).max(24) + 4;
                let box_h = lines.len() + 3;
                let x = (w - box_w) / 2;
                let y = (h - box_h) / 2;
                screen.fill(x, y, box_w, box_h, Style::fg(TEXT).on(BAR));
                for (i, line) in lines.iter().enumerate() {
                    screen.put(x + 2, y + 1 + i, line, Style::fg(TEXT).on(BAR), box_w - 4);
                }
                screen.put(
                    x + 2,
                    y + box_h - 1,
                    "y yes · n no",
                    Style::fg(ACCENT).on(BAR),
                    box_w - 4,
                );
            }
        }
        let _ = std::io::stdout().flush();
    }
}

/// A shelf with a See All of its own shows its first eight here: Home's forty mixes
/// pushed everything under them off the screen. The rest are a See All away (`a`).
fn compact(mut page: Value) -> Value {
    if let Some(sections) = page["sections"].as_array_mut() {
        for section in sections {
            let capped = section["style"] == "shelf" && section["more"].is_string();
            if let (true, Some(rows)) = (capped, section["rows"].as_array_mut()) {
                rows.truncate(8);
            }
        }
    }
    page
}

/// `side`-square RGB from `from`-square, nearest pixel.
fn scale(pixels: &[u8], from: usize, side: usize) -> Vec<u8> {
    let mut out = vec![0u8; side * side * 3];
    for y in 0..side {
        for x in 0..side {
            let sx = x * from / side;
            let sy = y * from / side;
            let i = (sy * from + sx) * 3;
            let o = (y * side + x) * 3;
            if i + 2 < pixels.len() {
                out[o..o + 3].copy_from_slice(&pixels[i..i + 3]);
            }
        }
    }
    out
}
