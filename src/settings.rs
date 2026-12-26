use super::*;
use std::time::Duration;
use ui::*;
mod drawer;
mod meters;
mod picker;

const CLI: [Provider; 2] = [Provider::Codex, Provider::Claude];
const API: [Provider; 2] = [Provider::Ollama, Provider::Compatible];
const OK: u32 = 0x238636;
const RED: u32 = 0xb73332;
const SOFT: u32 = 0xf9faf9;
const OUTLINE: u32 = 0xdedfde;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    // The default remains in Workspace.config so existing installs keep working.
    others: Vec<Config>,
    accent: usize,
    lemon_accent: bool,
    pub pause_cuts: bool,
    pub hide_ticks: bool,
    reduce_motion: bool,
}
#[derive(Default)]
struct Account {
    windows: usage::Usage,
    models: Vec<usage::ModelInfo>,
    pending: bool,
    error: Option<String>,
    request: usize,
    queries: u64,
    tokens: Option<u64>,
    missing_counts: bool,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Tab {
    Appearance,
    Playback,
    Storage,
    #[default]
    Ai,
    Endpoints,
}
pub(crate) struct Panel {
    pub focus: FocusHandle,
    search: Entity<Input>,
    pub picker: Option<Provider>,
    effort_track: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub sliding: bool,
    pub tip: Option<Provider>,
    accounts: [Account; 5],
    tab: Tab,
    status: Option<Result<String, String>>,
    options: bool,
    scroll: ScrollHandle,
}
impl Panel {
    pub fn new(cx: &mut Context<Studio>) -> Self {
        let search = cx.new(|cx| Input::new("Search settings", cx).single_line());
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            focus: cx.focus_handle(),
            search,
            picker: None,
            effort_track: Default::default(),
            sliding: false,
            tip: None,
            accounts: Default::default(),
            tab: Tab::Ai,
            status: None,
            options: false,
            scroll: ScrollHandle::new(),
        }
    }
}
impl Workspace {
    // The provider's model is the initial choice for new chats. Existing chats
    // with a selection keep their own model, even after the provider changes.
    fn remember_model(&mut self, provider: Provider, model: &str) {
        if !CLI.contains(&provider) {
            return;
        }
        if let Some(profile) = std::iter::once(&mut self.config)
            .chain(self.prefs.others.iter_mut())
            .find(|profile| profile.provider == provider)
        {
            profile.model = model.to_owned();
        }
    }
    fn profile(&self, p: Provider) -> Option<&Config> {
        std::iter::once(&self.config)
            .chain(self.prefs.others.iter())
            .find(|c| c.provider == p)
    }
    fn enable(&mut self, c: Config, make_default: bool) {
        let p = c.provider;
        self.prefs.others.retain(|other| other.provider != p);
        if make_default || self.config.provider == p {
            let previous = std::mem::replace(&mut self.config, c);
            if previous.provider != p && previous.provider != Provider::Offline {
                self.prefs.others.push(previous);
            }
        } else if p != Provider::Offline {
            self.prefs.others.push(c)
        }
    }
    fn disconnect(&mut self, p: Provider) {
        self.prefs.others.retain(|c| c.provider != p);
        if self.config.provider == p {
            self.config = self.prefs.others.pop().unwrap_or_default()
        }
        for chat in &mut self.chats {
            if chat.selection.as_ref().is_some_and(|(id, _)| *id == p) {
                // Never silently reroute the contents of a disconnected chat to another service.
                chat.selection = Some((Provider::Offline, String::new()));
                chat.effort = None;
            }
        }
    }
}
#[cfg(test)]
mod model_preferences {
    use super::{Config, Provider, Workspace};
    #[test]
    fn provider_models_survive_reopen_independently() {
        let mut data = Workspace::default();
        data.enable(Config::for_provider(Provider::Codex), true);
        data.enable(Config::for_provider(Provider::Claude), false);
        data.chats[0].selection = Some((Provider::Claude, "sonnet".into()));
        data.remember_model(Provider::Codex, "gpt-test");
        data.remember_model(Provider::Claude, "opus");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        crate::recovery::store(&path, &data).unwrap();
        let (mut opened, _, warning) = crate::recovery::open(&path);
        assert!(warning.is_none());
        assert_eq!(opened.config.model, "gpt-test");
        assert_eq!(opened.profile(Provider::Claude).unwrap().model, "opus");
        assert_eq!(
            opened.chats[0].selection,
            Some((Provider::Claude, "sonnet".into()))
        );
        opened.remember_model(Provider::Claude, "");
        assert!(opened.profile(Provider::Claude).unwrap().model.is_empty());
        opened.disconnect(Provider::Claude);
        opened.remember_model(Provider::Claude, "opus");
        assert!(opened.profile(Provider::Claude).is_none());
    }
}
impl Studio {
    fn account(&self, p: Provider) -> &Account {
        &self.panel.accounts[p as usize]
    }
    fn enabled(&self, p: Provider) -> bool {
        p == Provider::Offline || self.data.profile(p).is_some()
    }
    pub(crate) fn active_config(&self) -> Config {
        let mut config = if let Some((p, model)) = &self.chat().selection {
            let mut profile = self.data.profile(*p).cloned().unwrap_or_default();
            if CLI.contains(p) {
                profile.model = model.clone()
            }
            profile
        } else {
            self.data.config.clone()
        };
        config.effort = self
            .chat()
            .effort
            .as_ref()
            .filter(|level| self.effort_levels(&config).contains(&level.as_str()))
            .cloned();
        config
    }
    pub(crate) fn start_usage(&mut self, cx: &mut Context<Self>) {
        self.refresh_all(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(300))
                    .await;
                if this.update(cx, |s, cx| s.refresh_all(cx)).is_err() {
                    break;
                }
            }
        })
        .detach()
    }
    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        for p in CLI {
            self.refresh(p, cx)
        }
    }
    fn refresh(&mut self, p: Provider, cx: &mut Context<Self>) {
        if !CLI.contains(&p) || !self.enabled(p) || self.account(p).pending {
            return;
        }
        let account = &mut self.panel.accounts[p as usize];
        account.request += 1;
        let request = account.request;
        account.pending = true;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { usage::snapshot(p) });
        cx.spawn(async move |this, cx| {
            let (limits, models) = task.await;
            let _ = this.update(cx, |s, cx| {
                let a = &mut s.panel.accounts[p as usize];
                if a.request != request {
                    return;
                }
                a.pending = false;
                a.error = limits.as_ref().err().cloned();
                a.windows = limits.unwrap_or_default();
                if let Ok(models) = models {
                    a.models = models
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(crate) fn record_usage(
        &mut self,
        p: Provider,
        tokens: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let a = &mut self.panel.accounts[p as usize];
        a.queries += 1;
        if let Some(t) = tokens {
            a.tokens = Some(a.tokens.unwrap_or_default().saturating_add(t))
        } else {
            a.missing_counts = true
        }
        self.refresh(p, cx)
    }
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        let p = self.active_config().provider;
        self.configure(
            if p == Provider::Offline {
                Provider::Codex
            } else {
                p
            },
            cx,
        )
    }
    pub(crate) fn configure(&mut self, p: Provider, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.panel.tab = if CLI.contains(&p) {
            Tab::Ai
        } else {
            Tab::Endpoints
        };
        self.panel.picker = None;
        self.panel.tip = None;
        self.panel.options = false;
        self.panel.status = None;
        self.panel.scroll.set_offset(Default::default());
        self.panel
            .search
            .update(cx, |v, cx| v.set_value(String::new(), cx));
        self.settings = Some(p);
        let c = self
            .data
            .profile(p)
            .cloned()
            .unwrap_or_else(|| Config::for_provider(p));
        for (field, value) in self.fields.iter().zip([c.endpoint, c.model, c.api_key]) {
            field.update(cx, |v, cx| v.set_value(value, cx))
        }
        cx.notify()
    }
    fn connect(&mut self, cx: &mut Context<Self>) {
        let Some(provider) = self.settings else {
            return;
        };
        if self.checking {
            return;
        }
        let [endpoint, model, api_key] = self
            .fields
            .each_ref()
            .map(|f| f.read(cx).value().trim().to_owned());
        let c = Config {
            provider,
            endpoint,
            model,
            api_key,
            effort: None,
        };
        self.checking = true;
        self.panel.status = None;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { (agent::check(&c), c) });
        cx.spawn(async move |this, cx| {
            let (r, c) = task.await;
            let _ = this.update(cx, |s, cx| {
                s.checking = false;
                match r {
                    Ok(_) => {
                        let first = s.data.config.provider == Provider::Offline
                            && s.data.prefs.others.is_empty();
                        s.data.enable(c, first);
                        s.save();
                        s.refresh(provider, cx);
                        s.panel.status = Some(Ok("Connected".into()));
                    }
                    Err(e) => s.panel.status = Some(Err(e)),
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn disconnect(&mut self, p: Provider, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.editor.frames = false;
        self.data.disconnect(p);
        let a = &mut self.panel.accounts[p as usize];
        *a = Account {
            request: a.request + 1,
            ..Default::default()
        };
        self.configure(p, cx);
        self.save()
    }
    fn close_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self.panel.options = false;
        self.panel.picker = None;
        self.fields[2].update(cx, |v, cx| v.set_value(String::new(), cx));
        if self.review.is_some() || self.library.page.is_some() {
            self.panel.focus.focus(w, cx);
        } else {
            self.input.focus_handle(cx).focus(w, cx);
        }
        cx.notify()
    }
    pub(crate) fn shortcuts(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = &e.keystroke;
        if self.flow.open {
            if key.key == "escape" {
                self.flow.open = false;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.panel.picker.is_some() && matches!(key.key.as_str(), "left" | "right") {
            self.nudge_effort(key.key == "right", cx);
            cx.stop_propagation();
            return;
        }
        if self.review.is_some() {
            if self.settings.is_some() {
                if key.key == "escape" {
                    if self.panel.options {
                        self.panel.options = false;
                        cx.notify()
                    } else {
                        self.close_panel(w, cx)
                    }
                    cx.stop_propagation()
                }
                return;
            }
            match key.key.as_str() {
                "escape" => self.end_review(false, cx),
                "space" => self.toggle(cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        if self.mention_key(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if key.key == "escape"
            && (self.mention_query(cx).is_some() || self.recipe_query(cx).is_some())
        {
            self.desk.mention_hide = true;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if key.key == "escape" && (self.close_project_overlay(cx) || self.dismiss_editor(w, cx)) {
            cx.stop_propagation();
            return;
        }
        if self.project_overlay_open() || self.editor.dialog.is_some() {
            return;
        }
        if self.library.page.is_some() && self.settings.is_none() {
            match (key.modifiers.control, key.key.as_str()) {
                (true, "o") => self.browse(cx),
                (true, "l") | (false, "escape") => {
                    self.close_library_page(cx);
                    self.input.focus_handle(cx).focus(w, cx);
                }
                (true, "f") => self.desk.search.focus_handle(cx).focus(w, cx),
                (true, "n") => self.fresh(cx),
                (true, ",") => self.open_settings(cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if self.finding() {
            if key.key == "escape" {
                self.close_find(w, cx);
                cx.stop_propagation()
            }
            return;
        }
        if key.modifiers.control && key.key == "f" && self.settings.is_none() && !self.theater {
            self.open_find(w, cx);
            cx.stop_propagation();
            return;
        }
        if self.editor_shortcut(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if key.key == "escape" && (self.settings.is_some() || self.panel.picker.is_some()) {
            if self.panel.options {
                self.panel.options = false;
                cx.notify()
            } else {
                self.close_panel(w, cx)
            }
            cx.stop_propagation()
        } else if key.modifiers.control && key.key == "," {
            self.open_settings(cx);
            cx.stop_propagation()
        }
    }
}
#[derive(Clone, Copy)]
struct Accent {
    base: u32,
    ink: u32,
    tint: u32,
    fg: u32,
}
const COLORS: [(&str, Accent); 6] = [
    (
        "Green",
        Accent {
            base: 0x238636,
            ink: INK,
            tint: SELECTED,
            fg: WHITE,
        },
    ),
    (
        "Blue",
        Accent {
            base: 0x1b62c5,
            ink: INK,
            tint: SELECTED,
            fg: WHITE,
        },
    ),
    (
        "Violet",
        Accent {
            base: 0x7042c4,
            ink: INK,
            tint: SELECTED,
            fg: WHITE,
        },
    ),
    (
        "Orange",
        Accent {
            base: 0xff8a30,
            ink: INK,
            tint: SELECTED,
            fg: INK,
        },
    ),
    (
        "Yellow",
        Accent {
            base: 0xffe570,
            ink: INK,
            tint: SELECTED,
            fg: INK,
        },
    ),
    (
        "Pink",
        Accent {
            base: 0xb32971,
            ink: INK,
            tint: SELECTED,
            fg: WHITE,
        },
    ),
];
impl Studio {
    pub(crate) fn motion(&self) -> bool {
        !self.data.prefs.reduce_motion
    }
    pub(crate) fn accent_fill(&self) -> u32 {
        self.accent().base
    }
    pub(crate) fn accent_tint(&self) -> u32 {
        self.accent().tint
    }
    pub(crate) fn accent_text(&self) -> u32 {
        self.accent().fg
    }
    pub(crate) fn accent_label(&self) -> u32 {
        self.accent().ink
    }
    pub(crate) fn migrate_accent(&mut self) -> bool {
        if self.data.prefs.lemon_accent {
            return false;
        }
        self.data.prefs.lemon_accent = true;
        self.data.prefs.accent = 4;
        true
    }
    fn accent(&self) -> Accent {
        COLORS[self.data.prefs.accent.min(COLORS.len() - 1)].1
    }
}
fn hint(label: impl Into<SharedString>) -> Div {
    muted().line_height(px(18.)).child(label.into())
}
fn caption(label: impl Into<SharedString>) -> Div {
    bold().text_size(px(14.)).child(label.into())
}
fn title(p: Provider) -> &'static str {
    if p == Provider::Codex {
        "ChatGPT"
    } else {
        provider(p)
    }
}
fn service(p: Provider) -> &'static str {
    if p == Provider::Claude {
        "Claude Code"
    } else {
        provider(p)
    }
}
fn mark(p: Provider, n: f32) -> Svg {
    let paths=match p{
        Provider::Codex=>(0..6).map(|i|format!(r#"<path transform="rotate({} 12 12)" d="M8.2 14.2V7.4a5.5 5.5 0 0 1 10.1-3M8.2 9.8l5.9-3.4" stroke="black" stroke-width="1.85" fill="none" stroke-linecap="round"/>"#,i*60)).collect::<String>(),
        Provider::Claude=>(0..12).map(|i|format!(r#"<path transform="rotate({} 12 12)" d="M10.9 12 10 1.4 13 1 13 12Z"/>"#,i*30)).collect(),
        Provider::Ollama=>return icon("cpu",n,INK),
        Provider::Compatible=>return icon("plug",n,INK),
        Provider::Offline=>return icon("laptop",n,MUTED),
    };
    svg().size(px(n)).flex_shrink_0().text_color(rgb(if p==Provider::Claude{0xd97757}else{INK})).data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">{paths}</svg>"#).as_bytes())
}
fn radio(_a: Accent, on: bool) -> Div {
    row()
        .justify_center()
        .size(px(15.))
        .rounded_full()
        .border_1()
        .border_color(rgb(if on { INK } else { 0xb9bbbe }))
        .when(on, |v| {
            v.child(div().size(px(9.)).rounded_full().bg(rgb(INK)))
        })
}
