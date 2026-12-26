use super::*;
use std::borrow::Cow;
pub struct Icons;
impl AssetSource for Icons {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        macro_rules! icons{($($name:literal),*)=>{match path{$($name=>Some(Cow::Borrowed(&include_bytes!(concat!("../assets/",$name,".svg"))[..]))),*,_=>None}}}
        Ok(icons!(
            "plus",
            "arrow-up",
            "paperclip",
            "message-square",
            "settings-2",
            "chevron-down",
            "sparkles",
            "panel-left",
            "play",
            "pause",
            "skip-back",
            "skip-forward",
            "maximize",
            "minimize",
            "folder-open",
            "x",
            "check",
            "cpu",
            "scissors",
            "clock-3",
            "rotate-ccw",
            "film",
            "bot",
            "volume-x",
            "plug",
            "arrow-right",
            "pencil",
            "ellipsis",
            "folder",
            "chevron-right",
            "search",
            "palette",
            "settings",
            "chevron-up",
            "shield-check",
            "refresh-cw",
            "laptop",
            "sliders-horizontal",
            "panel-right",
            "monitor-play",
            "circle-help",
            "panel-top",
            "mouse-pointer-2",
            "circle-check",
            "folder-plus",
            "copy",
            "trash-2",
            "folder-input",
            "square",
            "library",
            "grid",
            "clapperboard",
            "captions",
            "undo-2",
            "redo-2",
            "volume-2",
            "layers",
            "image-plus",
            "type",
            "wand-sparkles",
            "bookmark-plus",
            "list-video",
            "grip-vertical",
            "grip-horizontal",
            "file-video",
            "circle-play",
            "circle-plus",
            "files",
            "flag",
            "arrow-left",
            "message-square-plus",
            "audio-lines",
            "split",
            "save",
            "send",
            "eye",
            "chevrons-left",
            "arrow-down-to-line",
            "step-forward",
            "step-back",
            "archive",
            "list",
            "square-pen",
            "notebook-pen",
            "circle-stop",
            "check-check",
            "list-filter",
            "tags",
            "image-off",
            "letter-text",
            "download",
            "image",
            "bookmark"
        ))
    }
    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
pub(crate) const INK: u32 = 0x20211e;
pub(crate) const MUTED: u32 = 0x737670;
pub(crate) const LINE: u32 = 0xeaeaea;
pub(crate) const PAPER: u32 = 0xf8f8f8;
pub(crate) struct Tip(pub String);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(INK))
            .text_color(rgb(WHITE))
            .max_w(px(310.))
            .text_size(px(12.))
            .px_2()
            .py_1()
            .rounded_md()
            .child(self.0.clone())
    }
}
pub(crate) fn hint_tool(name: &'static str, tip: &'static str) -> Stateful<Div> {
    tool(name).tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
}
impl Studio {
    pub fn primary(&self, id: impl Into<ElementId>) -> Stateful<Div> {
        base_button(id)
            .bg(rgb(self.accent_fill()))
            .text_color(rgb(self.accent_text()))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|v| v.opacity(0.86))
    }
}
pub(crate) const SELECTED: u32 = 0xe3e4e6;
pub(crate) const WHITE: u32 = 0xffffff;
pub(crate) fn row() -> Div {
    div().flex().items_center()
}
pub(crate) fn col() -> Div {
    div().flex().flex_col()
}
pub(crate) fn bold() -> Div {
    div().font_weight(FontWeight::SEMIBOLD)
}
pub(crate) fn muted() -> Div {
    div().text_size(px(12.)).text_color(rgb(MUTED))
}
pub(crate) fn icon(name: &'static str, n: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(n))
        .flex_shrink_0()
        .text_color(rgb(color))
}
pub(crate) fn button(id: impl Into<ElementId>) -> Stateful<Div> {
    base_button(id).hover(|d| d.bg(rgb(0xefefed)))
}
pub(crate) fn base_button(id: impl Into<ElementId>) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .justify_center()
        .flex_shrink_0()
        .gap_2()
        .rounded_lg()
        .h(px(34.))
        .px_2()
        .active(|v| v.opacity(0.68))
}
pub(crate) fn tool(name: &'static str) -> Stateful<Div> {
    button(name).w(px(34.)).child(icon(name, 16., INK))
}
pub(crate) fn stamp(t: f64) -> String {
    // Subtracting source offsets can put an exact tenth just below its boundary.
    let n = (t * 10. + 1e-7).floor() as usize;
    format!("{:02}:{:02}.{}", n / 600, n / 10 % 60, n % 10)
}
pub(crate) fn counted(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}
pub(crate) fn provider(p: Provider) -> &'static str {
    match p {
        Provider::Offline => "Local tools",
        Provider::Codex => "Codex",
        Provider::Claude => "Claude",
        Provider::Ollama => "Ollama",
        Provider::Compatible => "OpenAI API",
    }
}
impl Studio {
    fn left(&self, w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        col()
            .w(px(w))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(PAPER))
            .px_3()
            .pt_3()
            .pb_3()
            .child(
                self.primary("new")
                    .justify_start()
                    .h(px(36.))
                    .px_3()
                    .child(icon("plus", 16., self.accent_text()))
                    .child(bold().child("New chat"))
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.fresh(cx);
                        s.input.focus_handle(cx).focus(w, cx)
                    })),
            )
            .child(
                button("open-library")
                    .mt_2()
                    .justify_start()
                    .px_3()
                    .when(self.library.page.is_some(), |v| {
                        v.bg(rgb(self.accent_tint()))
                    })
                    .child(icon("library", 16., MUTED))
                    .child(div().flex_1().truncate().child("Library"))
                    .child(muted().child(self.asset_count().to_string()))
                    .on_click(cx.listener(|s, _, w, cx| s.toggle_library_page(w, cx))),
            )
            .child(self.projects(w, cx))
            .child(self.activity_button(cx))
            .child(self.usage_footer(w, cx))
            .child(
                button("settings")
                    .justify_start()
                    .h(px(37.))
                    .px_3()
                    .child(icon("settings", 16., MUTED))
                    .child("Settings")
                    .on_click(cx.listener(|s, _, _, cx| s.open_settings(cx))),
            )
    }
    fn divider(&self, index: usize, x: f32, cx: &mut Context<Self>) -> impl IntoElement {
        row()
            .id(("divider", index))
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(x - 4.))
            .w(px(9.))
            .justify_center()
            .cursor(CursorStyle::ResizeLeftRight)
            .occlude()
            .child(
                div()
                    .h_full()
                    .w(px(if self.resizing == Some(index) { 2. } else { 1. }))
                    .bg(rgb(if self.resizing == Some(index) {
                        0xb0b0b0
                    } else {
                        LINE
                    })),
            )
            .hover(|v| v.bg(rgba(0x00000008)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        if index == 0 {
                            s.data.sidebar_width = None
                        } else {
                            s.data.video_width = None
                        };
                        s.save()
                    } else {
                        s.resizing = Some(index)
                    }
                    cx.notify()
                }),
            )
    }
}
impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let width = f32::from(size.width);
        let height = f32::from(size.height);

        self.input.read(cx).motion.set(self.motion());
        let progress = self.sidebar_progress();
        let animating = self.sidebar_animation.is_some()
            && self.motion()
            && !cx.reduce_motion()
            && progress != f32::from(self.sidebar);
        if animating {
            window.request_animation_frame()
        } else {
            self.sidebar_animation = None
        }
        let (expanded, _, open_video) = layout::widths(
            width,
            true,
            self.theater,
            self.data.sidebar_width,
            self.data.video_width,
        );
        let fraction = if expanded == 0. {
            0.
        } else if animating {
            progress
        } else {
            f32::from(self.sidebar)
        };
        let side = expanded * fraction;
        let left = side > 0.;
        let closed_video =
            layout::widths(width, false, self.theater, None, self.data.video_width).2;
        let video = closed_video + (open_video - closed_video) * fraction;
        let center = (width - side - video).max(0.);
        let footer = if self.review.is_some() {
            38.
        } else {
            38. * (1. - fraction)
        };
        let page = self.library.page.is_some();
        col()
            .relative()
            .size_full()
            .bg(rgb(WHITE))
            .font_family("Segoe UI")
            .text_size(px(14.))
            .line_height(px(21.))
            .text_color(rgb(INK))
            .track_focus(&self.panel.focus)
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| s.shortcuts(e, w, cx)))
            .on_drop(cx.listener(|s, files: &ExternalPaths, _, cx| {
                if s.review.is_none()
                    && s.settings.is_none()
                    && !s.finding()
                    && !s.project_overlay_open()
                    && s.editor.dialog.is_none()
                    && !files.paths().is_empty()
                {
                    s.import_files(files.paths().to_vec(), cx)
                }
            }))
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                s.inspector_drag(e, cx);
                if s.dragging {
                    s.scrub(e.position.x, cx)
                }
                if let Some(index) = s.resizing {
                    let x = f32::from(e.position.x);
                    if index == 0 {
                        s.data.sidebar_width = Some(x.clamp(156., 320.))
                    } else {
                        s.data.video_width =
                            Some((width - x).clamp(340., (width - side - 300.).max(340.)))
                    }
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| s.finish_drag(e.position.x, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| s.finish_drag(e.position.x, cx)),
            )
            .child(
                row()
                    .w_full()
                    .h(px(44.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .when(!self.theater, |v| {
                        v.child(
                            row()
                                .pl_2()
                                .w(px(side.max(50.)))
                                .h_full()
                                .when(left, |v| {
                                    v.bg(rgb(PAPER)).border_r_1().border_color(rgb(LINE))
                                })
                                .child(tool("panel-left").on_click(cx.listener(|s, _, _, cx| {
                                    if s.review.is_some() {
                                        return;
                                    }
                                    s.sidebar_animation =
                                        Some((Instant::now(), s.sidebar_progress()));
                                    s.sidebar = !s.sidebar;
                                    cx.notify()
                                })))
                                .child(
                                    div()
                                        .flex_1()
                                        .h_full()
                                        .window_control_area(WindowControlArea::Drag),
                                ),
                        )
                        .child(
                            row()
                                .pl_5()
                                .gap_2()
                                .window_control_area(WindowControlArea::Drag)
                                .child(
                                    muted().max_w(px(155.)).truncate().child(
                                        self.data.projects[self.library_project()].name.clone(),
                                    ),
                                )
                                .child(icon("chevron-right", 12., MUTED))
                                .child(
                                    bold()
                                        .max_w(px(330.))
                                        .truncate()
                                        .window_control_area(WindowControlArea::Drag)
                                        .child(if page {
                                            "Library".into()
                                        } else {
                                            self.chat().name.clone()
                                        }),
                                ),
                        )
                    })
                    .child(chrome::chrome()),
            )
            .when(self.review.is_some(), |v| {
                v.child(self.review_view(width, height, cx))
            })
            .when(self.review.is_none(), |v| {
                v.child(
                    row()
                        .relative()
                        .w_full()
                        .flex_1()
                        .min_h_0()
                        .when(left, |v| {
                            v.child(
                                row()
                                    .h_full()
                                    .w(px(side))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .justify_end()
                                    .child(self.left(expanded, cx)),
                            )
                        })
                        .when(page, |v| v.child(self.file_page(width - side, cx)))
                        .when(!page && !self.theater, |v| {
                            v.child(self.assistant(center, cx))
                        })
                        .when(!page, |v| {
                            v.child(self.preview(video, height - 44. - footer, cx))
                        })
                        .when(left && !animating, |v| v.child(self.divider(0, side, cx)))
                        .when(!page && !self.theater, |v| {
                            v.child(self.divider(1, side + center, cx))
                        }),
                )
            })
            .when(footer > 0., |v| {
                v.child(
                    col()
                        .flex_shrink_0()
                        .h(px(footer))
                        .overflow_hidden()
                        .child(self.compact_usage(cx)),
                )
            })
            .when_some(self.panel.tip, |v, p| v.child(self.usage_tip(p, side)))
            .when_some(self.panel.picker, |v, p| {
                v.child(self.model_picker(p, side, center, cx))
            })
            .when_some(self.settings, |v, p| v.child(self.settings_drawer(p, cx)))
            .when(self.finding(), |v| v.child(self.find_panel(cx)))
            .when_some(self.editor.dialog, |v, d| {
                v.child(self.editor_overlay(d, width, height, cx))
            })
            .when(self.project_overlay_open(), |v| {
                v.child(self.project_overlay(width, height, cx))
            })
            .when(self.flow.open, |v| v.child(self.batch_panel(cx)))
            .when_some(self.editor.notice.as_ref(), |v, (key, message)| {
                let notice = div()
                    .absolute()
                    .bottom(px(32.))
                    .right(px(32.))
                    .max_w(px(445.))
                    .rounded_lg()
                    .shadow_md()
                    .px_4()
                    .py_3()
                    .bg(rgb(INK))
                    .text_color(rgb(WHITE))
                    .text_size(px(13.))
                    .child(message.clone());
                if self.motion() {
                    v.child(notice.with_animation(
                        ("notice", *key as usize),
                        Animation::new(std::time::Duration::from_millis(150)),
                        |el, t| {
                            el.bottom(px(32. - 7. * (1. - t).powi(3)))
                                .opacity(0.35 + t * 0.65)
                        },
                    ))
                } else {
                    v.child(notice)
                }
            })
    }
}
impl Studio {
    fn sidebar_progress(&self) -> f32 {
        let target = f32::from(self.sidebar);
        let Some((start, from)) = self.sidebar_animation else {
            return target;
        };
        let t = (start.elapsed().as_secs_f32() / 0.205).min(1.);
        target + (from - target) * (1. - t).powi(3)
    }
    fn finish_drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        self.finish_inspector_drag(cx);
        if std::mem::take(&mut self.panel.sliding) {
            self.drag_effort(x, cx);
            self.save();
            cx.notify()
        }
        if self.resizing.take().is_some() || self.dragging {
            self.dragging = false;
            self.editor.drag_start = None;
            self.save();
            cx.notify()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::stamp;
    #[test]
    fn stamps_preserve_tenths_after_subtracting_offsets() {
        assert_eq!(stamp(4. - 1e-12), "00:04.0");
        assert_eq!(stamp(3.999), "00:03.9");
        assert_eq!(stamp(60. - 1e-12), "01:00.0");
    }
}
