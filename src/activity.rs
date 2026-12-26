//! Project-index tasks are bounded separately from interactive chats and exports.
use super::*;
use crate::{analysis::Report, editor::Dialog, ui::*};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Scan,
    Proxy,
    Export,
}
impl Kind {
    fn glyph(self) -> &'static str {
        match self {
            Self::Scan => "sparkles",
            Self::Proxy => "monitor-play",
            Self::Export => "download",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Scan => "Analysis",
            Self::Proxy => "Proxy",
            Self::Export => "Export",
        }
    }
}
struct Job {
    id: u64,
    kind: Kind,
    path: PathBuf,
    label: String,
    started: bool,
    progress: f32,
    cancel: Arc<AtomicBool>,
    result: Option<Result<String, String>>,
}
impl Job {
    fn new(kind: Kind, path: PathBuf, label: String) -> Self {
        Self {
            id: next_id(),
            kind,
            path,
            label,
            started: kind == Kind::Export,
            progress: 0.,
            cancel: Arc::new(AtomicBool::new(false)),
            result: None,
        }
    }
}
pub struct Desk {
    tasks: Vec<Job>,
    pub reports: HashMap<PathBuf, Arc<Report>>,
    pub proxies: HashSet<PathBuf>,
    pub search: Entity<Input>,
    pub field: Entity<Input>,
    pub using_mention: bool,
    pub mention_hide: bool,
    pub mention_index: usize,
    pub mention_scroll: ScrollHandle,
    pub query: String,
    pub transcript_selection: Vec<usize>,
}
impl Desk {
    pub fn new(cx: &mut Context<Studio>) -> Self {
        let search =
            cx.new(|cx| Input::new("Search files, tags or spoken words", cx).single_line());
        let field = cx.new(|cx| Input::new("Enter text", cx));
        cx.observe(&search, |s, field, cx| {
            s.desk.query = field.read(cx).value();
            cx.notify()
        })
        .detach();
        cx.subscribe(&field, |s, _, _: &input::Submit, cx| s.commit_field(cx))
            .detach();
        Self {
            tasks: vec![],
            reports: Default::default(),
            proxies: Default::default(),
            search,
            field,
            using_mention: false,
            mention_hide: false,
            mention_index: 0,
            mention_scroll: ScrollHandle::new(),
            query: String::new(),
            transcript_selection: vec![],
        }
    }
    pub fn pending(&self, path: &Path, proxy: bool) -> bool {
        self.tasks.iter().any(|j| {
            j.path == path
                && j.kind == if proxy { Kind::Proxy } else { Kind::Scan }
                && j.result.is_none()
        })
    }
    pub fn working(&self) -> bool {
        self.tasks.iter().any(|j| j.result.is_none())
    }
    pub fn active_exports(&self) -> usize {
        self.tasks
            .iter()
            .filter(|j| j.kind == Kind::Export && j.result.is_none())
            .count()
    }
    fn add(&mut self, job: Job) {
        if self.tasks.len() >= 60 {
            let mut remove = self.tasks.len() - 48;
            self.tasks.retain(|j| {
                if remove > 0 && j.result.is_some() {
                    remove -= 1;
                    false
                } else {
                    true
                }
            });
        }
        self.tasks.push(job);
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        for job in &self.tasks {
            job.cancel.store(true, Ordering::Release)
        }
    }
}
impl Studio {
    pub fn register_export(
        &mut self,
        label: String,
        cx: &mut Context<Self>,
    ) -> (u64, Arc<AtomicBool>, async_channel::Sender<f32>) {
        let job = Job::new(Kind::Export, PathBuf::new(), label);
        let id = job.id;
        let cancel = job.cancel.clone();
        let (tx, rx) = async_channel::bounded::<f32>(1);
        self.desk.add(job);
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(p) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if let Some(job) = s.desk.tasks.iter_mut().find(|j| j.id == id) {
                            job.progress = p;
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(125))
                    .await;
            }
        })
        .detach();
        (id, cancel, tx)
    }
    pub fn finish_export(&mut self, id: u64, result: &Result<PathBuf, String>) {
        if let Some(job) = self.desk.tasks.iter_mut().find(|j| j.id == id) {
            job.result = Some(
                result
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .map_err(Clone::clone),
            );
        }
    }
    pub fn index_project(&mut self, cx: &mut Context<Self>) {
        let files = self
            .catalog()
            .iter()
            .map(|c| c.path.clone())
            .collect::<Vec<_>>();
        for path in files {
            self.queue_media(path, false, cx)
        }
    }
    pub fn queue_media(&mut self, path: PathBuf, proxy: bool, cx: &mut Context<Self>) {
        if self.desk.pending(&path, proxy)
            || if proxy {
                self.desk.proxies.contains(&path)
            } else {
                self.desk.reports.contains_key(&path)
            }
        {
            return;
        }
        let label = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.desk.add(Job::new(
            if proxy { Kind::Proxy } else { Kind::Scan },
            path,
            label,
        ));
        self.pump_media(cx);
        cx.notify();
    }
    fn pump_media(&mut self, cx: &mut Context<Self>) {
        for kind in [Kind::Scan, Kind::Proxy] {
            if self
                .desk
                .tasks
                .iter()
                .any(|j| j.kind == kind && j.started && j.result.is_none())
            {
                continue;
            }
            let Some(job) = self
                .desk
                .tasks
                .iter_mut()
                .find(|j| j.kind == kind && !j.started && j.result.is_none())
            else {
                continue;
            };
            job.started = true;
            let (id, path, cancel) = (job.id, job.path.clone(), job.cancel.clone());
            let (tx, rx) = async_channel::bounded(1);
            let worker_path = path.clone();
            let task = cx.background_executor().spawn(async move {
                let progress = |p: f32| {
                    let _ = tx.force_send(p.clamp(0., 1.));
                };
                let already_cached = proxy::cached(&worker_path).is_some();
                let result = if kind == Kind::Proxy {
                    if already_cached {
                        Ok(None)
                    } else {
                        proxy::generate(&worker_path, cancel, progress).map(|_| None)
                    }
                } else {
                    analysis::analyze(&worker_path, cancel, progress).map(|r| Some(Arc::new(r)))
                };
                (result, already_cached)
            });
            cx.spawn(async move |this, cx| {
                while let Ok(p) = rx.recv().await {
                    if this
                        .update(cx, |s, cx| {
                            if let Some(job) = s.desk.tasks.iter_mut().find(|j| j.id == id) {
                                job.progress = p;
                                if matches!(s.editor.dialog, Some(Dialog::Activity)) {
                                    cx.notify()
                                }
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(180))
                        .await
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                let (result, already_cached) = task.await;
                let _ = this.update(cx, |s, cx| {
                    if already_cached {
                        s.desk.proxies.insert(path.clone());
                    }
                    if let Some(job) = s.desk.tasks.iter_mut().find(|j| j.id == id) {
                        let outcome = match result {
                            _ if job.cancel.load(Ordering::Acquire) => Ok("Stopped".into()),
                            Ok(Some(report)) => {
                                let info = format!(
                                    "{} · {} · {}",
                                    counted(report.scenes.len(), "scene"),
                                    counted(report.highlights.len(), "highlight"),
                                    counted(report.speech.len(), "transcript line")
                                );
                                s.desk.reports.insert(path.clone(), report);
                                Ok(info)
                            }
                            Ok(None) => {
                                s.desk.proxies.insert(path.clone());
                                Ok("Ready for preview".into())
                            }
                            Err(e) => Err(e),
                        };
                        job.result = Some(outcome);
                        if kind == Kind::Proxy
                            && !already_cached
                            && s.desk.proxies.contains(&path)
                            && s.review.is_none()
                            && s.clock.is_none()
                            && s.chat().path.as_ref() == Some(&path)
                            && !s.dragging
                        {
                            s.load(cx)
                        }
                    }
                    if kind == Kind::Scan && s.desk.reports.contains_key(&path) {
                        s.analysis_ready(cx)
                    }
                    s.pump_media(cx);
                    cx.notify()
                });
            })
            .detach()
        }
    }
    fn cancel_media(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(j) = self.desk.tasks.iter_mut().find(|j| j.id == id) {
            j.cancel.store(true, Ordering::Release);
            if !j.started {
                j.result = Some(Ok("Stopped".into()))
            }
        }
        cx.notify()
    }
    pub fn activity_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let busy = self.data.chats.iter().filter(|c| c.busy).count()
            + self
                .desk
                .tasks
                .iter()
                .filter(|j| j.result.is_none())
                .count();
        button("activity")
            .h(px(35.))
            .justify_start()
            .px_3()
            .child(icon("layers", 16., MUTED))
            .child(div().flex_1().truncate().child("Activity"))
            .when(busy > 0, |v| {
                v.child(
                    bold()
                        .rounded_md()
                        .px_2()
                        .text_size(px(12.))
                        .bg(rgb(SELECTED))
                        .child(busy.to_string()),
                )
            })
            .on_click(cx.listener(|s, _, _, cx| s.show(Dialog::Activity, cx)))
    }
    pub fn activity_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut v = col().px_2().pb_2().gap_1();
        for (i, c) in self.data.chats.iter().enumerate().filter(|(_, c)| c.busy) {
            v = v.child(
                button(("job-chat", i))
                    .h(px(55.))
                    .px_3()
                    .justify_start()
                    .child(icon("bot", 16., MUTED))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(bold().truncate().child(c.name.clone()))
                            .child(muted().truncate().child(c.phase.clone())),
                    )
                    .child(icon("arrow-right", 14., INK))
                    .on_click(cx.listener(move |s, _, _, cx| s.switch(i, cx))),
            )
        }
        if self.desk.tasks.is_empty() && !self.data.chats.iter().any(|c| c.busy) {
            return v.child(
                muted()
                    .px_2()
                    .py_4()
                    .child("Imports, analysis, proxies, exports and agent tasks appear here."),
            );
        }
        let mut tasks = self.desk.tasks.iter().rev().collect::<Vec<_>>();
        tasks.sort_by_key(|j| (j.result.is_some(), !j.started));
        for job in tasks {
            let id = job.id;
            let text = match &job.result {
                Some(Ok(text)) | Some(Err(text)) => text.clone(),
                None if job.cancel.load(Ordering::Acquire) => "Stopping…".into(),
                None if !job.started => "Queued".into(),
                None if job.kind == Kind::Export => {
                    format!("Rendering · {:.0}%", job.progress * 100.)
                }
                None => format!("Working · {:.0}%", job.progress * 100.),
            };
            let pending = job.result.is_none();
            v = v.child(
                row()
                    .gap_3()
                    .px_2()
                    .py_2()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(icon(job.kind.glyph(), 16., MUTED))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(bold().truncate().child(format!(
                                "{} · {}",
                                job.kind.name(),
                                job.label
                            )))
                            .child(
                                muted()
                                    .when(job.result.as_ref().is_some_and(Result::is_err), |v| {
                                        v.text_color(rgb(0xb33731))
                                    })
                                    .child(text),
                            )
                            .when(pending && job.progress > 0., |v| {
                                v.child(
                                    div().h(px(3.)).bg(rgb(SELECTED)).rounded_full().child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .w(relative(job.progress))
                                            .bg(rgb(INK)),
                                    ),
                                )
                            }),
                    )
                    .when(pending, |v| {
                        v.child(
                            button(("cancel-task", id as usize))
                                .child(icon("x", 15., MUTED))
                                .on_click(cx.listener(move |s, _, _, cx| s.cancel_media(id, cx))),
                        )
                    }),
            );
        }
        v
    }
}
