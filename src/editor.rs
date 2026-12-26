//! A non-destructive edit is a sequence of source ranges with text and
//! notes on the output clock. Undo and named versions store metadata only.
use super::*;
use engine::Segment;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use transcript::Cue;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Style {
    pub name: String,
    pub font: usize,
    pub look: usize,
    pub transition: usize,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Overlay {
    #[serde(default = "crate::motion::Fx::pip")]
    pub fx: crate::motion::Fx,
    pub path: PathBuf,
    pub at: f64,
    pub start: f64,
    pub end: f64,
}
impl Default for Overlay {
    fn default() -> Self {
        Self {
            fx: crate::motion::Fx::pip(),
            path: PathBuf::new(),
            at: 0.,
            start: 0.,
            end: 0.,
        }
    }
}
impl Overlay {
    pub fn duration(&self) -> f64 {
        (self.end - self.start) / self.fx.rate()
    }
    pub fn finish(&self) -> f64 {
        self.at + self.duration()
    }
}
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Edit {
    pub parts: Vec<Segment>,
    pub overlays: Vec<Overlay>,
    pub graphics: Vec<crate::motion::Graphic>,
    pub music: Vec<Overlay>,
    pub cues: Vec<Cue>,
    pub notes: Vec<Cue>,
    pub title: String,
    pub style: Style,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Version {
    pub name: String,
    pub edit: Edit,
    path: Option<PathBuf>,
    demo: bool,
    time: f64,
    trim: Option<(f64, f64)>,
    revision: u64,
}
impl Chat {
    pub fn snapshot(&self, name: String) -> Version {
        Version {
            name,
            edit: self.edit.clone(),
            path: self.path.clone(),
            demo: self.demo,
            time: self.time,
            trim: self.trim,
            revision: self.media_revision,
        }
    }
    pub fn restore(&mut self, v: Version) {
        self.edit = v.edit;
        self.path = v.path;
        self.demo = v.demo;
        self.time = v.time;
        self.trim = v.trim;
        self.media_revision = v.revision;
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Text {
    Note,
    EditNote(usize),
    Caption(Option<usize>),
    Title,
    Version,
    Style,
}
#[derive(Clone, Copy)]
pub enum Dialog {
    Activity,
    Browser,
    Insights(usize),
    Brief(usize),
    Transcript,
    Rewrite(usize),
    Tools,
    History,
    Captions,
    Style,
    Notes,
    Text(Text),
    Clip(usize, Point<Pixels>),
    Message(usize, Point<Pixels>),
    Track(Point<Pixels>),
    Note(usize, Point<Pixels>),
    Overlay(usize, Point<Pixels>),
    Attach,
    Remove(usize),
    File(usize),
    RemoveFile(usize),
}
pub struct Editor {
    pub dialog: Option<Dialog>,
    pub text: Entity<Input>,
    pub muted: bool,
    pub wave: Vec<f32>,
    pub frames: bool,
    pub notice: Option<(u64, String)>,
    pub recognition: Option<Arc<AtomicBool>>,
    pub drag_start: Option<f64>,
    pub older: usize,
}
impl Editor {
    pub fn new(cx: &mut Context<Studio>) -> Self {
        let text = cx.new(|cx| Input::new("Enter text", cx).single_line());
        cx.subscribe(&text, |s, _, _: &input::Submit, cx| s.commit_text(cx))
            .detach();
        Self {
            dialog: None,
            text,
            muted: false,
            wave: vec![],
            frames: false,
            notice: None,
            recognition: None,
            drag_start: None,
            older: 0,
        }
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        if let Some(c) = self.recognition.take() {
            c.store(true, Ordering::Release)
        }
    }
}

pub fn slice(parts: &[Segment], a: f64, b: f64) -> Vec<Segment> {
    let mut at = 0.;
    let mut result = Vec::new();
    for s in parts {
        let next = at + s.duration();
        let start = a.max(at);
        let end = b.min(next);
        if end - start > 0.001 {
            result.push(Segment {
                fx: s.fx.sliced(start - at, end - at, s.duration()),
                path: s.path.clone(),
                start: s.start + (start - at) * s.fx.rate(),
                end: s.start + (end - at) * s.fx.rate(),
            })
        }
        at = next;
    }
    result
}
fn retime(cues: &[Cue], ranges: &[(f64, f64)]) -> Vec<Cue> {
    let mut out = Vec::new();
    let mut t = 0.;
    for &(a, b) in ranges {
        for c in cues {
            let start = c.start.max(a);
            let end = c.end.min(b);
            if end > start {
                out.push(Cue {
                    start: start - a + t,
                    end: end - a + t,
                    text: c.text.clone(),
                })
            }
        }
        t += b - a
    }
    out
}
impl Edit {
    pub fn ranged(&self, parts: &[Segment], ranges: &[(f64, f64)]) -> Self {
        let mut edit = self.clone();
        edit.parts = ranges
            .iter()
            .flat_map(|(a, b)| slice(parts, *a, *b))
            .collect();
        // Keep source offsets aligned with cuts, trims, reordering and exports.
        edit.slice_layers(self, ranges);
        edit.cues = retime(&self.cues, ranges);
        edit.notes = retime(&self.notes, ranges);
        edit
    }
}
impl Studio {
    pub fn parts(&self) -> Vec<Segment> {
        if !self.chat().edit.parts.is_empty() {
            return self.chat().edit.parts.clone();
        }
        self.chat()
            .path
            .iter()
            .map(|path| Segment {
                fx: Default::default(),
                path: path.clone(),
                start: 0.,
                end: self.length,
            })
            .collect()
    }
    pub fn overlay_clip(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.library_project() != self.chat().project {
            return;
        }
        self.close_library_page(cx);
        let Some(clip) = self.catalog().get(i).cloned() else {
            return;
        };
        let c = self.chat();
        if self.length <= 0. || clip.duration <= 0. {
            self.notice("Load a video and place the playhead first.", cx);
            return;
        }
        let at = c.time;
        let end = clip.duration.min(self.length - at);
        if end < 0.08 {
            self.notice("Place the playhead earlier in the timeline.", cx);
            return;
        }
        self.checkpoint();
        let layers = &mut self.current().edit.overlays;
        let position = layers.partition_point(|o| o.at < at);
        layers.insert(
            position,
            Overlay {
                fx: crate::motion::Fx::pip(),
                path: clip.path,
                at,
                start: 0.,
                end,
            },
        );
        self.changed(cx)
    }
    pub fn sync_sound(&self) {
        let c = self.chat();
        self.audio.sync_edit(
            &c.edit,
            c.path.as_deref(),
            c.time,
            self.clock.is_some() && !self.editor.muted,
        );
    }
    pub fn notice(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let key = next_id();
        self.editor.notice = Some((key, text.into()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.editor.notice.as_ref().is_some_and(|n| n.0 == key) {
                    s.editor.notice = None;
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub fn checkpoint(&mut self) {
        let c = self.current();
        if c.baseline.is_none() {
            c.baseline = Some(c.edit.clone());
        }
        if c.undo.len() >= 40 {
            c.undo.remove(0);
        }
        c.undo.push(c.snapshot(String::new()));
        c.redo.clear()
    }
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.current().media_revision = next_id();
        self.editor.dialog = None;
        self.editor.frames = false;
        self.load(cx);
        self.save();
        cx.notify()
    }
    pub fn history_step(&mut self, redo: bool, cx: &mut Context<Self>) {
        let c = self.current();
        let state = if redo { c.redo.pop() } else { c.undo.pop() };
        if let Some(state) = state {
            let current = c.snapshot(String::new());
            if redo {
                c.undo.push(current)
            } else {
                c.redo.push(current)
            }
            c.restore(state);
            self.load(cx);
            self.save();
            cx.notify()
        }
    }
    pub fn restore_version(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(v) = self.chat().versions.get(i).cloned() else {
            return;
        };
        self.checkpoint();
        self.current().restore(v);
        self.editor.dialog = None;
        self.load(cx);
        self.save();
        cx.notify()
    }
    pub fn cut(&mut self, a: f64, b: f64, remove: bool, cx: &mut Context<Self>) {
        if a < 0. || b > self.length + 0.001 || b - a < 0.04 {
            return;
        }
        if self.chat().demo {
            if remove {
                self.notice("Import a source video to remove a section.", cx)
            } else {
                self.apply(Action::Trim(a, b), cx)
            }
            return;
        }
        let spans = if remove {
            vec![(0., a), (b, self.length)]
        } else {
            vec![(a, b)]
        };
        self.rebuild(&spans, if remove { a } else { 0. }, cx)
    }
    pub(crate) fn rebuild(&mut self, ranges: &[(f64, f64)], time: f64, cx: &mut Context<Self>) {
        let edit = self.chat().edit.ranged(&self.parts(), ranges);
        if edit.parts.is_empty() {
            self.notice("Keep at least one clip on the timeline.", cx);
            return;
        }
        self.checkpoint();
        let c = self.current();
        c.time = time;
        c.trim = None;
        c.path = Some(edit.parts[0].path.clone());
        c.edit = edit;
        self.changed(cx)
    }
    pub fn split(&mut self, cx: &mut Context<Self>) {
        let t = self.chat().time;
        if t < 0.04 || t >= self.length - 0.04 || self.chat().demo {
            self.notice("Place the playhead inside an imported clip.", cx);
            return;
        }
        self.rebuild(&[(0., t), (t, self.length)], t, cx)
    }
    pub fn reorder(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let mut at = 0.;
        let mut ranges: Vec<_> = self
            .parts()
            .iter()
            .map(|s| {
                let start = at;
                at += s.duration();
                (start, at)
            })
            .collect();
        if from == to || from >= ranges.len() || to >= ranges.len() {
            return;
        }
        let range = ranges.remove(from);
        ranges.insert(to, range);
        self.rebuild(&ranges, 0., cx)
    }
    pub fn show(&mut self, dialog: Dialog, cx: &mut Context<Self>) {
        self.clock = None;
        self.sync_sound();
        self.panel.picker = None;
        self.panel.tip = None;
        self.editor.dialog = Some(dialog);
        cx.notify()
    }
    pub fn prompt_text(&mut self, t: Text, w: &mut Window, cx: &mut Context<Self>) {
        let edit = &self.chat().edit;
        let value = match t {
            Text::Title => edit.title.clone(),
            Text::EditNote(i) => edit
                .notes
                .get(i)
                .map(|c| c.text.clone())
                .unwrap_or_default(),
            Text::Caption(Some(i)) => edit.cues.get(i).map(|c| c.text.clone()).unwrap_or_default(),
            _ => String::new(),
        };
        self.editor.text.update(cx, |v, cx| v.set_value(value, cx));
        self.editor.text.focus_handle(cx).focus(w, cx);
        self.show(Dialog::Text(t), cx)
    }
    pub fn commit_text(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Text(t)) = self.editor.dialog else {
            return;
        };
        let text = self.editor.text.read(cx).value().trim().to_string();
        if text.is_empty() && !matches!(t, Text::Title | Text::EditNote(_) | Text::Caption(Some(_)))
        {
            return;
        }
        let c = self.chat();
        let (start, end) = c.trim.unwrap_or((c.time, (c.time + 3.).min(self.length)));
        if !matches!(t, Text::Version | Text::Style) {
            self.checkpoint()
        }
        match t {
            Text::Note => {
                let notes = &mut self.current().edit.notes;
                notes.push(Cue { start, end, text });
                notes.sort_by(|a, b| a.start.total_cmp(&b.start))
            }
            Text::EditNote(i) => {
                let notes = &mut self.current().edit.notes;
                if i < notes.len() {
                    if text.is_empty() {
                        notes.remove(i);
                    } else {
                        notes[i].text = text
                    }
                }
            }
            Text::Title => self.current().edit.title = text,
            Text::Style => {
                let mut style = self.chat().edit.style.clone();
                style.name = text;
                self.data.styles.retain(|s| s.name != style.name);
                self.data.styles.push(style);
            }
            Text::Version => {
                let v = self.chat().snapshot(text);
                self.current().versions.push(v)
            }
            Text::Caption(index) => {
                let cues = &mut self.current().edit.cues;
                if let Some(i) = index {
                    if i < cues.len() {
                        if text.is_empty() {
                            cues.remove(i);
                        } else {
                            cues[i].text = text
                        }
                    }
                } else if end > start {
                    cues.push(Cue { start, end, text });
                    cues.sort_by(|a, b| a.start.total_cmp(&b.start))
                }
            }
        }
        self.editor.dialog = None;
        self.save();
        cx.notify();
        let view = cx.entity_id();
        let field = self.editor.text.focus_handle(cx);
        let composer = self.input.focus_handle(cx);
        cx.defer(move |cx| {
            cx.with_window(view, |window, cx| {
                if field.is_focused(window) {
                    composer.focus(window, cx)
                }
            });
        });
    }
    pub fn dismiss_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editor.dialog.take().is_none() {
            return false;
        }
        if self.library.page.is_some() {
            self.panel.focus.focus(w, cx)
        } else {
            self.input.focus_handle(cx).focus(w, cx);
        }
        cx.notify();
        true
    }
    pub fn editor_shortcut(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.settings.is_some() || self.editor.dialog.is_some() || self.panel.picker.is_some() {
            return false;
        }
        let key = &e.keystroke;
        if self.inspector_shortcut(e, w, cx) {
            return true;
        }
        if self.inspector_typing(w, cx) {
            return false;
        }
        let typing = self.input.focus_handle(cx).is_focused(w);
        match (key.modifiers.control, key.key.as_str()) {
            (true, "o") => self.browse(cx),
            (true, "l") => self.toggle_library_page(w, cx),
            (true, "n") => self.fresh(cx),
            (true, "e") => self.export(false, cx),
            (true, "z") if !typing || self.input.read(cx).value().is_empty() => {
                self.history_step(key.modifiers.shift, cx)
            }
            (true, "y") => self.history_step(true, cx),
            (false, "space") if !typing => self.toggle(cx),
            (false, "escape") if self.theater => {
                self.theater = false;
                cx.notify()
            }
            _ => return false,
        }
        true
    }
    pub fn recognize(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.editor.recognition.take() {
            job.store(true, Ordering::Release);
            cx.notify();
            return;
        }
        let (id, rev) = (self.chat().id, self.chat().media_revision);
        let parts = self.parts();
        if parts.is_empty() {
            self.notice("Import a video with audio first.", cx);
            return;
        }
        let original = self.chat().edit.cues.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.editor.recognition = Some(cancel.clone());
        cx.notify();
        let stop = cancel.clone();
        let task = cx.background_executor().spawn(async move {
            let mut previous = std::collections::HashMap::new();
            let mut cues = Vec::new();
            let mut offset = 0.;
            for s in parts {
                if !previous.contains_key(&s.path) {
                    previous.insert(
                        s.path.clone(),
                        transcript::transcribe(&s.path, stop.clone())?,
                    );
                }
                for mut cue in retime(&previous[&s.path], &[(s.start, s.end)]) {
                    cue.start = offset + cue.start / s.fx.rate();
                    cue.end = offset + cue.end / s.fx.rate();
                    cues.push(cue)
                }
                offset += s.duration();
            }
            Ok::<_, String>(cues)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                s.editor.recognition = None;
                if s.review.is_none()
                    && s.chat().id == id
                    && s.chat().media_revision == rev
                    && s.chat().edit.cues == original
                    && !matches!(s.editor.dialog, Some(Dialog::Text(Text::Caption(_))))
                {
                    s.attach_cues(result, cx)
                } else {
                    s.notice(
                        "The active timeline or captions changed. No captions were replaced.",
                        cx,
                    )
                }
            });
        })
        .detach()
    }
    fn attach_cues(&mut self, result: Result<Vec<Cue>, String>, cx: &mut Context<Self>) {
        match result {
            Ok(cues) => {
                let cues = retime(&cues, &[(0., self.length)]);
                if cues.is_empty() {
                    self.notice("No captions in the current timeline.", cx);
                    return;
                }
                self.checkpoint();
                let count = cues.len();
                self.current().edit.cues = cues;
                self.save();
                self.notice(format!("Added {count} captions"), cx)
            }
            Err(e) => self.notice(e, cx),
        }
    }
    pub fn import_subtitles(&mut self, cx: &mut Context<Self>) {
        let project = self.data.projects[self.chat().project].id;
        let id = self.chat().id;
        let rev = self.chat().media_revision;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import SRT or VTT".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let result = transcript::load(path);
                let _ = this.update(cx, |s, cx| {
                    if result.is_ok() {
                        s.import_into((project, None), vec![path.clone()], cx)
                    }
                    if s.review.is_none() && s.chat().id == id && s.chat().media_revision == rev {
                        s.attach_cues(result, cx)
                    }
                });
            }
        })
        .detach()
    }
    pub fn export(&mut self, subtitles: bool, cx: &mut Context<Self>) {
        if self.length <= 0. {
            return;
        }
        let (a, b) = self.chat().trim.unwrap_or((0., self.length));
        let demo = self.chat().demo;
        let exporting = (self.chat().id, self.chat().snapshot(String::new()));
        let mut edit = self.chat().edit.ranged(&self.parts(), &[(a, b)]);
        if subtitles && edit.cues.is_empty() {
            self.notice("Add captions before exporting SRT.", cx);
            return;
        }
        let dir = std::env::home_dir().unwrap_or_default().join("Videos");
        let dest = cx.prompt_for_new_path(
            &dir,
            Some(if subtitles { "Lemon.srt" } else { "Lemon.mp4" }),
        );
        self.editor.dialog = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = dest.await else {
                return;
            };
            let ext = if subtitles { "srt" } else { "mp4" };
            if path.extension().is_none() {
                path.set_extension(ext);
            }
            if path
                .extension()
                .is_none_or(|v| !v.eq_ignore_ascii_case(ext))
            {
                let _ = this.update(cx, |s, cx| {
                    s.notice(format!("Choose a .{ext} filename."), cx)
                });
                return;
            }
            let label = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let Ok((job, cancel, tx)) = this.update(cx, |s, cx| s.register_export(label, cx))
            else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    if cancel.load(Ordering::Acquire) {
                        return Err("Cancelled".into());
                    }
                    if subtitles {
                        use std::io::Write;
                        let mut f = std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
                        f.write_all(transcript::srt(&edit.cues).as_bytes())
                            .map_err(|e| e.to_string())?;
                    } else {
                        let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
                        if demo {
                            let src = folder.path().join("Afterglow.mp4");
                            engine::render_demo(&src)?;
                            edit.parts = vec![Segment {
                                fx: Default::default(),
                                path: src,
                                start: a,
                                end: b,
                            }];
                            if edit.title.is_empty() {
                                edit.title = "Afterglow".into()
                            }
                        }
                        graphics::render_job(
                            std::mem::take(&mut edit.parts),
                            edit,
                            path.clone(),
                            cancel,
                            move |p| {
                                let _ = tx.force_send(p);
                            },
                        )?;
                    }
                    Ok::<_, String>(path)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.finish_export(job, &result);
                s.notice(
                    match result {
                        Ok(p)
                            if !s.data.chats.iter().any(|c| {
                                c.id == exporting.0
                                    && c.edit == exporting.1.edit
                                    && c.trim == exporting.1.trim
                                    && c.path == exporting.1.path
                                    && c.demo == exporting.1.demo
                            }) =>
                        {
                            format!("Exported earlier edit · {}", p.display())
                        }
                        Ok(p) => format!("Exported · {}", p.display()),
                        Err(e) if e == "Cancelled" => "Export stopped".into(),
                        Err(e) => format!("Export failed · {e}"),
                    },
                    cx,
                )
            });
        })
        .detach()
    }
}
#[cfg(test)]
mod tests {
    use super::{Cue, Edit, Segment};
    #[test]
    fn retime_second_video_track() {
        let mut e = Edit::default();
        e.overlays.push(super::Overlay {
            fx: crate::motion::Fx::pip(),
            path: "other".into(),
            at: 2.,
            start: 1.,
            end: 7.,
        });
        let r = e.ranged(&[], &[(0., 3.), (5., 10.)]);
        assert_eq!(r.overlays.len(), 2);
        assert_eq!(
            (r.overlays[0].at, r.overlays[0].start, r.overlays[0].end),
            (2., 1., 2.)
        );
        assert_eq!(
            (r.overlays[1].at, r.overlays[1].start, r.overlays[1].end),
            (3., 4., 7.)
        );
    }
    #[test]
    fn cut_across_clips_and_retime_subtitles() {
        let parts = vec![
            Segment {
                fx: Default::default(),
                path: "a".into(),
                start: 3.,
                end: 8.,
            },
            Segment {
                fx: Default::default(),
                path: "b".into(),
                start: 0.,
                end: 5.,
            },
        ];
        let mut e = Edit::default();
        e.cues.push(Cue {
            start: 6.,
            end: 9.,
            text: "Hello".into(),
        });
        let cut = e.ranged(&parts, &[(0., 2.), (7., 10.)]);
        assert_eq!(cut.parts[0].end, 5.);
        assert_eq!(cut.parts[1].start, 2.);
        assert_eq!(cut.cues[0].start, 2.);
        assert_eq!(cut.cues[0].end, 4.);
    }
}
