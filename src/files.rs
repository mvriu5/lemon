//! Project-scoped file browser. Browsing another project never replaces the current edit.
use super::*;
use crate::{editor::Dialog, ui::*};
use std::{ops::Range, path::Path};

#[derive(Clone, Copy)]
pub(crate) enum Asset {
    Clip(usize),
    Other(usize),
}
fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
fn extension(path: &Path) -> String {
    path.extension()
        .map(|v| v.to_string_lossy().to_uppercase())
        .unwrap_or_else(|| "File".into())
}
fn file_size(bytes: u64) -> String {
    let size = bytes as f64;
    if bytes >= 1 << 30 {
        format!("{:.1} GB", size / 1073741824.)
    } else if bytes >= 1 << 20 {
        format!("{:.1} MB", size / 1048576.)
    } else if bytes >= 1024 {
        format!("{:.0} KB", size / 1024.)
    } else {
        format!("{bytes} B")
    }
}
impl Studio {
    pub fn show_library_page(&mut self, project: usize, w: &mut Window, cx: &mut Context<Self>) {
        if project >= self.data.projects.len() {
            return;
        }
        self.close_project_overlay(cx);
        self.panel.picker = None;
        self.panel.tip = None;
        self.editor.dialog = None;
        self.clock = None;
        self.sync_sound();
        self.theater = false;
        if project != self.library_project() {
            self.reset_library(cx)
        }
        self.library.page = Some(self.data.projects[project].id);
        self.desk.query.clear();
        self.desk.using_mention = false;
        self.desk
            .search
            .update(cx, |v, cx| v.set_value(String::new(), cx));
        self.panel.focus.focus(w, cx);
        self.load_posters(cx);
        self.index_project(cx);
        cx.notify()
    }
    pub fn close_library_page(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.library.page.take() else {
            return;
        };
        if self.data.projects[self.chat().project].id != id {
            self.reset_library(cx)
        }
        self.editor.dialog = None;
        self.desk.using_mention = false;
        cx.notify()
    }
    pub fn toggle_library_page(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.library.page.is_some() {
            self.close_library_page(cx);
            self.input.focus_handle(cx).focus(w, cx)
        } else {
            self.show_library_page(self.chat().project, w, cx)
        }
    }
    pub fn enter_library_chat(&mut self, cx: &mut Context<Self>) {
        if self.library.page.is_none() {
            return;
        }
        let p = self.library_project();
        self.close_library_page(cx);
        if p != self.chat().project {
            self.fresh_in(p, cx)
        }
    }
    pub fn project_file_panel(&self, i: usize, remove: bool, cx: &mut Context<Self>) -> Div {
        let p = self.library_project();
        let Some(asset) = self.data.projects[p].files.get(i) else {
            return col();
        };
        let path = asset.path.clone();
        let body = col()
            .p_3()
            .gap_3()
            .child(
                row()
                    .gap_2()
                    .child(icon("files", 18., MUTED))
                    .child(bold().flex_1().truncate().child(file_name(&path))),
            )
            .child(muted().child(format!(
                "{}  ·  {}",
                extension(&path),
                file_size(asset.bytes)
            )));
        if remove {
            return body
                .child(
                    muted()
                        .child("Only the library entry will be removed. Your files stay on disk."),
                )
                .child(
                    row()
                        .justify_end()
                        .gap_2()
                        .child(
                            button("cancel-file").child("Cancel").on_click(
                                cx.listener(move |s, _, _, cx| s.show(Dialog::File(i), cx)),
                            ),
                        )
                        .child(
                            button("remove-file")
                                .px_3()
                                .text_color(rgb(0xbc3838))
                                .child("Remove")
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if s.data.projects[p]
                                        .files
                                        .get(i)
                                        .is_some_and(|f| f.path == path)
                                    {
                                        s.data.projects[p].files.remove(i);
                                        s.save();
                                    }
                                    s.dismiss_editor(w, cx);
                                })),
                        ),
                );
        }
        body.child(muted().child(path.display().to_string())).child(
            row()
                .gap_2()
                .child(
                    button("copy-path")
                        .child(icon("copy", 14., MUTED))
                        .child("Copy path")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                path.display().to_string(),
                            ));
                            s.dismiss_editor(w, cx);
                            s.notice("File path copied", cx)
                        })),
                )
                .child(div().flex_1())
                .child(
                    button("remove-entry")
                        .child("Remove from library")
                        .text_color(rgb(0xbc3838))
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.show(Dialog::RemoveFile(i), cx)),
                        ),
                ),
        )
    }
    pub(crate) fn asset_entries(&self, search: &str) -> Vec<(Asset, String)> {
        let project = &self.data.projects[self.library_project()];
        let query = search.trim().to_lowercase();
        let mut entries = project
            .library
            .iter()
            .enumerate()
            .rev()
            .filter(|(i, _)| self.matches_clip(*i, &query))
            .map(|(i, c)| (Asset::Clip(i), c.name()))
            .chain(project.files.iter().enumerate().rev().filter_map(|(i, f)| {
                let name = file_name(&f.path);
                name.to_lowercase()
                    .contains(&query)
                    .then_some((Asset::Other(i), name))
            }))
            .collect::<Vec<_>>();
        if self.library.alphabetical {
            entries.sort_by_cached_key(|e| e.1.to_lowercase())
        }
        entries
    }
    fn asset_tile(
        &self,
        asset: Asset,
        name: String,
        width: f32,
        list: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let project = &self.data.projects[self.library_project()];
        let (path, code, detail, measure, kind) = match asset {
            Asset::Clip(i) => {
                let c = &project.library[i];
                let info = self
                    .desk
                    .reports
                    .get(&c.path)
                    .map(|report| {
                        report
                            .tags
                            .iter()
                            .take(3)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("  ·  ")
                    })
                    .unwrap_or_else(|| {
                        if self.desk.pending(&c.path, false) {
                            "Analyzing…".into()
                        } else {
                            extension(&c.path)
                        }
                    });
                (
                    &c.path,
                    i,
                    format!("@{}  ·  {}", i + 1, info),
                    stamp(c.duration),
                    "film",
                )
            }
            Asset::Other(i) => {
                let f = &project.files[i];
                let ext = extension(&f.path);
                let kind = match ext.as_str() {
                    "PNG" | "JPG" | "JPEG" | "WEBP" | "GIF" => "image",
                    "WAV" | "MP3" | "M4A" | "FLAC" => "audio-lines",
                    "SRT" | "VTT" => "captions",
                    _ => "files",
                };
                (
                    &f.path,
                    project.library.len() + i,
                    ext,
                    file_size(f.bytes),
                    kind,
                )
            }
        };
        let poster = self.library.posters.get(path);
        let thumb = row()
            .relative()
            .justify_center()
            .overflow_hidden()
            .flex_shrink_0()
            .w(px(if list { 80. } else { width - 16. }))
            .h(px(if list { 45. } else { (width - 16.) * 9. / 16. }))
            .rounded_lg()
            .bg(rgb(0xf1f2f2))
            .when_some(poster, |d, p| {
                d.child(img(p.clone()).size_full().object_fit(ObjectFit::Cover))
            })
            .when(poster.is_none(), |d| {
                d.child(icon(kind, if list { 18. } else { 29. }, 0x999ea2))
            })
            .when(!list, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(7.))
                        .right(px(7.))
                        .py(px(2.))
                        .px_1()
                        .rounded_md()
                        .bg(rgba(0x121418b5))
                        .text_color(rgb(WHITE))
                        .text_size(px(11.))
                        .child(measure.clone()),
                )
            });
        let tip = name.clone();
        let text = col()
            .gap_1()
            .min_w_0()
            .flex_1()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(name),
            )
            .child(muted().truncate().child(detail));
        let action = button(("file-menu", code))
            .w(px(24.))
            .h(px(24.))
            .px_0()
            .opacity(0.)
            .group_hover("asset", |d| d.opacity(1.))
            .child(icon("ellipsis", 15., MUTED))
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                s.show(
                    match asset {
                        Asset::Clip(i) => Dialog::Clip(i, e.position()),
                        Asset::Other(i) => Dialog::File(i),
                    },
                    cx,
                )
            }));
        let outer = div()
            .id(("file", code))
            .group("asset")
            .flex()
            .flex_shrink_0()
            .rounded_xl()
            .p_2()
            .cursor_pointer()
            .w(px(width))
            .hover(|d| d.bg(rgb(0xf5f5f5)))
            .active(|d| d.bg(rgb(SELECTED)))
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.show(
                        match asset {
                            Asset::Clip(i) => Dialog::Clip(i, e.position),
                            Asset::Other(i) => Dialog::File(i),
                        },
                        cx,
                    )
                }),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                s.show(
                    match asset {
                        Asset::Clip(i) => Dialog::Insights(i),
                        Asset::Other(i) => Dialog::File(i),
                    },
                    cx,
                )
            }));
        if list {
            outer
                .items_center()
                .gap_3()
                .child(thumb)
                .child(text)
                .child(muted().w(px(82.)).child(extension(path)))
                .child(muted().w(px(83.)).child(measure))
                .child(action)
        } else {
            outer
                .flex_col()
                .gap_2()
                .child(thumb)
                .child(row().w_full().gap_1().child(text).child(action))
        }
    }
    pub fn file_page(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let p = self.library_project();
        let project = &self.data.projects[p];
        let entries = self.asset_entries(&self.desk.query);
        let count = entries.len();
        let pending = self.library_pending();
        let list = self.library.list;
        let padding = if w > 850. { 36. } else { 22. };
        let available = (w - 2. * padding - 2.).max(260.);
        let cols = if list {
            1
        } else {
            ((available / 210.).floor() as usize).max(2)
        };
        let cell = available / cols as f32;
        let mut tools = row().p(px(3.)).gap_1().bg(rgb(PAPER)).rounded_lg();
        for (mode, symbol) in [(false, "grid"), (true, "list")] {
            tools = tools.child(
                tool(symbol)
                    .h(px(28.))
                    .w(px(32.))
                    .rounded_md()
                    .when(mode == list, |d| d.bg(rgb(SELECTED)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.library.list = mode;
                        cx.notify()
                    })),
            )
        }
        let order = if self.library.alphabetical {
            "Name A–Z"
        } else {
            "By type"
        };
        let info = if pending > 0 {
            format!("Importing {pending}…")
        } else {
            counted(count, "file")
        };
        let body = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(padding))
            .pt_6()
            .bg(rgb(WHITE))
            .child(
                row()
                    .flex_shrink_0()
                    .gap_3()
                    .child(
                        hint_tool("arrow-left", "Back to editor · Esc")
                            .on_click(cx.listener(|s, _, w, cx| s.toggle_library_page(w, cx))),
                    )
                    .child(bold().text_size(px(24.)).child("Library"))
                    .child(muted().child(info))
                    .child(div().flex_1())
                    .child(
                        self.primary("add-project-files")
                            .px_4()
                            .child(icon("plus", 15., self.accent_text()))
                            .child("Add files")
                            .on_click(cx.listener(|s, _, _, cx| s.browse(cx))),
                    ),
            )
            .child(
                row()
                    .mt_5()
                    .mb_4()
                    .flex_shrink_0()
                    .gap_3()
                    .child(
                        row()
                            .min_w_0()
                            .flex_1()
                            .max_w(px(390.))
                            .h(px(36.))
                            .px_3()
                            .gap_2()
                            .rounded_lg()
                            .bg(rgb(PAPER))
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(icon("search", 15., MUTED))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(22.))
                                    .line_height(px(22.))
                                    .text_size(px(13.))
                                    .child(self.desk.search.clone()),
                            )
                            .when(!self.desk.query.is_empty(), |d| {
                                d.child(tool("x").size(px(22.)).on_click(cx.listener(
                                    |s, _, w, cx| {
                                        s.desk
                                            .search
                                            .update(cx, |f, cx| f.set_value(String::new(), cx));
                                        s.desk.search.focus_handle(cx).focus(w, cx)
                                    },
                                )))
                            }),
                    )
                    .child(div().flex_1().max_w(px((w - 675.).max(0.))))
                    .child(
                        button("file-sort")
                            .text_size(px(13.))
                            .child(icon("list-filter", 14., MUTED))
                            .child(order)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.library.alphabetical = !s.library.alphabetical;
                                cx.notify()
                            })),
                    )
                    .child(tools),
            )
            .child(div().h(px(1.)).bg(rgb(LINE)).flex_shrink_0().mb_3());
        if count == 0 {
            let empty = self.asset_count() == 0;
            return body.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .pb_8()
                    .gap_3()
                    .child(
                        row()
                            .justify_center()
                            .size(px(56.))
                            .rounded_2xl()
                            .bg(rgb(PAPER))
                            .child(icon(
                                if empty { "folder-open" } else { "search" },
                                25.,
                                MUTED,
                            )),
                    )
                    .child(bold().text_size(px(17.)).child(if pending > 0 {
                        "Adding files…"
                    } else if empty {
                        "Your project library is empty"
                    } else {
                        "No matching files"
                    }))
                    .child(muted().text_size(px(13.)).child(if empty {
                        "Drop files here to use them across project chats."
                    } else {
                        "Try another name, tag or phrase."
                    })),
            );
        }
        body.child(
            uniform_list(
                ("project-files", project.id as usize),
                count.div_ceil(cols),
                cx.processor(move |s, range: Range<usize>, _, cx| {
                    range
                        .map(|r| {
                            let i = r * cols;
                            let mut line =
                                row()
                                    .items_start()
                                    .w_full()
                                    .pb(px(if list { 3. } else { 12. }));
                            for (item, name) in entries.iter().skip(i).take(cols) {
                                line = line.child(s.asset_tile(*item, name.clone(), cell, list, cx))
                            }
                            line
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .min_h_0()
            .w_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn byte_sizes_are_human_readable() {
        assert_eq!(super::file_size(400), "400 B");
        assert_eq!(super::file_size(2 * 1024 * 1024), "2.0 MB");
    }
}
