//! Local project catalog. Existing references are preserved. New imports are
//! copied once into managed storage and shared by every chat in the project.
use super::*;
use crate::{
    editor::{Dialog, Edit},
    engine::Segment,
    ui::*,
};
use std::{collections::HashMap, fs, path::Path};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Clip {
    pub path: PathBuf,
    pub duration: f64,
    original: Option<PathBuf>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ProjectFile {
    pub path: PathBuf,
    pub original: PathBuf,
    pub bytes: u64,
}
impl Clip {
    fn linked(path: PathBuf) -> Self {
        Self {
            path,
            duration: 0.,
            original: None,
        }
    }
    fn matches(&self, path: &Path) -> bool {
        self.path == path || self.original.as_deref() == Some(path)
    }
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn segment(&self) -> Segment {
        Segment {
            fx: Default::default(),
            path: self.path.clone(),
            start: 0.,
            end: self.duration,
        }
    }
}
#[derive(Default)]
pub struct Library {
    pub open: bool,
    pub page: Option<u64>,
    pub list: bool,
    pub alphabetical: bool,
    pending: HashMap<u64, usize>,
    pub posters: HashMap<PathBuf, media::Picture>,
    loading: Option<u64>,
    failed: std::collections::HashSet<PathBuf>,
}
impl Workspace {
    pub fn sync_library(&mut self) -> bool {
        let mut changed = false;
        for p in &mut self.projects {
            if p.id == 0 {
                p.id = next_id();
                changed = true
            }
        }
        for c in &mut self.chats {
            if c.id == 0 {
                c.id = next_id();
                changed = true
            }
            let lib = &mut self.projects[c.project].library;
            for path in c
                .path
                .iter()
                .chain(c.edit.parts.iter().map(|s| &s.path))
                .chain(c.edit.overlays.iter().map(|o| &o.path))
            {
                if !lib.iter().any(|v| v.path == *path) {
                    lib.push(Clip::linked(path.clone()));
                    changed = true;
                }
            }
        }
        changed
    }
}
fn ingest(src: PathBuf, root: &Path) -> anyhow::Result<Clip> {
    let duration = video::open(src.clone())
        .map_err(anyhow::Error::msg)?
        .duration;
    let path = copy_into_project(&src, root)?;
    Ok(Clip {
        path,
        original: Some(src),
        duration,
    })
}
fn copy_into_project(src: &Path, root: &Path) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(src.is_file(), "Choose a file.");
    let name = src
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("Invalid file name"))?;
    let folder = root.join(next_id().to_string());
    fs::create_dir_all(&folder)?;
    let path = folder.join(name);
    let mut staged = tempfile::NamedTempFile::new_in(&folder)?;
    let mut input = fs::File::open(src)?;
    std::io::copy(&mut input, &mut staged)?;
    staged.persist_noclobber(&path)?;
    Ok(path)
}
enum Imported {
    Video(Clip),
    File(ProjectFile),
}
fn import_one(src: PathBuf, root: &Path) -> anyhow::Result<Imported> {
    let ext = src
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if matches!(
        ext.as_str(),
        "mov"
            | "mp4"
            | "m4v"
            | "mkv"
            | "webm"
            | "avi"
            | "wmv"
            | "m2ts"
            | "ts"
            | "mpeg"
            | "mpg"
            | "mts"
            | "3gp"
            | "flv"
            | "mxf"
            | "asf"
            | "ogv"
            | "hevc"
            | "vob"
    ) {
        return ingest(src, root).map(Imported::Video);
    }
    let path = copy_into_project(&src, root)?;
    let bytes = path.metadata()?.len();
    Ok(Imported::File(ProjectFile {
        original: src,
        path,
        bytes,
    }))
}
impl Studio {
    pub fn library_project(&self) -> usize {
        self.library
            .page
            .and_then(|id| self.data.projects.iter().position(|p| p.id == id))
            .unwrap_or(self.chat().project)
    }
    pub fn library_pending(&self) -> usize {
        self.library
            .pending
            .get(&self.data.projects[self.library_project()].id)
            .copied()
            .unwrap_or(0)
    }
    pub fn asset_count(&self) -> usize {
        let p = &self.data.projects[self.library_project()];
        p.library.len() + p.files.len()
    }
    pub fn catalog(&self) -> &[Clip] {
        &self.data.projects[self.library_project()].library
    }
    pub fn remember_duration(&mut self) {
        if self.chat().edit.parts.len() > 1 {
            return;
        }
        let Some(path) = self.chat().path.clone() else {
            return;
        };
        if !self.chat().edit.parts.is_empty() {
            return;
        }
        let project = self.chat().project;
        if let Some(c) = self.data.projects[project]
            .library
            .iter_mut()
            .find(|c| c.path == path && c.duration == 0.)
        {
            c.duration = self.length;
            self.save()
        }
    }
    pub fn browse(&mut self, cx: &mut Context<Self>) {
        let target = self.import_target();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add to project".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |s, cx| s.import_into(target, paths, cx));
            }
        })
        .detach()
    }
    pub fn import(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.import_files(vec![path], cx)
    }
    fn import_target(&self) -> (u64, Option<u64>) {
        (
            self.data.projects[self.library_project()].id,
            self.library.page.is_none().then_some(self.chat().id),
        )
    }
    pub fn import_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.import_into(self.import_target(), paths, cx)
    }
    pub(crate) fn import_into(
        &mut self,
        (project, chat): (u64, Option<u64>),
        mut paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(idx) = self.data.projects.iter().position(|p| p.id == project) else {
            return;
        };
        let same = idx == self.library_project();
        if same && chat.is_some() && self.library.page.is_none() {
            self.library.open = true;
        }
        self.load_posters(cx);
        let dest = &self.data.projects[idx];
        if paths.len() == 1
            && same
            && chat == Some(self.chat().id)
            && self.library.page.is_none()
            && let Some(clip) = self
                .catalog()
                .iter()
                .find(|c| c.matches(&paths[0]))
                .cloned()
        {
            if self.chat().path.is_some() {
                self.notice(
                    "Already in this project. Select the clip to choose how to use it.",
                    cx,
                )
            } else {
                self.use_clip(clip, false, cx)
            }
            return;
        }
        let mut seen = std::collections::HashSet::new();
        paths.retain(|path| {
            seen.insert(path.clone())
                && !dest.library.iter().any(|c| c.matches(path))
                && !dest
                    .files
                    .iter()
                    .any(|f| f.original == *path || f.path == *path)
        });
        if paths.is_empty() {
            self.notice("Already in the library", cx);
            return;
        }
        *self.library.pending.entry(project).or_default() += paths.len();
        let root = file()
            .parent()
            .unwrap()
            .join("media")
            .join(project.to_string());
        let (tx, rx) = async_channel::bounded(2);
        std::thread::spawn(move || {
            for path in paths {
                let result = import_one(path, &root).map_err(|e| e.to_string());
                if tx.send_blocking(result).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(result) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if let Some(n) = s.library.pending.get_mut(&project) {
                            *n = n.saturating_sub(1);
                            if *n == 0 {
                                s.library.pending.remove(&project);
                            }
                        }
                        let Some(dest) = s.data.projects.iter_mut().find(|p| p.id == project)
                        else {
                            return;
                        };
                        match result {
                            Ok(Imported::File(file)) => {
                                if !dest.files.iter().any(|f| f.original == file.original) {
                                    dest.files.push(file);
                                    s.save();
                                    if s.library.page.is_none() {
                                        s.notice("File added to project library", cx)
                                    }
                                }
                            }
                            Ok(Imported::Video(clip)) => {
                                if dest
                                    .library
                                    .iter()
                                    .any(|c| c.matches(clip.original.as_ref().unwrap()))
                                {
                                    cx.notify();
                                    return;
                                }
                                dest.library.push(clip.clone());
                                s.queue_media(clip.path.clone(), false, cx);
                                if s.review.is_none()
                                    && s.library.page.is_none()
                                    && Some(s.chat().id) == chat
                                    && s.data.projects[s.chat().project].id == project
                                    && s.chat().path.is_none()
                                    && !s.chat().busy
                                {
                                    s.use_clip(clip, false, cx);
                                } else {
                                    s.save()
                                }
                                if s.library.open || s.library.page.is_some() {
                                    s.load_posters(cx)
                                }
                            }
                            Err(e) => s.notice(format!("Could not import · {e}"), cx),
                        }
                        cx.notify()
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        cx.notify()
    }
    pub fn reset_library(&mut self, cx: &mut Context<Self>) {
        self.library.open = false;
        self.library.page = None;
        self.library.failed.clear();
        for (_, pic) in self.library.posters.drain() {
            cx.drop_image(pic, None)
        }
    }
    pub fn open_library(&mut self, cx: &mut Context<Self>) {
        self.library.open = !self.library.open;
        if self.library.open {
            self.library.failed.clear();
            self.load_posters(cx)
        }
        cx.notify()
    }
    pub fn load_posters(&mut self, cx: &mut Context<Self>) {
        if self.library.loading.is_some() || (!self.library.open && self.library.page.is_none()) {
            return;
        }
        let paths: Vec<_> = self
            .catalog()
            .iter()
            .filter(|c| {
                !self.library.posters.contains_key(&c.path)
                    && !self.library.failed.contains(&c.path)
            })
            .map(|c| c.path.clone())
            .take(12)
            .collect();
        if paths.is_empty() {
            return;
        }
        let project = self.data.projects[self.library_project()].id;
        self.library.loading = Some(project);
        let (tx, rx) = async_channel::bounded(3);
        std::thread::spawn(move || {
            for path in paths {
                if tx.is_closed() {
                    return;
                }
                let result = crate::proxy::open(&path).and_then(|mut v| {
                    let img = v.frame_preview((v.duration * 0.15).min(1.), 352)?;
                    Ok((media::picture(img), v.duration))
                });
                if tx.send_blocking((path, result)).is_err() {
                    return;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok((path, result)) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if (!s.library.open && s.library.page.is_none())
                            || s.data.projects[s.library_project()].id != project
                        {
                            return false;
                        }
                        let Ok((pic, duration)) = result else {
                            s.library.failed.insert(path);
                            return true;
                        };
                        let idx = s.library_project();
                        if let Some(clip) = s.data.projects[idx]
                            .library
                            .iter_mut()
                            .find(|c| c.path == path)
                        {
                            clip.duration = duration;
                            s.library.posters.insert(path, pic);
                            cx.notify()
                        }
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
            let _ = this.update(cx, |s, cx| {
                s.library.loading = None;
                if s.library.open || s.library.page.is_some() {
                    s.load_posters(cx)
                }
            });
        })
        .detach();
    }
    pub fn use_clip(&mut self, clip: Clip, append: bool, cx: &mut Context<Self>) {
        self.enter_library_chat(cx);
        if append && self.chat().path.is_some() && self.length > 0. {
            if clip.duration <= 0. {
                self.notice("Open this clip first to read its duration.", cx);
                return;
            }
            self.checkpoint();
            let mut parts = self.parts();
            let time = self.length;
            parts.push(clip.segment());
            self.current().edit.parts = parts;
            self.current().trim = None;
            self.current().time = time;
        } else {
            self.checkpoint();
            let c = self.current();
            if c.name == "New chat" || c.demo && c.name == "Afterglow" && c.messages.is_empty() {
                c.name = clip
                    .path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }
            c.demo = false;
            c.edit = if c.path.is_none() {
                Edit {
                    style: c.edit.style.clone(),
                    ..Default::default()
                }
            } else {
                Edit::default()
            };
            c.trim = None;
            c.time = 0.;
            c.path = Some(clip.path);
        }
        self.changed(cx)
    }
    pub fn library_view(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let lib = self.catalog();
        let list = row()
            .id("library-strip")
            .gap_2()
            .h(px(65.))
            .min_w_0()
            .overflow_x_scroll()
            .children(lib.iter().enumerate().map(|(i, c)| {
                let clip = c.clone();
                let on = self.chat().path.as_ref() == Some(&c.path);
                let name = c.name();
                let tip = format!(
                    "{}  ·  {}",
                    name,
                    if clip.original.is_some() {
                        "Project copy"
                    } else {
                        "Linked file"
                    }
                );
                col()
                    .id(("lib", i))
                    .flex_shrink_0()
                    .w(px(91.))
                    .gap_1()
                    .cursor_pointer()
                    .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(43.))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(rgb(0xeaeaea))
                            .when_some(self.library.posters.get(&c.path), |v, f| {
                                v.child(img(f.clone()).size_full().object_fit(ObjectFit::Cover))
                            })
                            .when(on, |v| {
                                v.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .border_2()
                                        .rounded_md()
                                        .border_color(rgb(0x96999d)),
                                )
                            })
                            .when(c.duration > 0., |v| {
                                v.child(
                                    div()
                                        .absolute()
                                        .bottom(px(2.))
                                        .right(px(3.))
                                        .px_1()
                                        .rounded_sm()
                                        .text_size(px(10.))
                                        .line_height(px(14.))
                                        .bg(rgba(0x0000009e))
                                        .text_color(rgb(WHITE))
                                        .child(stamp(c.duration)),
                                )
                            }),
                    )
                    .child(
                        muted()
                            .truncate()
                            .line_height(px(15.))
                            .text_size(px(11.))
                            .child(name),
                    )
                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                        if s.chat().path.is_some() || s.chat().demo {
                            s.show(Dialog::Clip(i, e.position()), cx)
                        } else {
                            s.use_clip(clip.clone(), false, cx)
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            s.show(Dialog::Clip(i, e.position), cx)
                        }),
                    )
                    .on_drag(MediaDrag(i), |d, _, _, cx| cx.new(|_| *d))
            }));
        let body = col()
            .flex_shrink_0()
            .px_5()
            .pb_2()
            .gap_1()
            .w(px(w))
            .child(
                row()
                    .justify_between()
                    .child(
                        button("browse-index")
                            .h(px(22.))
                            .gap_1()
                            .px_1()
                            .child(icon("search", 13., MUTED))
                            .child(muted().child(format!("Search library  ·  {}", lib.len())))
                            .on_click(cx.listener(|s, _, w, cx| s.open_browser(false, w, cx))),
                    )
                    .child(
                        muted()
                            .text_size(px(11.))
                            .child(if self.library_pending() > 0 {
                                format!("Importing {}", self.library_pending())
                            } else if !lib.is_empty() {
                                "Drag to timeline".into()
                            } else {
                                String::new()
                            }),
                    ),
            )
            .when_else(
                lib.is_empty(),
                |v| {
                    v.child(
                        button("lib-import")
                            .border_1()
                            .border_color(rgb(LINE))
                            .bg(rgb(WHITE))
                            .child(icon("plus", 14., INK))
                            .child("Add videos")
                            .on_click(cx.listener(|s, _, _, cx| s.browse(cx))),
                    )
                },
                |v| v.child(list),
            );
        let animated = if self.motion() {
            body.with_animation(
                "show-library",
                Animation::new(std::time::Duration::from_millis(155)),
                |el, t| {
                    el.relative()
                        .top(px(-4. * (1. - t).powi(3)))
                        .opacity(0.35 + 0.65 * t)
                },
            )
            .into_any_element()
        } else {
            body.into_any_element()
        };
        div().flex_shrink_0().child(animated)
    }
}
#[derive(Clone, Copy)]
pub struct MediaDrag(pub usize);
impl Render for MediaDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .gap_2()
            .bg(rgb(WHITE))
            .shadow_lg()
            .p_2()
            .rounded_lg()
            .child(icon("film", 14., INK))
            .child("Add clip")
    }
}
#[cfg(test)]
mod tests {
    use super::Workspace;
    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4"]
    fn import_persists_one_copy_for_separate_timelines() {
        use std::{fs, path::PathBuf};
        let fixture = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("original.mp4");
        fs::copy(fixture, &src).unwrap();
        let clip = super::ingest(src.clone(), &dir.path().join("library")).unwrap();
        assert_ne!(clip.path, src);
        assert_eq!(fs::read(&clip.path).unwrap(), fs::read(&src).unwrap());
        fs::rename(&src, dir.path().join("moved.mp4")).unwrap();
        let mut w = Workspace::default();
        w.projects[0].library.push(clip.clone());
        let first = &mut w.chats[0];
        first.demo = false;
        first.path = Some(clip.path.clone());
        first.edit.parts = vec![clip.segment()];
        let mut other = first.clone();
        other.edit.parts[0].start = 1.;
        w.chats.push(other);
        w.sync_library();
        let saved = serde_json::to_vec(&w).unwrap();
        let restored: Workspace = serde_json::from_slice(&saved).unwrap();
        assert_ne!(restored.chats[0].id, restored.chats[1].id);
        assert_eq!(restored.projects[0].library.len(), 1);
        assert_eq!(restored.chats[0].edit.parts[0].start, 0.);
        assert_eq!(restored.chats[1].edit.parts[0].start, 1.);
        assert!(crate::video::open(restored.projects[0].library[0].path.clone()).is_ok());
    }
    #[test]
    fn migration_preserves_linked_files() {
        let mut w = Workspace::default();
        w.chats[0].path = Some("clip.mp4".into());
        w.chats[0].demo = false;
        w.sync_library();
        w.sync_library();
        assert_eq!(w.projects[0].library.len(), 1);
        let mut c = w.chats[0].clone();
        c.path = None;
        w.chats.push(c);
        w.sync_library();
        assert_eq!(w.projects[0].library.len(), 1);
    }
}
