use super::*;
use crate::{
    editor::{Dialog, Overlay, Text},
    library::MediaDrag,
    ui::*,
};
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Left,
    Body,
    Right,
}

#[derive(Clone, Copy)]
struct CueMotion {
    chat: u64,
    revision: u64,
    index: usize,
    anchor: f64,
    start: f64,
    end: f64,
    grip: Grip,
}
impl CueMotion {
    fn moved(self, t: f64, d: f64) -> (f64, f64) {
        let dt = t - self.anchor;
        let span = (self.end - self.start).min(d);
        let min = 0.08f64.min(span);
        match self.grip {
            Grip::Left => (
                (self.start + dt).clamp(0., (self.end - min).max(0.)),
                self.end,
            ),
            Grip::Right => (
                self.start,
                (self.end + dt).clamp((self.start + min).min(d), d),
            ),
            Grip::Body => {
                let a = (self.start + dt).clamp(0., (d - span).max(0.));
                (a, (a + span).min(d))
            }
        }
    }
}

// Keep the initial range and pointer offset on the gesture itself. A single
// drag gets one undo snapshot, even if the cue crosses several neighbours.
struct CueDrag(Cell<Option<CueMotion>>);
struct DragGhost;
impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Clone)]
struct OverlayDrag {
    index: usize,
    chat: u64,
    revision: u64,
    label: String,
    width: f32,
}
impl Render for OverlayDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .w(px(self.width.max(72.)))
            .h(px(24.))
            .px_1()
            .gap_1()
            .bg(rgb(0xeeeeef))
            .border_1()
            .border_color(rgb(0x919599))
            .rounded_md()
            .shadow_sm()
            .child(icon("layers", 12., INK))
            .child(
                muted()
                    .text_color(rgb(INK))
                    .truncate()
                    .child(self.label.clone()),
            )
    }
}

// Project the desired in-point into the closest empty interval. This permits
// dragging past a neighbour without ever changing its timing or trimming it.
fn overlay_slot(track: &[Overlay], moving: usize, wanted: f64, duration: f64) -> Option<f64> {
    let block = track.get(moving)?;
    let length = block.duration();
    if length <= 0. || !length.is_finite() || !wanted.is_finite() {
        return None;
    }
    let mut best = None;
    let mut distance = f64::INFINITY;
    let mut cursor = 0f64;
    for (index, next) in track
        .iter()
        .enumerate()
        .map(|(i, o)| (i, Some(o)))
        .chain(std::iter::once((track.len(), None)))
    {
        if index == moving {
            continue;
        }
        let last = next.map_or(duration, |o| o.at) - length;
        if last >= cursor {
            let candidate = wanted.clamp(cursor, last);
            let delta = (candidate - wanted).abs();
            if delta < distance {
                distance = delta;
                best = Some(candidate);
            }
        }
        if let Some(next) = next {
            cursor = cursor.max(next.finish());
        }
    }
    best
}

#[derive(Clone, Copy)]
struct MovePart(usize);
impl Render for MovePart {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .rounded_md()
            .bg(rgb(WHITE))
            .shadow_md()
            .p_2()
            .child(format!("Clip {}", self.0 + 1))
    }
}

impl Studio {
    fn place_overlay(&mut self, drag: &OverlayDrag, x: Pixels, cx: &mut Context<Self>) {
        let Some(pressed) = self.editor.drag_start.take() else {
            return;
        };
        let chat = self.chat();
        if chat.id != drag.chat || chat.media_revision != drag.revision {
            return;
        }
        let track = &chat.edit.overlays;
        let Some(item) = track.get(drag.index) else {
            return;
        };
        let wanted = item.at + (self.track_time(x) - pressed);
        let Some(at) = overlay_slot(track, drag.index, wanted, self.length) else {
            return;
        };
        if (at - item.at).abs() < 0.001 {
            return;
        }
        self.checkpoint();
        let c = self.current();
        c.edit.overlays[drag.index].at = at;
        c.edit.overlays.sort_by(|a, b| a.at.total_cmp(&b.at));
        c.time = at;
        self.changed(cx);
    }

    fn overlay_lane(&self, width: f32, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.chat();
        let duration = self.length.max(0.001);
        div()
            .id("overlay-track")
            .relative()
            .w_full()
            .h(px(if compact { 21. } else { 25. }))
            .rounded_sm()
            .bg(rgb(0xf1f2f3))
            .overflow_hidden()
            .children(c.edit.overlays.iter().enumerate().map(|(i, o)| {
                let length = o.duration();
                let fraction = (length / duration).clamp(0., 1.) as f32;
                let pixels = width * fraction;
                let active = o.at <= c.time && c.time < o.at + length;
                let name = o
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let hint = format!(
                    "{}  ·  {} – {}\nDrag to move · Right-click for options",
                    name,
                    stamp(o.at),
                    stamp(o.at + length)
                );
                row()
                    .id(("overlay-block", i))
                    .absolute()
                    .left(relative((o.at / duration) as f32))
                    .w(relative(fraction))
                    .min_w(px(3.))
                    .h_full()
                    .overflow_hidden()
                    .gap_1()
                    .rounded_sm()
                    .border_1()
                    .cursor_move()
                    .px(px(if pixels >= 30. { 4. } else { 0. }))
                    .bg(rgb(if active { 0xe0e1e3 } else { 0xfafbfc }))
                    .border_color(rgb(if active { 0x8b8f94 } else { 0xc4c7ca }))
                    .hover(|v| v.bg(rgb(0xe5e6e8)).border_color(rgb(0x909398)))
                    .when(pixels > 18., |v| v.child(icon("layers", 12., 0x555960)))
                    .when(pixels > 36., |v| {
                        v.child(
                            bold()
                                .text_size(px(10.))
                                .text_color(rgb(0x555960))
                                .child("V2"),
                        )
                    })
                    .when(pixels > 56., |v| {
                        v.child(div().text_size(px(11.)).truncate().child(name.clone()))
                    })
                    .tooltip(move |_, cx| cx.new(|_| Tip(hint.clone())).into())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, e: &MouseDownEvent, _, cx| {
                            let time = s.track_time(e.position.x);
                            s.editor.drag_start = Some(time);
                            s.clock = None;
                            s.request(time);
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                            s.show(Dialog::Overlay(i, e.position), cx)
                        }),
                    )
                    .on_drag(
                        OverlayDrag {
                            index: i,
                            chat: c.id,
                            revision: c.media_revision,
                            label: name,
                            width: pixels,
                        },
                        |item, _, _, cx| cx.new(|_| item.clone()),
                    )
            }))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative((c.time / duration) as f32))
                    .ml(px(-1.))
                    .w(px(2.))
                    .bg(rgb(INK)),
            )
            .drag_over::<OverlayDrag>(|v, _, _, _| v.bg(rgb(0xe6e7e9)))
            .drag_over::<MediaDrag>(|v, _, _, _| v.bg(rgb(0xe6e7e9)))
            .on_drop(cx.listener(|s, item: &MediaDrag, w, cx| {
                s.clock = None;
                s.request(s.track_time(w.mouse_position().x));
                s.overlay_clip(item.0, cx);
            }))
    }

    pub fn scrub(&mut self, x: Pixels, cx: &mut Context<Self>) {
        // Caption drags also use the window's common mouse-up/save handler.
        let Some(start) = self.editor.drag_start else {
            return;
        };
        let t = self.track_time(x);
        let (a, b) = (start.min(t), start.max(t));
        if b - a < 0.04 {
            return;
        }
        if self.chat().trim.is_none() {
            let pixels = (b - a) / self.length * f32::from(self.track.get().size.width) as f64;
            if pixels < 3. {
                return;
            }
            self.checkpoint();
        } else if self
            .chat()
            .trim
            .is_some_and(|(old_a, old_b)| start != old_a && start != old_b)
        {
            // First movement inside an existing selection starts a fresh range.
            self.checkpoint();
        }
        self.current().trim = Some((a, b));
        self.seek(t, cx)
    }
    pub(crate) fn track_time(&self, x: Pixels) -> f64 {
        let b = self.track.get();
        if b.size.width <= px(0.) {
            return 0.;
        }
        ((x - b.origin.x) / b.size.width).clamp(0., 1.) as f64 * self.length
    }
    fn cue_motion(&self, anchor: f64) -> Option<CueMotion> {
        let c = self.chat();
        let (index, cue) = c
            .edit
            .cues
            .iter()
            .enumerate()
            .rev()
            .find(|(_, q)| q.start <= anchor && anchor <= q.end)?;
        let (start, end) = (cue.start.max(0.), cue.end.min(self.length));
        if end <= start {
            return None;
        }
        let scale = f32::from(self.track.get().size.width) as f64 / self.length;
        let grip = if (end - start) * scale < 22. {
            Grip::Body
        } else if (anchor - start) * scale < 6. {
            Grip::Left
        } else if (end - anchor) * scale < 6. {
            Grip::Right
        } else {
            Grip::Body
        };
        Some(CueMotion {
            chat: c.id,
            revision: c.media_revision,
            index,
            anchor,
            start,
            end,
            grip,
        })
    }
    fn move_caption(&mut self, e: &DragMoveEvent<CueDrag>, cx: &mut Context<Self>) {
        let drag = e.drag(cx);
        let mut motion = match drag.0.get() {
            Some(m) => m,
            None => {
                let Some(m) = self.editor.drag_start.and_then(|t| self.cue_motion(t)) else {
                    return;
                };
                drag.0.set(Some(m));
                self.checkpoint();
                self.dragging = true;
                self.editor.drag_start = None;
                m
            }
        };
        if self.chat().id != motion.chat || self.chat().media_revision != motion.revision {
            return;
        }
        let t = self.track_time(e.event.position.x);
        let (a, b) = motion.moved(t, self.length);
        let cues = &mut self.current().edit.cues;
        let Some(cue) = cues.get_mut(motion.index) else {
            return;
        };
        cue.start = a;
        cue.end = b;
        let i = motion.index;
        if (i > 0 && cues[i - 1].start > a) || cues.get(i + 1).is_some_and(|next| next.start < a) {
            let moved = cues.remove(i);
            motion.index = cues.partition_point(|other| other.start <= a);
            cues.insert(motion.index, moved);
            drag.0.set(Some(motion));
        }
        self.clock = None;
        self.request(t.clamp(a, (b - 0.001).max(a)));
        cx.notify();
    }
    fn caption_lane(&self, width: f32, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.chat();
        let d = self.length.max(0.001);
        let h = if compact { 20. } else { 24. };
        // Paint all narrow cues in a single canvas. Only allocate text widgets
        // when the label fits, even with a multi-hour transcript.
        let mut spans = Vec::with_capacity(c.edit.cues.len());
        let mut labels = Vec::new();
        for (i, q) in c.edit.cues.iter().enumerate() {
            let a = (q.start / d).clamp(0., 1.) as f32;
            let b = (q.end / d).clamp(0., 1.) as f32;
            if b <= a {
                continue;
            }
            let active = q.start <= c.time && c.time < q.end;
            spans.push((a, b, active));
            let length = (b - a) * width;
            if length < 22. {
                continue;
            }
            let color = if active { 0x313338 } else { 0x635d77 };
            labels.push(
                row()
                    .id(("cue", i))
                    .absolute()
                    .left(relative(a))
                    .w(relative(b - a))
                    .h_full()
                    .cursor_move()
                    .overflow_hidden()
                    .rounded_sm()
                    .hover(|v| v.bg(rgba(0x50545a18)))
                    .child(
                        div()
                            .w(px(6.))
                            .h_full()
                            .flex_shrink_0()
                            .cursor(CursorStyle::ResizeLeftRight)
                            .child(
                                div()
                                    .ml(px(3.))
                                    .mt(px(5.))
                                    .w(px(1.))
                                    .h(px(h - 10.))
                                    .bg(rgb(color)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .text_color(rgb(color))
                            .child(if length >= 32. {
                                q.text
                                    .chars()
                                    .take(140)
                                    .collect::<String>()
                                    .replace('\n', " ")
                            } else {
                                String::new()
                            }),
                    )
                    .child(
                        div()
                            .w(px(6.))
                            .h_full()
                            .flex_shrink_0()
                            .cursor(CursorStyle::ResizeLeftRight)
                            .child(
                                div()
                                    .ml(px(2.))
                                    .mt(px(5.))
                                    .w(px(1.))
                                    .h(px(h - 10.))
                                    .bg(rgb(color)),
                            ),
                    ),
            );
        }
        div().id("subtitle-track").relative().w_full().h(px(h)).overflow_hidden().rounded_sm()
            .bg(rgb(0xf4f4f5)).cursor_move()
            .tooltip(|_,cx|cx.new(|_|Tip("Drag a caption to move it. Drag its edges to resize. Double-click to edit.".into())).into())
            .child(canvas(|_,_,_|(),move|bounds,_,window,_|{
                let w=f32::from(bounds.size.width);
                for &(a,b,active) in &spans{
                    let pos=bounds.origin+point(px(a*w),px(0.));
                    let width=((b-a)*w-1.).max(1.);
                    window.paint_quad(fill(Bounds::new(pos,size(px(width),bounds.size.height)),
                        rgb(if active{0xdfe0e2}else{0xebeaf1})).corner_radii(px(3.)));
                }
            }).absolute().size_full())
            .children(labels)
            .child(div().absolute().top_0().bottom_0().left(relative((c.time/d)as f32)).ml(px(-1.)).w(px(2.)).bg(rgb(INK)))
            .on_mouse_down(MouseButton::Left,cx.listener(|s,e:&MouseDownEvent,w,cx|{
                let t=s.track_time(e.position.x);
                let hit=s.cue_motion(t);
                s.editor.drag_start=hit.map(|_|t);
                if e.click_count>=2 && let Some(m)=hit{
                    s.prompt_text(Text::Caption(Some(m.index)),w,cx);
                    return;
                }
                s.clock=None;
                s.request(t);
                cx.notify();
            }))
            .on_drag(CueDrag(Cell::new(None)),|_,_,_,cx|cx.new(|_|DragGhost))
            .on_drag_move(cx.listener(|s,e:&DragMoveEvent<CueDrag>,_,cx|s.move_caption(e,cx)))
            .on_mouse_down(MouseButton::Right,cx.listener(|s,e:&MouseDownEvent,_,cx|s.show(Dialog::Track(e.position),cx)))
    }
    fn range_handle(
        &self,
        edge: f64,
        opposite: f64,
        left: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = SELECTED;
        let label = INK;
        row()
            .id(if left { "range-in" } else { "range-out" })
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative((edge / self.length).clamp(0., 1.) as f32))
            .ml(px(if left { -9. } else { -5. }))
            .w(px(14.))
            .justify_center()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(
                row()
                    .w(px(9.))
                    .h(px(25.))
                    .rounded_sm()
                    .justify_center()
                    .bg(rgb(accent))
                    .shadow_sm()
                    .child(div().w(px(2.)).h(px(11.)).rounded_full().bg(rgb(label))),
            )
            .tooltip(move |_, cx| {
                cx.new(|_| {
                    Tip(format!(
                        "{} · {}",
                        if left { "In" } else { "Out" },
                        stamp(edge)
                    ))
                })
                .into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.checkpoint();
                    s.dragging = true;
                    s.editor.drag_start = Some(opposite);
                    s.seek(edge, cx);
                }),
            )
    }
    fn ruler(&self, width: f32, compact: bool, cx: &mut Context<Self>) -> Div {
        let c = self.chat();
        let d = self.length.max(0.001);
        let handle = self.track.clone();
        let accent = SELECTED;
        let (a, b) = c.trim.unwrap_or((0., d));
        let wave = &self.editor.wave;
        let mut output = col().gap_1().flex_shrink_0();
        if !self.data.prefs.hide_ticks && !compact {
            output = output.child(row().justify_between().children((0..=4).map(|i| {
                muted()
                    .font_family("Consolas")
                    .text_size(px(11.))
                    .child(stamp(d * i as f64 / 4.))
            })))
        }
        let frames = row()
            .h(px(if compact { 37. } else { 52. }))
            .w_full()
            .rounded_md()
            .overflow_hidden()
            .bg(rgb(LINE))
            .children((0..10).map(|i| {
                div()
                    .h_full()
                    .flex_1()
                    .overflow_hidden()
                    .when_some(self.thumbs.get(i), |v, f| {
                        v.child(img(f.clone()).size_full().object_fit(ObjectFit::Cover))
                    })
            }));
        let track = col()
            .id("timeline")
            .relative()
            .cursor_pointer()
            .gap(px(2.))
            .w_full()
            .child(
                canvas(move |bounds, _, _| handle.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(frames)
            .when(!wave.is_empty(), |v| {
                let peaks = wave.clone();
                v.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            let count = (w / 3.) as usize;
                            for i in 0..count {
                                let height = (peaks[i * peaks.len() / count].clamp(0., 1.).sqrt()
                                    * h)
                                    .max(1.);
                                let pos =
                                    bounds.origin + point(px(i as f32 * 3.), px((h - height) / 2.));
                                window.paint_quad(
                                    fill(Bounds::new(pos, size(px(2.), px(height))), rgb(0x899589))
                                        .corner_radii(px(1.)),
                                );
                            }
                        },
                    )
                    .w_full()
                    .h(px(if compact { 12. } else { 21. })),
                )
            })
            .when(c.trim.is_some(), |v| {
                v.child(
                    div()
                        .absolute()
                        .h_full()
                        .left_0()
                        .w(relative((a / d) as f32))
                        .bg(rgba(0xffffffad)),
                )
                .child(
                    div()
                        .absolute()
                        .h_full()
                        .right_0()
                        .w(relative((1. - b / d) as f32))
                        .bg(rgba(0xffffffad)),
                )
                .child(
                    div()
                        .absolute()
                        .h_full()
                        .left(relative((a / d) as f32))
                        .w(relative(((b - a) / d) as f32))
                        .rounded_md()
                        .border_2()
                        .border_color(rgb(accent)),
                )
            })
            .children(c.edit.notes.iter().map(|n| {
                div()
                    .absolute()
                    .left(relative((n.start / d) as f32))
                    .top_0()
                    .size(px(7.))
                    .bg(rgb(self.accent_fill()))
                    .rounded_full()
            }))
            .child(
                div()
                    .absolute()
                    .top(px(-4.))
                    .bottom(px(-4.))
                    .left(relative((c.time / d) as f32))
                    .ml(px(-1.))
                    .w(px(2.))
                    .bg(rgb(INK))
                    .child(div().ml(px(-3.)).size(px(8.)).rounded_full().bg(rgb(INK))),
            )
            .when(c.trim.is_some(), |v| {
                v.child(self.range_handle(a, b, true, cx))
                    .child(self.range_handle(b, a, false, cx))
            })
            .tooltip(|_, cx| {
                cx.new(|_| Tip("Click to seek · Drag to select · Right-click for tools".into()))
                    .into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    if s.length <= 0. {
                        return;
                    }
                    s.dragging = true;
                    let x = e.position.x;
                    let start = s.track_time(x);
                    let anchor = if e.modifiers.shift {
                        s.chat().time
                    } else {
                        start
                    };
                    if !e.modifiers.shift
                        && s.chat().trim.is_some_and(|(a, b)| start < a || start > b)
                    {
                        s.checkpoint();
                    }
                    s.editor.drag_start = Some(anchor);
                    if e.modifiers.shift {
                        s.scrub(x, cx)
                    } else {
                        s.seek(start, cx)
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e: &MouseDownEvent, _, cx| s.show(Dialog::Track(e.position), cx)),
            )
            .drag_over::<MediaDrag>(move |d, _, _, _| d.border_2().border_color(rgb(accent)))
            .on_drop(cx.listener(|s, item: &MediaDrag, _, cx| {
                if let Some(c) = s.catalog().get(item.0).cloned() {
                    s.use_clip(c, true, cx)
                }
            }));
        if !self.editing_timeline() && !c.edit.overlays.is_empty() {
            output = output.child(self.overlay_lane(width, compact, cx));
        }
        output = output.child(track);
        if !c.edit.cues.is_empty() {
            output = output.child(self.caption_lane(width, compact, cx));
        }
        if self.editing_timeline() {
            output = output.child(self.layer_lanes(width, cx));
        } else if c.edit.parts.len() > 1 {
            output = output.child(row().mt_1().gap_1().h(px(24.)).children(
                c.edit.parts.iter().enumerate().map(|(i, part)| {
                    row()
                        .id(("segment", i))
                        .min_w_0()
                        .flex_1()
                        .gap_1()
                        .cursor_move()
                        .rounded_sm()
                        .bg(rgb(0xeeeeef))
                        .h_full()
                        .px_1()
                        .child(icon("grip-vertical", 12., MUTED))
                        .child(muted().truncate().text_color(rgb(INK)).child(format!(
                            "{}   {:.1}s",
                            i + 1,
                            part.duration()
                        )))
                        .on_drag(MovePart(i), |d, _, _, cx| cx.new(|_| *d))
                        .drag_over::<MovePart>(|v, _, _, _| v.bg(rgb(0xdedfe1)))
                        .on_drop(cx.listener(move |s, d: &MovePart, _, cx| s.reorder(d.0, i, cx)))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|s, e: &MouseDownEvent, _, cx| {
                                s.show(Dialog::Track(e.position), cx)
                            }),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let parts = &s.chat().edit.parts;
                            let start = media::duration(&parts[..i]);
                            let end = start + parts[i].duration();
                            s.checkpoint();
                            s.current().trim = Some((start, end));
                            s.seek(start, cx);
                            s.save()
                        }))
                }),
            ))
        }
        output
    }
    fn playback_bar(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let c = self.chat();
        let playing = self.clock.is_some();
        row()
            .w(px(w))
            .flex_shrink_0()
            .justify_between()
            .h(px(36.))
            .child(
                row()
                    .gap_1()
                    .flex_1()
                    .font_family("Consolas")
                    .text_size(px(12.))
                    .child(stamp(c.time))
                    .when(w > 492., |v| {
                        v.child(muted().child(format!("/ {}", stamp(self.length))))
                    }),
            )
            .child(
                row()
                    .gap_1()
                    .child(hint_tool("skip-back", "Go to start").on_click(
                        cx.listener(|s, _, _, cx| s.seek(s.chat().trim.map_or(0., |v| v.0), cx)),
                    ))
                    .when(w > 490., |v| {
                        v.child(hint_tool("step-back", "Back 1/30 s").on_click(
                            cx.listener(|s, _, _, cx| s.seek(s.chat().time - 1. / 30., cx)),
                        ))
                    })
                    .child(
                        button("playback")
                            .size(px(32.))
                            .px_0()
                            .child(icon(if playing { "pause" } else { "play" }, 19., INK))
                            .on_click(cx.listener(|s, _, _, cx| s.toggle(cx))),
                    )
                    .when(w > 490., |v| {
                        v.child(hint_tool("step-forward", "Forward 1/30 s").on_click(
                            cx.listener(|s, _, _, cx| s.seek(s.chat().time + 1. / 30., cx)),
                        ))
                    })
                    .child(hint_tool("skip-forward", "Go to end").on_click(cx.listener(
                        |s, _, _, cx| s.seek(s.chat().trim.map_or(s.length, |v| v.1), cx),
                    ))),
            )
            .child(
                row()
                    .flex_1()
                    .justify_end()
                    .when(
                        !c.demo || !c.edit.music.is_empty() || !c.edit.overlays.is_empty(),
                        |v| {
                            v.child(
                                hint_tool(
                                    if self.editor.muted {
                                        "volume-x"
                                    } else {
                                        "volume-2"
                                    },
                                    "Toggle preview sound",
                                )
                                .on_click(cx.listener(
                                    |s, _, _, cx| {
                                        s.editor.muted = !s.editor.muted;
                                        s.sync_sound();
                                        cx.notify()
                                    },
                                )),
                            )
                        },
                    )
                    .child(
                        hint_tool(
                            if self.theater { "minimize" } else { "maximize" },
                            "Theater mode",
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            if s.editing_timeline() {
                                s.close_inspector(cx)
                            } else {
                                s.theater = !s.theater;
                            }
                            cx.notify()
                        })),
                    ),
            )
    }
    pub fn screen(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.chat();
        let t = c.time;
        let edit = &c.edit;
        let font = match edit.style.font {
            1 => "Georgia",
            2 => "Consolas",
            _ => "Segoe UI",
        };
        let mut opacity: f32 = 0.;
        let mut boundary = 0.;
        if edit.style.transition != 0 {
            for part in edit.parts.iter().take(edit.parts.len().saturating_sub(1)) {
                boundary += part.duration();
                opacity = opacity.max((1. - ((t - boundary) / 0.2).abs()).clamp(0., 1.) as f32)
            }
        }
        let title_size = (height * 0.08).min(width * 0.1);
        let size = (height * 0.046).min(width * 0.065).max(10.);
        let captions = edit
            .cues
            .iter()
            .filter(|q| q.start <= t && t < q.end)
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let elapsed = t - c.trim.map_or(0., |v| v.0);
        row()
            .id("screen")
            .relative()
            .justify_center()
            .w(px(width))
            .h(px(height))
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(if self.frame.is_some() {
                0x141414
            } else {
                0xf0f0ee
            }))
            .cursor_pointer()
            .when_some(self.frame.clone(), |v, f| {
                v.child(img(f).absolute().size_full().object_fit(ObjectFit::Contain))
            })
            .when(self.frame.is_none(), |v| {
                v.child(
                    col()
                        .items_center()
                        .px_4()
                        .gap_2()
                        .child(icon("film", 27., MUTED))
                        .child(bold().child(if !self.error.is_empty() {
                            "Could not open clip"
                        } else if self.worker.is_some() {
                            "Preparing preview…"
                        } else {
                            "Drop videos here"
                        }))
                        .when(self.worker.is_none(), |v| {
                            v.child(
                                muted()
                                    .text_center()
                                    .child("Click to import into this project"),
                            )
                        }),
                )
            })
            .when(edit.style.look != 0, |v| {
                v.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(rgba(graphics::tint(edit.style.look))),
                )
            })
            .when(
                c.demo && edit.title.is_empty() && self.frame.is_some(),
                |v| {
                    v.child(
                        col()
                            .items_center()
                            .mt(px(width * 0.11))
                            .text_color(rgb(0xfffbed))
                            .child(
                                div()
                                    .font_family("Georgia")
                                    .text_size(px(width * 0.084))
                                    .line_height(px(width * 0.11))
                                    .child("Afterglow"),
                            )
                            .child(
                                bold()
                                    .text_size(px(width * 0.013 + 1.))
                                    .child("A   S H O R T   F I L M"),
                            ),
                    )
                },
            )
            .when(
                self.frame.is_some() && !edit.title.is_empty() && elapsed < 3.,
                |v| {
                    let progress = (elapsed / 0.34).clamp(0., 1.) as f32;
                    v.child(
                        bold()
                            .text_center()
                            .font_family(font)
                            .text_color(rgb(WHITE))
                            .text_size(px(title_size))
                            .line_height(px(title_size * 1.22))
                            .max_w(px(width * 0.86))
                            .relative()
                            .top(px(12. * (1. - progress)))
                            .opacity(progress)
                            .child(edit.title.clone()),
                    )
                },
            )
            .when(self.frame.is_some() && !captions.is_empty(), |v| {
                v.child(
                    bold()
                        .absolute()
                        .bottom(px(height * 0.09))
                        .max_w(px(width * 0.91))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .font_family(font)
                        .text_size(px(size))
                        .text_center()
                        .line_height(px(size * 1.25))
                        .text_color(rgb(WHITE))
                        .bg(rgba(0x111319c8))
                        .child(captions),
                )
            })
            .when(opacity > 0., |v| {
                v.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(rgb(if edit.style.transition == 1 { 0 } else { WHITE }))
                        .opacity(opacity),
                )
            })
            .when_some(self.transform_box(width, height, cx), |v, b| v.child(b))
            .drag_over::<MediaDrag>(|v, _, _, _| v.border_2().border_color(rgb(0x95989c)))
            .on_drop(cx.listener(|s, item: &MediaDrag, _, cx| {
                if s.review.is_some() {
                    return;
                }
                if s.length > 0. {
                    s.overlay_clip(item.0, cx)
                } else if let Some(clip) = s.catalog().get(item.0).cloned() {
                    s.use_clip(clip, false, cx)
                }
            }))
            .on_click(cx.listener(|s, _, w, cx| {
                s.panel.focus.focus(w, cx);
                if s.frame.is_some() {
                    s.toggle(cx)
                } else if s.review.is_none() && s.chat().path.is_none() {
                    s.browse(cx)
                }
            }))
    }
    pub fn preview(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Div {
        let editing = self.editing_timeline();
        row()
            .w(px(w))
            .h_full()
            .flex_shrink_0()
            .child(self.viewer(if editing { (w - 260.).max(1.) } else { w }, h, cx))
            .when(editing, |v| v.child(self.inspector_view(cx)))
    }
    fn viewer(&self, w: f32, h: f32, cx: &mut Context<Self>) -> Div {
        let c = self.chat();
        let editing = self.editing_timeline();
        let lib = self.library.open && !self.theater;
        let compact = h < 665. || lib || editing && h < 760.;
        let layer_h = if editing {
            let n = usize::from(!c.edit.parts.is_empty())
                + c.edit.graphics.len()
                + c.edit.music.len()
                + c.edit.overlays.len();
            29. * n.min(4) as f32
        } else {
            0.
        };
        let available = (h
            - if compact { 210. } else { 254. }
            - layer_h
            - if lib { 102. } else { 0. }
            - if !editing && c.edit.parts.len() > 1 {
                28.
            } else {
                0.
            }
            - if !editing && !c.edit.overlays.is_empty() {
                29.
            } else {
                0.
            }
            - if !c.edit.cues.is_empty() { 28. } else { 0. })
        .max(87.);
        let aspect = if self.resolution.1 > 0 && self.frame.is_some() {
            self.resolution.0 as f32 / self.resolution.1 as f32
        } else {
            16. / 9.
        };
        let width = (w - 36.).min(available * aspect).max(40.);
        let loaded = self.length > 0.;
        let toolbar = row()
            .h(px(38.))
            .w_full()
            .gap_1()
            .flex_shrink_0()
            .child(
                hint_tool("undo-2", "Undo · Ctrl Z")
                    .when(c.undo.is_empty(), |v| v.opacity(0.4))
                    .on_click(cx.listener(|s, _, _, cx| s.history_step(false, cx))),
            )
            .child(
                hint_tool("redo-2", "Redo · Ctrl Y")
                    .when(c.redo.is_empty(), |v| v.opacity(0.4))
                    .on_click(cx.listener(|s, _, _, cx| s.history_step(true, cx))),
            )
            .child(div().flex_1())
            .when_some(c.trim, |v, (a, b)| {
                v.child(
                    button("range")
                        .h(px(28.))
                        .gap_1()
                        .bg(rgb(0xeeeeef))
                        .child(muted().text_color(rgb(INK)).child(format!("{:.1}s", b - a)))
                        .child(icon("x", 12., INK))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.checkpoint();
                            s.current().trim = None;
                            s.save();
                            cx.notify()
                        })),
                )
            })
            .when(c.trim.is_none() && w > 406., |v| {
                v.child(muted().child(if loaded {
                    format!("{} × {}", self.resolution.0, self.resolution.1)
                } else {
                    "Timeline".into()
                }))
            })
            .child(div().flex_1())
            .when(!c.demo, |v| {
                v.child(
                    hint_tool("scissors", "Split at playhead")
                        .on_click(cx.listener(|s, _, _, cx| s.split(cx))),
                )
            })
            .child(
                hint_tool("captions", "Captions & transcription")
                    .on_click(cx.listener(|s, _, _, cx| s.show(Dialog::Captions, cx))),
            )
            .when(w > 398., |v| {
                v.child(
                    hint_tool("bookmark-plus", "Add timed note")
                        .on_click(cx.listener(|s, _, w, cx| s.prompt_text(Text::Note, w, cx))),
                )
            })
            .child(
                hint_tool("ellipsis", "Edit tools")
                    .on_click(cx.listener(|s, _, _, cx| s.show(Dialog::Tools, cx))),
            );
        col()
            .w(px(w))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(0xfafafa))
            .on_drop(cx.listener(|s, item: &OverlayDrag, w, cx| {
                s.place_overlay(item, w.mouse_position().x, cx)
            }))
            .child(
                row()
                    .h(px(53.))
                    .flex_shrink_0()
                    .px_4()
                    .gap_1()
                    .child(
                        hint_tool("library", "Toggle clip strip").on_click(cx.listener(
                            |s, _, _, cx| {
                                if s.editing_timeline() {
                                    s.toggle_layer_picker(cx)
                                } else {
                                    s.theater = false;
                                    s.open_library(cx)
                                }
                            },
                        )),
                    )
                    .child(
                        bold()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(c.title()),
                    )
                    .child(
                        hint_tool("folder-open", "Import · Ctrl O")
                            .on_click(cx.listener(|s, _, _, cx| s.browse(cx))),
                    )
                    .when(!editing && loaded, |v| {
                        v.child(
                            button("edit-timeline")
                                .h(px(31.))
                                .gap_1()
                                .border_1()
                                .border_color(rgb(0xdddddd))
                                .child(icon("sliders-horizontal", 14., INK))
                                .when(w > 365., |v| {
                                    v.child(div().text_size(px(12.)).child("Edit timeline"))
                                })
                                .tooltip(|_, cx| {
                                    cx.new(|_| Tip("Edit timeline · Ctrl Shift E".into()))
                                        .into()
                                })
                                .on_click(cx.listener(|s, _, w, cx| s.toggle_inspector(w, cx))),
                        )
                    })
                    .child(
                        self.primary("export")
                            .px_3()
                            .h(px(31.))
                            .gap_1()
                            .text_size(px(13.))
                            .when(!loaded, |v| v.opacity(0.5))
                            .child(icon("arrow-down-to-line", 14., self.accent_text()))
                            .child(match self.desk.active_exports() {
                                0 => "Export".into(),
                                n => format!("Export · {n}"),
                            })
                            .on_click(cx.listener(|s, _, _, cx| s.export(false, cx))),
                    ),
            )
            .when(lib, |v| v.child(self.library_view(w, cx)))
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .px(px(18.))
                    .gap_1()
                    .child(self.screen(width, width / aspect, cx))
                    .when(!self.error.is_empty(), |v| {
                        v.child(
                            muted()
                                .text_color(rgb(0xb13a35))
                                .truncate()
                                .child(self.error.clone()),
                        )
                    })
                    .when(loaded, |v| {
                        v.child(self.playback_bar(width.max(284.).min(w - 36.), cx))
                    }),
            )
            .when(loaded, |v| {
                v.child(
                    col()
                        .px(px(18.))
                        .pb_5()
                        .gap_2()
                        .flex_shrink_0()
                        .child(toolbar)
                        .child(self.ruler(w - 36., compact, cx)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{CueMotion, Grip, Overlay, overlay_slot};
    #[test]
    fn overlay_drop_finds_nearest_gap_and_can_cross_neighbours() {
        let layer = |at: f64, start: f64, end: f64| Overlay {
            fx: Default::default(),
            path: "sample.mp4".into(),
            at,
            start,
            end,
        };
        let track = [layer(0., 0., 2.), layer(3., 7., 9.), layer(6., 1., 3.)];
        assert_eq!(overlay_slot(&track, 1, -1., 12.), Some(2.));
        assert_eq!(overlay_slot(&track, 1, 5., 12.), Some(4.));
        assert_eq!(overlay_slot(&track, 1, 6.5, 12.), Some(8.));
        assert_eq!(overlay_slot(&track, 1, 12., 12.), Some(10.));
        assert_eq!(overlay_slot(&track, 1, 9., 9.), Some(4.));
        assert_eq!(overlay_slot(&track, 3, 0., 12.), None);
    }
    #[test]
    fn retime_clamps_to_timeline_and_preserves_offset() {
        let motion = CueMotion {
            chat: 1,
            revision: 0,
            index: 0,
            anchor: 4.,
            start: 2.,
            end: 5.,
            grip: Grip::Body,
        };
        assert_eq!(motion.moved(7., 10.), (5., 8.));
        assert_eq!(motion.moved(10., 10.), (7., 10.));
        assert_eq!(motion.moved(0., 10.), (0., 3.));
        let left = CueMotion {
            grip: Grip::Left,
            anchor: 2.,
            ..motion
        };
        let right = CueMotion {
            grip: Grip::Right,
            anchor: 5.,
            ..motion
        };
        assert_eq!(left.moved(8., 10.), (4.92, 5.));
        assert_eq!(right.moved(0., 10.), (2., 2.08));
    }
}
