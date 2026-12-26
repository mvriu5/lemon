#![windows_subsystem = "windows"]
mod activity;
mod agent;
mod analysis;
mod chat;
mod chrome;
mod creative;
mod demo;
mod direction;
mod editor;
mod engine;
mod files;
mod formatted;
mod graphics;
mod input;
mod inspector;
mod intelligence;
mod layout;
mod library;
mod media;
mod motion;
mod panels;
mod projects;
mod proxy;
mod recovery;
mod review;
mod settings;
mod storage;
mod timecode;
mod timeline;
mod transcript;
mod ui;
mod usage;
mod video;
mod words;
mod workflow;

use agent::{Action, Config, Provider};
use gpui::{prelude::*, *};
use input::Input;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Instant};

fn next_id() -> u64 {
    static ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    time.wrapping_add(ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}
#[derive(Serialize, Deserialize, Default, Clone)]
struct Chat {
    #[serde(default)]
    creative: creative::Draft,
    #[serde(default)]
    baseline: Option<editor::Edit>,
    #[serde(default = "next_id")]
    id: u64,
    #[serde(default)]
    edit: editor::Edit,
    #[serde(default)]
    versions: Vec<editor::Version>,
    #[serde(skip)]
    undo: Vec<editor::Version>,
    #[serde(skip)]
    redo: Vec<editor::Version>,
    #[serde(default)]
    authors: std::collections::BTreeMap<usize, Provider>,
    #[serde(default)]
    media_revision: u64,
    #[serde(default)]
    actions_at: std::collections::BTreeMap<usize, u64>,
    #[serde(default)]
    attachments: Vec<usize>,
    #[serde(default)]
    project: usize,
    #[serde(default)]
    selection: Option<(Provider, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    name: String,
    path: Option<PathBuf>,
    demo: bool,
    messages: Vec<(bool, String, Option<Action>)>,
    time: f64,
    trim: Option<(f64, f64)>,
    #[serde(skip)]
    busy: bool,
    #[serde(default)]
    plans: std::collections::BTreeMap<usize, review::Plan>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    partial: String,
    #[serde(skip)]
    phase: String,
    #[serde(default)]
    draft: String,
}
impl Chat {
    fn title(&self) -> String {
        if self.edit.parts.len() > 1 {
            return format!("{} clips", self.edit.parts.len());
        }
        if self.demo {
            "Afterglow".into()
        } else {
            self.path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "No video".into())
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Workspace {
    #[serde(default)]
    recipes: Vec<creative::Recipe>,
    #[serde(default)]
    projects: Vec<projects::Project>,
    chats: Vec<Chat>,
    active: usize,
    config: Config,
    #[serde(default)]
    prefs: settings::Preferences,
    #[serde(default)]
    styles: Vec<editor::Style>,
    #[serde(default)]
    sidebar_width: Option<f32>,
    #[serde(default)]
    video_width: Option<f32>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            projects: vec![projects::Project::default()],
            chats: vec![Chat {
                name: "Afterglow".into(),
                demo: true,
                ..Default::default()
            }],
            active: 0,
            config: Config::default(),
            prefs: Default::default(),
            styles: vec![],
            recipes: vec![],
            sidebar_width: None,
            video_width: None,
        }
    }
}
fn file() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("LEMON_TEST_WORKSPACE") {
        return PathBuf::from(path);
    }
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("Lemon")
        .join("workspace.json")
}
struct Studio {
    creative: creative::Creative,
    flow: workflow::Flow,
    inspector: inspector::Inspector,
    desk: activity::Desk,
    review: Option<review::Review>,
    audio: engine::Audio,
    editor: editor::Editor,
    library: library::Library,
    jobs: chat::Jobs,
    find: chat::Find,
    allow_save: bool,
    data: Workspace,
    project_tree: projects::Tree,
    input: Entity<Input>,
    fields: [Entity<Input>; 3],
    settings: Option<Provider>,
    panel: settings::Panel,
    checking: bool,
    sidebar: bool,
    sidebar_animation: Option<(Instant, f32)>,
    theater: bool,
    scroll: ScrollHandle,
    frame: Option<media::Picture>,
    thumbs: Vec<media::Picture>,
    length: f64,
    resolution: (u32, u32),
    error: String,
    clock: Option<(Instant, f64)>,
    worker: Option<async_channel::Sender<f64>>,
    generation: usize,
    track: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    dragging: bool,
    resizing: Option<usize>,
}
impl Studio {
    fn new(cx: &mut Context<Self>) -> Self {
        let (mut data, allow_save, warning) = recovery::open(&file());
        let migrated = data.migrate_projects() | recovery::finish_interrupted(&mut data);
        let input = cx.new(|cx| Input::new("Describe an edit…", cx).composer());
        cx.subscribe(&input, |s, _, _: &input::Submit, cx| s.send(cx))
            .detach();
        cx.subscribe(&input, |s, _, _: &input::Edited, cx| {
            s.desk.mention_hide = false;
            s.desk.mention_index = 0;
            s.desk.mention_scroll.set_offset(Default::default());
            cx.notify()
        })
        .detach();
        let fields = [
            cx.new(|cx| Input::new("API base URL", cx).single_line()),
            cx.new(|cx| Input::new("Model", cx).single_line()),
            cx.new(|cx| Input::new("API key · session only", cx).masked()),
        ];
        let mut s = Self {
            creative: creative::Creative::new(cx),
            flow: Default::default(),
            inspector: inspector::Inspector::new(cx),
            desk: activity::Desk::new(cx),
            review: None,
            project_tree: projects::Tree::new(cx),
            audio: engine::Audio::new(),
            editor: editor::Editor::new(cx),
            library: Default::default(),
            jobs: Default::default(),
            data,
            allow_save,
            find: chat::Find::new(cx),
            input,
            fields,
            settings: None,
            panel: settings::Panel::new(cx),
            checking: false,
            sidebar: true,
            sidebar_animation: None,
            theater: false,
            scroll: ScrollHandle::new(),
            frame: None,
            thumbs: vec![],
            length: 0.,
            resolution: (0, 0),
            error: String::new(),
            clock: None,
            worker: None,
            generation: 0,
            track: Default::default(),
            dragging: false,
            resizing: None,
        };
        let migrated = migrated | s.migrate_accent() | s.data.sync_library();
        let draft = s.chat().draft.clone();
        s.input.update(cx, |v, cx| v.set_value(draft, cx));
        if let Some(text) = warning {
            s.notice(text, cx)
        }
        s.start_autosave(cx);
        s.start_usage(cx);
        s.index_project(cx);
        s.load(cx);
        s.reveal_chat();
        if migrated {
            s.save();
        }
        if let Some(p) = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            s.import(p, cx)
        }
        s
    }
    fn chat(&self) -> &Chat {
        if let Some(r) = &self.review {
            return &r.temp;
        }
        &self.data.chats[self.data.active]
    }
    fn current(&mut self) -> &mut Chat {
        if let Some(r) = &mut self.review {
            return &mut r.temp;
        }
        &mut self.data.chats[self.data.active]
    }
    fn save(&mut self) {
        if !self.allow_save {
            return;
        }
        self.data.sync_library();
        self.jobs.prune(&self.data);
        if let Err(e) = recovery::store(&file(), &self.data) {
            self.error = format!("Could not save workspace: {e}")
        }
    }
    fn switch(&mut self, i: usize, cx: &mut Context<Self>) {
        self.close_inspector(cx);
        self.flow.targets.clear();
        self.close_library_page(cx);
        self.current().draft = self.input.read(cx).value();
        self.editor.dialog = None;
        self.editor.frames = false;
        self.panel.picker = None;
        let changed_project = self.chat().project != self.data.chats[i].project;
        self.editor.older = 0;
        if changed_project {
            self.reset_library(cx);
        }
        self.data.active = i;
        if changed_project {
            self.index_project(cx)
        }
        if self.current().id == 0 {
            self.current().id = next_id()
        }
        self.data.projects[self.data.chats[i].project].collapsed = false;
        self.reveal_chat();
        let draft = self.chat().draft.clone();
        self.input.update(cx, |v, cx| v.set_value(draft, cx));
        self.scroll.scroll_to_bottom();
        self.load(cx);
        self.save();
    }
    fn fresh(&mut self, cx: &mut Context<Self>) {
        self.fresh_in(self.library_project(), cx)
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        self.clock = None;
        self.audio.sync(None, 0., false, 0.);
        self.editor.wave.clear();
        self.dragging = false;
        self.editor.drag_start = None;
        self.error.clear();
        self.length = 0.;
        self.worker = None;
        self.generation += 1;
        for f in self.frame.take().into_iter().chain(self.thumbs.drain(..)) {
            cx.drop_image(f, None)
        }
        cx.notify();
        if !self.chat().demo && self.chat().path.is_none() {
            return;
        }
        let id = self.generation;
        let (tx, rx) = media::start(
            self.chat().path.clone(),
            self.chat().edit.parts.clone(),
            self.chat().edit.overlays.clone(),
            self.chat().edit.graphics.clone(),
        );
        self.worker = Some(tx);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if id != s.generation {
                            return false;
                        }
                        match event {
                            media::Event::Ready(d, w, h) => {
                                s.length = d;
                                s.resolution = (w, h);
                                if s.chat()
                                    .trim
                                    .is_some_and(|(a, b)| a < 0. || a >= b || b > d)
                                {
                                    s.current().trim = None
                                }
                                s.request(s.chat().time);
                                if s.review.is_none() {
                                    s.remember_duration();
                                    if w.max(h) > 1440
                                        && let Some(path) = s.chat().path.clone()
                                    {
                                        s.queue_media(path, true, cx);
                                    }
                                }
                            }
                            media::Event::Frame(f) => {
                                if let Some(old) = s.frame.replace(f) {
                                    cx.drop_image(old, None)
                                }
                            }
                            media::Event::Thumb(f) => s.thumbs.push(f),
                            media::Event::Wave(data) => s.editor.wave = data,
                            media::Event::Error(e) => {
                                s.error = e;
                                s.clock = None;
                                s.sync_sound();
                                s.worker = None
                            }
                        }
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach()
    }
    fn request(&mut self, t: f64) {
        let t = t.clamp(0., self.length);
        self.current().time = t;
        self.sync_sound();
        if let Some(tx) = &self.worker {
            let _ = tx.force_send(t);
        }
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.clock.take().is_none() && self.length > 0. {
            let (a, b) = self.chat().trim.unwrap_or((0., self.length));
            let mut t = self.chat().time;
            if t < a || t >= b - 0.001 {
                t = a
            }
            self.request(t);
            let start = Instant::now();
            self.clock = Some((start, t));
            // Schedule on the playback clock, independently of the display refresh rate.
            // A late decoder skips frames instead of building up playback latency.
            cx.spawn(async move |this, cx| {
                loop {
                    let deadline = (start.elapsed().as_secs_f64() * 30.).floor() + 1.;
                    let delay = (deadline / 30. - start.elapsed().as_secs_f64()).max(0.001);
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs_f64(delay))
                        .await;
                    if this
                        .update(cx, |s, cx| {
                            if s.clock.map(|(since, _)| since) != Some(start) {
                                return false;
                            }
                            let end = s.chat().trim.map_or(s.length, |r| r.1);
                            let time = t + start.elapsed().as_secs_f64();
                            if time >= end {
                                s.clock = None
                            }
                            s.request(time.min(end));
                            if s.clock.is_none() {
                                s.save();
                                cx.notify();
                                return false;
                            }
                            true
                        })
                        .ok()
                        != Some(true)
                    {
                        break;
                    }
                }
            })
            .detach();
        } else {
            self.save()
        }
        self.sync_sound();
        cx.notify()
    }
    fn seek(&mut self, t: f64, cx: &mut Context<Self>) {
        self.clock = None;
        if self.chat().trim.is_some_and(|(a, b)| t < a || t > b) {
            self.current().trim = None
        }
        self.request(t);
        cx.notify()
    }
    fn apply(&mut self, a: Action, cx: &mut Context<Self>) {
        match a {
            Action::CutOut(a, b) => {
                self.cut(a, b, true, cx);
                return;
            }
            Action::Seek(t) => self.seek(t, cx),
            Action::Trim(a, b) => {
                self.checkpoint();
                self.current().trim = Some((a, b));
                self.seek(a, cx);
                if !self.data.prefs.pause_cuts {
                    self.toggle(cx)
                }
            }
        }
        self.save()
    }
}
fn main() {
    gpui_platform::application()
        .with_assets(ui::Icons)
        .run(|cx| {
            input::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1340.), px(820.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(920.), px(580.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Lemon   /   Video Studio".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    let studio = cx.new(Studio::new);
                    let weak = studio.downgrade();
                    window.on_window_should_close(cx, move |_, cx| {
                        let _ = weak.update(cx, |s, cx| {
                            s.data.chats[s.data.active].draft = s.input.read(cx).value();
                            s.save();
                        });
                        true
                    });
                    studio
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true)
        });
}
