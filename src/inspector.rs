//! Full-window timeline editor. Gestures stage a ghost/outline and commit once
//! on release, so a long drag never starts dozens of decoders or undo entries.
use super::*;
use crate::{
    editor::{Edit, Overlay},
    motion::{Fx, Keyframe},
    ui::*,
};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Main(usize),
    Video(usize),
    Graphic(usize),
    Audio(usize),
}
use Target::*;
impl Target {
    fn visual(self) -> bool {
        !matches!(self, Audio(_))
    }
    fn index(self) -> usize {
        match self {
            Main(i) | Video(i) | Graphic(i) | Audio(i) => i,
        }
    }
    fn tag(self) -> &'static str {
        match self {
            Main(_) => "V1",
            Video(_) => "PiP",
            Graphic(_) => "Art",
            Audio(_) => "♪",
        }
    }
    fn timing(self, edit: &Edit) -> Option<(f64, f64)> {
        match self {
            Main(i) => {
                let s = edit.parts.get(i)?;
                Some((media::duration(&edit.parts[..i]), s.duration()))
            }
            Graphic(i) => {
                let g = edit.graphics.get(i)?;
                Some((g.at, g.duration))
            }
            Video(i) | Audio(i) => {
                let o = if self.visual() {
                    &edit.overlays
                } else {
                    &edit.music
                }
                .get(i)?;
                Some((o.at, o.duration()))
            }
        }
    }
    fn fx(self, edit: &Edit) -> Option<&Fx> {
        Some(match self {
            Main(i) => &edit.parts.get(i)?.fx,
            Video(i) => &edit.overlays.get(i)?.fx,
            Graphic(i) => &edit.graphics.get(i)?.fx,
            Audio(i) => &edit.music.get(i)?.fx,
        })
    }
    fn fx_mut(self, edit: &mut Edit) -> Option<&mut Fx> {
        Some(match self {
            Main(i) => &mut edit.parts.get_mut(i)?.fx,
            Video(i) => &mut edit.overlays.get_mut(i)?.fx,
            Graphic(i) => &mut edit.graphics.get_mut(i)?.fx,
            Audio(i) => &mut edit.music.get_mut(i)?.fx,
        })
    }
    fn label(self, edit: &Edit) -> String {
        let path = match self {
            Main(i) => &edit.parts[i].path,
            Video(i) => &edit.overlays[i].path,
            Audio(i) => &edit.music[i].path,
            Graphic(i) => {
                let g = &edit.graphics[i];
                if let Some(p) = g.image.as_ref() {
                    p
                } else if g.text.is_empty() {
                    return "Rectangle".into();
                } else {
                    return g.text.chars().take(80).collect();
                }
            }
        };
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Start,
    End,
    Move,
    Pan,
    Resize,
}
#[derive(Clone, Copy)]
struct Gesture {
    key: (u64, u64),
    item: Target,
    handle: Handle,
    anchor: Point<Pixels>,
    width: f64,
    height: f64,
    at: f64,
    duration: f64,
    x: f64,
    y: f64,
    scale: f64,
    moved: bool,
    insert: Option<usize>,
}
#[derive(Clone, Copy, PartialEq)]
enum Field {
    X,
    Y,
    Scale,
    Rotation,
    Opacity,
    Speed,
    Volume,
    FadeIn,
    FadeOut,
    Brightness,
    Contrast,
    Saturation,
    Zoom,
    Text,
    Color,
    At,
    Length,
}
use Field::*;
impl Field {
    fn spec(self) -> (&'static str, f64, f64, f64) {
        match self {
            X => ("Center X %", 0., 100., 1.),
            Y => ("Center Y %", 0., 100., 1.),
            Scale => ("Scale %", 5., 400., 5.),
            Rotation => ("Rotation °", -360., 360., 5.),
            Opacity => ("Opacity %", 0., 100., 5.),
            Speed => ("Speed ×", 0.5, 2., 0.1),
            Volume => ("Volume %", 0., 100., 5.),
            FadeIn => ("Fade in · s", 0., 120., 0.1),
            FadeOut => ("Fade out · s", 0., 120., 0.1),
            Brightness => ("Brightness", -100., 100., 5.),
            Contrast => ("Contrast %", 0., 200., 5.),
            Saturation => ("Saturation %", 0., 200., 5.),
            Zoom => ("Zoom key %", 10., 400., 10.),
            Text => ("Text", 0., 0., 0.),
            Color => ("Hex color", 0., 0., 0.),
            At => ("Start · s", 0., f64::MAX, 0.1),
            Length => ("Length · s", 0.04, f64::MAX, 0.1),
        }
    }
    fn number(self, fx: &Fx, at: f64, len: f64, local: f64) -> f64 {
        match self {
            X => fx.x * 100.,
            Y => fx.y * 100.,
            Scale => fx.scale * 100.,
            Rotation => fx.rotation,
            Opacity => fx.opacity * 100.,
            Speed => fx.speed,
            Volume => fx.volume * 100.,
            FadeIn => fx.fade_in,
            FadeOut => fx.fade_out,
            Brightness => fx.brightness * 100.,
            Contrast => fx.contrast * 100.,
            Saturation => fx.saturation * 100.,
            Zoom => fx.zoom(local) * 100.,
            At => at,
            Length => len,
            Text | Color => 0.,
        }
    }
    fn set(self, fx: &mut Fx, n: f64, local: f64) {
        match self {
            X => fx.x = n / 100.,
            Y => fx.y = n / 100.,
            Scale => fx.scale = n / 100.,
            Rotation => fx.rotation = n,
            Opacity => fx.opacity = n / 100.,
            Speed => {
                let factor = fx.speed / n;
                for k in &mut fx.keyframes {
                    k.at *= factor;
                }
                fx.speed = n;
            }
            Volume => fx.volume = n / 100.,
            FadeIn => {
                fx.fade_in = n;
                fx.lead = 0.;
            }
            FadeOut => {
                fx.fade_out = n;
                fx.tail = 0.;
            }
            Brightness => fx.brightness = n / 100.,
            Contrast => fx.contrast = n / 100.,
            Saturation => fx.saturation = n / 100.,
            Zoom => {
                fx.keyframes.retain(|k| (k.at - local).abs() > 0.015);
                fx.keyframes.push(Keyframe {
                    at: local,
                    zoom: n / 100.,
                });
                fx.keyframes.sort_by(|a, b| a.at.total_cmp(&b.at));
            }
            Text | Color | At | Length => {}
        }
    }
}
pub struct Inspector {
    open: bool,
    video_picker: bool,
    selected: Vec<Target>,
    snap: bool,
    field: Entity<Input>,
    editing: Option<(Field, Target, u64)>,
    drag: Option<Gesture>,
    transform: bool,
}
impl Inspector {
    pub fn new(cx: &mut Context<Studio>) -> Self {
        Self {
            open: false,
            video_picker: false,
            selected: vec![],
            snap: true,
            field: cx.new(|cx| Input::new("Value", cx).single_line()),
            editing: None,
            drag: None,
            transform: false,
        }
    }
}

fn near(value: f64, points: impl IntoIterator<Item = f64>, tolerance: f64) -> f64 {
    points
        .into_iter()
        .filter(|p| (*p - value).abs() <= tolerance)
        .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
        .unwrap_or(value)
}
fn move_indices(n: usize, selected: &[usize], to: usize) -> Vec<usize> {
    let mut out: Vec<_> = (0..n).filter(|i| !selected.contains(i)).collect();
    let insert = out.partition_point(|&i| i < to);
    out.splice(insert..insert, (0..n).filter(|i| selected.contains(i)));
    out
}
fn sort_video(edit: &mut Edit, item: Target) -> Target {
    let Video(i) = item else { return item };
    let clip = edit.overlays.remove(i);
    let pos = edit.overlays.partition_point(|o| o.at <= clip.at);
    edit.overlays.insert(pos, clip);
    Video(pos)
}
impl Studio {
    pub fn inspector_typing(&self, w: &Window, cx: &App) -> bool {
        self.editing_timeline()
            && self.inspector.editing.is_some()
            && self.inspector.field.focus_handle(cx).is_focused(w)
    }
    pub fn toggle_layer_picker(&mut self, cx: &mut Context<Self>) {
        self.inspector.video_picker = !self.inspector.video_picker;
        cx.notify();
    }
    pub fn editing_timeline(&self) -> bool {
        self.theater && self.inspector.open && self.review.is_none()
    }
    pub fn close_inspector(&mut self, cx: &mut Context<Self>) {
        if self.inspector.open {
            self.theater = false;
            self.inspector.open = false;
            self.inspector.drag = None;
            self.inspector.selected.clear();
            self.inspector.editing = None;
            self.inspector.transform = false;
            cx.notify();
        }
    }
    pub fn toggle_inspector(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.editing_timeline() {
            self.close_inspector(cx);
            self.input.focus_handle(cx).focus(w, cx);
            return;
        }
        if self.length <= 0. || self.review.is_some() {
            return;
        }
        if self.chat().edit.parts.is_empty() && !self.chat().demo {
            self.current().edit.parts = self.parts();
        }
        self.theater = true;
        self.inspector.open = true;
        self.inspector.video_picker = false;
        self.inspector.selected.clear();
        self.inspector.editing = None;
        self.inspector.transform = false;
        self.panel.focus.focus(w, cx);
        self.clock = None;
        self.sync_sound();
        cx.notify()
    }
    fn active_layer(&self) -> Option<Target> {
        let c = self.chat();
        if let Some(&t) = self
            .inspector
            .selected
            .last()
            .filter(|t| t.fx(&c.edit).is_some())
        {
            return Some(t);
        }
        let mut end = 0.;
        let i = c
            .edit
            .parts
            .iter()
            .position(|p| {
                end += p.duration();
                end > c.time
            })
            .or_else(|| c.edit.parts.len().checked_sub(1))?;
        Some(Main(i))
    }
    fn selected_layers(&self) -> Vec<Target> {
        let mut valid = self
            .inspector
            .selected
            .iter()
            .copied()
            .filter(|t| t.fx(&self.chat().edit).is_some())
            .collect::<Vec<_>>();
        if valid.is_empty() {
            valid.extend(self.active_layer());
        }
        valid
    }
    pub fn inspector_shortcut(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        if k.modifiers.control && k.modifiers.shift && k.key == "e" {
            self.toggle_inspector(w, cx);
            return true;
        }
        if !self.editing_timeline() {
            return false;
        }
        if self.inspector_typing(w, cx) {
            match k.key.as_str() {
                "escape" => {
                    self.inspector.editing = None;
                    self.panel.focus.focus(w, cx);
                    cx.notify();
                }
                "enter" => self.submit_property(w, cx),
                _ => return false,
            }
            return true;
        }
        match (k.modifiers.control, k.key.as_str()) {
            (false, "escape") if self.inspector.drag.take().is_some() => cx.notify(),
            (false, "escape") if self.inspector.transform => {
                self.inspector.transform = false;
                cx.notify()
            }
            (false, "escape") => self.close_inspector(cx),
            (true, "l") => self.toggle_layer_picker(cx),
            (true, "b") => self.split(cx),
            (true, "a") => {
                self.inspector.selected = (0..self.chat().edit.parts.len()).map(Main).collect();
                cx.notify()
            }
            (false, "delete") if !self.inspector.selected.is_empty() => self.delete_layers(cx),
            (false, "left" | "right") => {
                let dir = if k.key == "left" { -1. } else { 1. };
                self.seek(
                    self.chat().time + dir * if k.modifiers.shift { 1. } else { 1. / 30. },
                    cx,
                )
            }
            _ => return false,
        }
        true
    }
    fn delete_layers(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_layers();
        if selected.is_empty() {
            return;
        }
        let edit = &self.chat().edit;
        if selected.iter().any(|t| matches!(t, Main(_))) {
            let mut at = 0.;
            let mut spans = vec![];
            for (i, s) in edit.parts.iter().enumerate() {
                let end = at + s.duration();
                if !selected.contains(&Main(i)) {
                    spans.push((at, end));
                }
                at = end;
            }
            self.inspector.selected.clear();
            self.rebuild(&spans, 0., cx);
            return;
        }
        self.checkpoint();
        let edit = &mut self.current().edit;
        for item in selected {
            match item {
                Video(i) => {
                    edit.overlays.remove(i);
                }
                Audio(i) => {
                    edit.music.remove(i);
                }
                Graphic(i) => {
                    edit.graphics.remove(i);
                }
                _ => {}
            }
        }
        self.inspector.selected.clear();
        self.inspector.transform = false;
        self.changed(cx);
    }
    fn set_layer(&mut self, item: Target, cx: &mut Context<Self>) {
        self.inspector.selected = vec![item];
        self.inspector.editing = None;
        self.changed(cx);
    }
    fn new_graphic(&mut self, image: Option<PathBuf>, text: &str, cx: &mut Context<Self>) {
        if self.length < 0.04 {
            return;
        }
        self.checkpoint();
        let (at, end) = self.chat().trim.unwrap_or_else(|| {
            let at = self.chat().time.min((self.length - 0.04).max(0.));
            (at, (at + 3.).min(self.length))
        });
        let c = self.current();
        // Show the graphic after its entrance, not the invisible first frame.
        c.time = at + ((end - at) * 0.5).min(0.45);
        let layer = Graphic(c.edit.graphics.len());
        let mut fx = Fx::default();
        fx.scale = if image.is_some() || text.is_empty() {
            0.35
        } else {
            0.6
        };
        c.edit.graphics.push(crate::motion::Graphic {
            at,
            duration: end - at,
            text: text.into(),
            image,
            animation: "fade".into(),
            color: 0xffffff,
            fx,
            ..Default::default()
        });
        self.set_layer(layer, cx);
    }
    fn pick_asset(&mut self, music: bool, cx: &mut Context<Self>) {
        let id = self.chat().id;
        let rev = self.chat().media_revision;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if music {
                    "Link audio"
                } else {
                    "Link PNG or JPEG"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let file = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if music {
                        video::audio_duration(&file)
                    } else {
                        image::image_dimensions(&file)
                            .map(|_| 0.)
                            .map_err(|_| "Choose a readable PNG or JPEG.".to_string())
                    }
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.chat().id != id || s.chat().media_revision != rev || !s.editing_timeline() {
                    return;
                }
                let len = match result {
                    Ok(n) => n,
                    Err(e) => {
                        s.notice(e, cx);
                        return;
                    }
                };
                if !music {
                    s.new_graphic(Some(path), "", cx);
                    return;
                }
                let at = s.chat().time;
                let end = len.min(s.length - at);
                if !end.is_finite() || end < 0.04 {
                    s.notice(
                        "Place the playhead before the end and choose an audio file.",
                        cx,
                    );
                    return;
                }
                s.checkpoint();
                let index = s.chat().edit.music.len();
                s.current().edit.music.push(Overlay {
                    path,
                    at,
                    start: 0.,
                    end,
                    fx: Fx::default(),
                    ..Default::default()
                });
                s.set_layer(Audio(index), cx);
            });
        })
        .detach();
    }
    fn start_gesture(
        &mut self,
        item: Target,
        handle: Handle,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
        width: f32,
        height: f32,
    ) {
        cx.stop_propagation();
        if !self.editing_timeline() || self.length <= 0. {
            return;
        }
        self.inspector.editing = None;
        self.panel.focus.focus(w, cx);
        let c = self.chat();
        let Some((at, duration)) = item.timing(&c.edit) else {
            return;
        };
        let Some(fx) = item.fx(&c.edit) else { return };
        let gesture = Gesture {
            key: (c.id, c.media_revision),
            item,
            handle,
            anchor: e.position,
            width: width.max(1.) as f64,
            height: height.max(1.) as f64,
            at,
            duration,
            x: fx.x,
            y: fx.y,
            scale: fx.scale,
            moved: false,
            insert: None,
        };
        self.clock = None;
        self.sync_sound();
        let selection = &mut self.inspector.selected;
        if handle == Handle::Move
            && matches!(item, Main(_))
            && (e.modifiers.control || e.modifiers.shift)
        {
            selection.retain(|t| matches!(t, Main(_)));
            if e.modifiers.shift
                && let Some(last) = selection.last()
            {
                let (a, b) = (last.index(), item.index());
                *selection = (a.min(b)..=a.max(b)).map(Main).collect();
            } else if selection.contains(&item) {
                selection.retain(|&t| t != item);
            } else {
                selection.push(item);
            }
            cx.notify();
            return;
        }
        if !selection.contains(&item) || handle != Handle::Move {
            *selection = vec![item];
        }
        if !item.visual() {
            self.inspector.transform = false;
        }
        self.inspector.drag = Some(gesture);
        if handle == Handle::Move && (self.chat().time < at || self.chat().time >= at + duration) {
            self.seek(at + (duration * 0.5).min(0.1), cx);
        }
        cx.notify();
    }
    pub fn inspector_drag(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(mut d) = self.inspector.drag else {
            return;
        };
        let c = self.chat();
        if !self.editing_timeline()
            || d.key != (c.id, c.media_revision)
            || e.pressed_button != Some(MouseButton::Left)
        {
            self.inspector.drag = None;
            cx.notify();
            return;
        }
        let Some((at, len)) = d.item.timing(&c.edit) else {
            return;
        };
        let Some(fx) = d.item.fx(&c.edit) else { return };
        let delta = e.position - d.anchor;
        let dx = f32::from(delta.x) as f64;
        let dy = f32::from(delta.y) as f64;
        if !d.moved && dx.abs().max(dy.abs()) < 2.5 {
            return;
        }
        d.moved = true;
        let snap = self.inspector.snap && !e.modifiers.alt;
        let screen_snap = |f: f64, scale: f64| {
            if snap {
                near(f, [0., 0.25, 0.5, 0.75, 1.], 6. / scale)
            } else {
                f
            }
        };
        let timeline_snap = |t: f64| {
            if !snap {
                return t;
            }
            let mut points = vec![0., self.length, c.time];
            let mut edge = 0.;
            for clip in &c.edit.parts {
                edge += clip.duration();
                points.push(edge);
            }
            for cue in &c.edit.cues {
                points.extend([cue.start, cue.end]);
            }
            for g in &c.edit.graphics {
                points.extend([g.at, g.at + g.duration]);
            }
            for o in c.edit.overlays.iter().chain(&c.edit.music) {
                points.extend([o.at, o.finish()]);
            }
            near(t, points, 6. * self.length / d.width)
        };
        let dt = dx * self.length / d.width;
        let min = 0.04_f64.min(len);
        match d.handle {
            Handle::Pan => {
                d.x = screen_snap(fx.x + dx / d.width, d.width).clamp(0., 1.);
                d.y = screen_snap(fx.y + dy / d.height, d.height).clamp(0., 1.);
            }
            Handle::Resize => {
                d.scale = (fx.scale + 2. * dx / d.width).clamp(0.05, 4.);
            }
            Handle::Move if matches!(d.item, Main(_)) => {
                let t = self.track_time(e.position.x);
                let mut cursor = 0.;
                let mut index = 0;
                for part in &c.edit.parts {
                    if t < cursor + part.duration() / 2. {
                        break;
                    }
                    cursor += part.duration();
                    index += 1;
                }
                d.at = cursor;
                d.insert = Some(index);
            }
            Handle::Move => {
                let raw = at + dt;
                let head = timeline_snap(raw);
                let tail = timeline_snap(raw + len);
                d.at = if head != raw { head } else { tail - len }
                    .clamp(0., (self.length - len).max(0.));
            }
            Handle::Start => {
                let min_at = match d.item {
                    Main(_) => at,
                    Graphic(_) => 0.,
                    Video(i) => at - c.edit.overlays[i].start / fx.rate(),
                    Audio(i) => at - c.edit.music[i].start / fx.rate(),
                };
                d.at =
                    timeline_snap(at + dt).clamp(min_at.max(0.).min(at), (at + len - min).max(at));
                d.duration = at + len - d.at;
            }
            Handle::End => {
                let max = if matches!(d.item, Graphic(_)) {
                    self.length - at
                } else {
                    len
                };
                d.duration = (timeline_snap(at + len + dt) - at).clamp(min, max.max(min));
            }
        }
        self.inspector.drag = Some(d);
        cx.notify();
    }
    pub fn finish_inspector_drag(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.inspector.drag.take() else {
            return;
        };
        cx.notify();
        if !d.moved
            || !self.editing_timeline()
            || d.key != (self.chat().id, self.chat().media_revision)
        {
            return;
        }
        let Some((at, len)) = d.item.timing(&self.chat().edit) else {
            return;
        };
        match d.handle {
            Handle::Pan | Handle::Resize => {
                self.checkpoint();
                if let Some(fx) = d.item.fx_mut(&mut self.current().edit) {
                    fx.x = d.x;
                    fx.y = d.y;
                    fx.scale = d.scale;
                }
                self.changed(cx);
            }
            Handle::Move if matches!(d.item, Main(_)) => {
                let Some(to) = d.insert else { return };
                let selected = self
                    .selected_layers()
                    .into_iter()
                    .map(Target::index)
                    .collect::<Vec<_>>();
                let parts = &self.chat().edit.parts;
                let order = move_indices(parts.len(), &selected, to);
                if order.iter().copied().eq(0..parts.len()) {
                    return;
                }
                let mut pos = 0.;
                let ranges = parts
                    .iter()
                    .map(|part| {
                        let at = pos;
                        pos += part.duration();
                        (at, pos)
                    })
                    .collect::<Vec<_>>();
                self.inspector.selected = order
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| selected.contains(n).then_some(Main(i)))
                    .collect();
                let spans = order.iter().map(|&i| ranges[i]).collect::<Vec<_>>();
                let time = spans
                    .iter()
                    .take(self.inspector.selected[0].index())
                    .map(|(a, b)| b - a)
                    .sum();
                self.rebuild(&spans, time, cx);
            }
            _ if matches!(d.item, Main(_)) => {
                let (a, b) = if d.handle == Handle::Start {
                    (at, d.at)
                } else {
                    (at + d.duration, at + len)
                };
                if b - a > 0.001 {
                    self.rebuild(&[(0., a), (b, self.length)], a, cx);
                }
            }
            _ => {
                self.checkpoint();
                let c = self.current();
                match d.item {
                    Graphic(i) => {
                        let g = &mut c.edit.graphics[i];
                        if d.handle != Handle::Move {
                            let offset = d.at - at;
                            g.elapsed = (g.elapsed + offset).max(0.);
                            g.fx = g.fx.sliced(offset, offset + d.duration, len);
                        }
                        g.at = d.at;
                        g.duration = d.duration;
                    }
                    Video(i) | Audio(i) => {
                        let o = if d.item.visual() {
                            &mut c.edit.overlays[i]
                        } else {
                            &mut c.edit.music[i]
                        };
                        if d.handle == Handle::Start {
                            o.start = (o.start + (d.at - at) * o.fx.rate()).max(0.);
                        }
                        if d.handle != Handle::Move {
                            let offset = d.at - at;
                            o.fx = o.fx.sliced(offset, offset + d.duration, len);
                        }
                        o.at = d.at;
                        o.end = o.start + d.duration * o.fx.rate();
                    }
                    _ => {}
                }
                c.time = d.at + (d.duration * 0.5).min(0.45);
                let item = sort_video(&mut c.edit, d.item);
                self.set_layer(item, cx);
            }
        }
    }
    fn submit_property(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((field, item, rev)) = self.inspector.editing else {
            return;
        };
        if self.chat().media_revision != rev || self.active_layer() != Some(item) {
            self.inspector.editing = None;
            cx.notify();
            return;
        }
        let raw = self.inspector.field.read(cx).value();
        if field == Text || field == Color {
            let Graphic(i) = item else { return };
            let color = u32::from_str_radix(raw.trim().trim_start_matches('#'), 16)
                .ok()
                .filter(|&n| n <= 0xffffff);
            if field == Color && color.is_none() {
                self.notice("Use a hex color such as #F4D52A.", cx);
                return;
            }
            self.checkpoint();
            let g = &mut self.current().edit.graphics[i];
            if field == Text {
                g.text = raw.trim().to_owned();
            } else if let Some(n) = color {
                g.color = n;
            }
            self.inspector.editing = None;
            self.changed(cx);
        } else if let Ok(n) = raw.trim().replace(',', ".").parse::<f64>()
            && n.is_finite()
        {
            self.inspector.editing = None;
            self.adjust_property(field, n, cx);
        } else {
            self.notice("Enter a finite number.", cx);
            return;
        }
        self.panel.focus.focus(w, cx);
    }
    fn adjust_property(&mut self, field: Field, n: f64, cx: &mut Context<Self>) {
        if self.length <= 0. || !n.is_finite() {
            return;
        }
        let (_, min, max, _) = field.spec();
        let n = n.clamp(min, max);
        let selected = self.selected_layers();
        let Some(&item) = selected.last() else { return };
        let length = self.length;
        self.checkpoint();
        let c = self.current();
        for &target in &selected {
            let Some((at, len)) = target.timing(&c.edit) else {
                continue;
            };
            let local = (c.time - at).clamp(0., len);
            match field {
                At => {
                    let next = n.min((length - len).max(0.));
                    match target {
                        Video(i) => c.edit.overlays[i].at = next,
                        Graphic(i) => c.edit.graphics[i].at = next,
                        Audio(i) => c.edit.music[i].at = next,
                        _ => {}
                    }
                    c.time = next + (len * 0.5).min(0.45);
                }
                Length => {
                    if let Graphic(i) = target {
                        c.edit.graphics[i].duration = n.min((length - at).max(0.04));
                    }
                }
                _ => {
                    if let Some(fx) = target.fx_mut(&mut c.edit) {
                        field.set(fx, n, local)
                    }
                }
            }
        }
        if field == At {
            let updated = sort_video(&mut c.edit, item);
            self.inspector.selected = vec![updated];
        }
        self.inspector.editing = None;
        self.changed(cx);
    }
    fn property(&self, item: Target, field: Field, cx: &mut Context<Self>) -> Div {
        let c = self.chat();
        let ed = &c.edit;
        let Some((at, len)) = item.timing(ed) else {
            return div();
        };
        let Some(fx) = item.fx(ed) else { return div() };
        let value = field.number(fx, at, len, (c.time - at).clamp(0., len));
        let text = match (field, item) {
            (Text, Graphic(i)) => ed.graphics[i].text.clone(),
            (Color, Graphic(i)) => format!("#{:06X}", ed.graphics[i].color),
            _ => format!("{value:.2}"),
        };
        let (name, _, _, step) = field.spec();
        let active = self.inspector.editing == Some((field, item, c.media_revision));
        let id = field as usize;
        let mut line = row()
            .gap_1()
            .h(px(29.))
            .flex_shrink_0()
            .child(muted().flex_1().text_color(rgb(0x545752)).child(name));
        if active {
            return line
                .child(
                    div()
                        .w(px(119.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(self.accent_fill()))
                        .px_1()
                        .rounded_md()
                        .child(self.inspector.field.clone()),
                )
                .child(
                    button(("save-prop", id))
                        .size(px(24.))
                        .px_0()
                        .child(icon("check", 13., INK))
                        .on_click(cx.listener(|s, _, w, cx| s.submit_property(w, cx))),
                );
        }
        if step != 0. {
            line = line.child(
                button(("down-prop", id))
                    .size(px(24.))
                    .px_0()
                    .child("−")
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.adjust_property(field, value - step, cx)),
                    ),
            );
        }
        line = line.child(
            button(("edit-prop", id))
                .w(px(if step == 0. { 142. } else { 73. }))
                .h(px(25.))
                .rounded_md()
                .px_1()
                .bg(rgb(PAPER))
                .child(div().truncate().text_size(px(12.)).child(text.clone()))
                .on_click(cx.listener(move |s, _, w, cx| {
                    s.inspector.editing = Some((field, item, s.chat().media_revision));
                    s.inspector
                        .field
                        .update(cx, |input, cx| input.set_value(text.clone(), cx));
                    s.inspector.field.focus_handle(cx).focus(w, cx);
                    cx.notify();
                })),
        );
        if step != 0. {
            line = line.child(
                button(("up-prop", id))
                    .size(px(24.))
                    .px_0()
                    .child("+")
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.adjust_property(field, value + step, cx)),
                    ),
            );
        }
        line
    }
    fn choice(&self, label: &'static str, active: bool) -> Stateful<Div> {
        button(label)
            .h(px(25.))
            .px_1()
            .text_size(px(11.))
            .when(active, |v| {
                v.bg(rgb(self.accent_tint()))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .child(label)
    }
    pub fn inspector_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = self.chat();
        let edit = &c.edit;
        let selected = self.selected_layers();
        let title = |label: &'static str| bold().mt_2().mb_1().text_size(px(12.)).child(label);
        let mut content = col()
            .id("properties")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px_3()
            .pb_4()
            .text_size(px(13.))
            .child(title("Add at playhead"))
            .child(
                row()
                    .gap_1()
                    .child(
                        self.choice("+ Text", false)
                            .on_click(cx.listener(|s, _, _, cx| s.new_graphic(None, "Title", cx))),
                    )
                    .child(
                        self.choice("Shape", false)
                            .on_click(cx.listener(|s, _, _, cx| s.new_graphic(None, "", cx))),
                    )
                    .child(
                        self.choice("Image", false)
                            .on_click(cx.listener(|s, _, _, cx| s.pick_asset(false, cx))),
                    )
                    .child(
                        self.choice("Music", false)
                            .on_click(cx.listener(|s, _, _, cx| s.pick_asset(true, cx))),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .child(
                        self.choice("Video layer", self.inspector.video_picker)
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_layer_picker(cx))),
                    )
                    .child(
                        self.choice("Snap", self.inspector.snap)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.inspector.snap = !s.inspector.snap;
                                cx.notify()
                            })),
                    )
                    .child(muted().text_size(px(10.)).child("Alt bypasses")),
            )
            .when(self.inspector.video_picker, |v| {
                v.child(
                    col()
                        .id("inspector-media")
                        .max_h(px(160.))
                        .overflow_y_scroll()
                        .flex_shrink_0()
                        .child(
                            button("inspector-import")
                                .h(px(26.))
                                .justify_start()
                                .child(icon("folder-open", 14., INK))
                                .child("Import footage")
                                .on_click(cx.listener(|s, _, _, cx| s.browse(cx))),
                        )
                        .children(self.catalog().iter().enumerate().map(|(index, clip)| {
                            button(("video-layer", index))
                                .h(px(28.))
                                .justify_start()
                                .child(icon("layers", 14., MUTED))
                                .child(div().truncate().flex_1().child(clip.name()))
                                .child(muted().child(stamp(clip.duration)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let count = s.chat().edit.overlays.len();
                                    let pos = s
                                        .chat()
                                        .edit
                                        .overlays
                                        .partition_point(|o| o.at < s.chat().time);
                                    s.overlay_clip(index, cx);
                                    if s.chat().edit.overlays.len() > count {
                                        s.inspector.selected = vec![Video(pos)];
                                        s.inspector.video_picker = false;
                                        s.inspector.transform = true;
                                    }
                                }))
                        })),
                )
            })
            .child(div().h(px(1.)).bg(rgb(LINE)).my_2());
        if let Some(item) = self.active_layer()
            && let Some(fx) = item.fx(edit)
            && let Some((at, len)) = item.timing(edit)
        {
            let label = if selected.len() > 1 {
                format!("{} clips selected", selected.len())
            } else {
                item.label(edit)
            };
            content =
                content
                    .child(
                        row()
                            .flex_shrink_0()
                            .child(bold().flex_1().min_w_0().truncate().child(label))
                            .child(hint_tool("rotate-ccw", "Reset adjustments").on_click(
                                cx.listener(|s, _, _, cx| {
                                    let targets = s.selected_layers();
                                    s.checkpoint();
                                    for target in targets {
                                        if let Some(fx) = target.fx_mut(&mut s.current().edit) {
                                            *fx = if matches!(target, Video(_)) {
                                                Fx::pip()
                                            } else {
                                                Fx::default()
                                            };
                                        }
                                    }
                                    s.changed(cx)
                                }),
                            ))
                            .child(
                                hint_tool("trash-2", "Delete selected layers")
                                    .on_click(cx.listener(|s, _, _, cx| s.delete_layers(cx))),
                            ),
                    )
                    .child(muted().child(format!(
                        "{}   ·   {} – {}",
                        item.tag(),
                        stamp(at),
                        stamp(at + len)
                    )));
            if !matches!(item, Main(_)) {
                content = content.child(self.property(item, At, cx));
            }
            if let Graphic(i) = item {
                let g = &edit.graphics[i];
                content = content.child(self.property(item, Length, cx));
                if g.image.is_none() {
                    content = content
                        .child(self.property(item, Text, cx))
                        .child(self.property(item, Color, cx));
                    if !g.text.is_empty() {
                        content = content.child(
                            row().gap_1().children(
                                ["Segoe UI", "Georgia", "Consolas"]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(n, label)| {
                                        self.choice(label, g.font == n).on_click(cx.listener(
                                            move |s, _, _, cx| {
                                                s.checkpoint();
                                                s.current().edit.graphics[i].font = n;
                                                s.changed(cx)
                                            },
                                        ))
                                    }),
                            ),
                        );
                    }
                }
                content = content
                    .child(title("Entrance"))
                    .child(row().gap_1().children(
                        ["none", "fade", "slide", "bounce"].into_iter().map(|a| {
                            self.choice(a, g.animation == a).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    s.checkpoint();
                                    s.current().edit.graphics[i].animation = a.into();
                                    s.changed(cx)
                                },
                            ))
                        }),
                    ));
            }
            if item.visual() {
                content = content
                    .child(
                        row()
                            .mt_2()
                            .justify_between()
                            .child(bold().child("Transform"))
                            .child(self.choice("On canvas", self.inspector.transform).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    s.inspector.transform = !s.inspector.transform;
                                    s.inspector.selected = vec![item];
                                    if s.inspector.transform
                                        && (s.chat().time < at || s.chat().time >= at + len)
                                    {
                                        s.seek(at + (len / 2.).min(0.4), cx);
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .children(
                        [X, Y, Scale, Rotation, Opacity]
                            .into_iter()
                            .map(|field| self.property(item, field, cx)),
                    )
                    .child(
                        row()
                            .gap_1()
                            .child(muted().flex_1().child("Mask"))
                            .children(
                                [("Off", ""), ("Round", "rounded"), ("Circle", "circle")]
                                    .into_iter()
                                    .map(|(label, mask)| {
                                        self.choice(label, fx.mask == mask).on_click(cx.listener(
                                            move |s, _, _, cx| {
                                                let targets = s.selected_layers();
                                                s.checkpoint();
                                                for target in targets {
                                                    if let Some(fx) =
                                                        target.fx_mut(&mut s.current().edit)
                                                    {
                                                        fx.mask = mask.into();
                                                    }
                                                }
                                                s.changed(cx)
                                            },
                                        ))
                                    }),
                            ),
                    )
                    .child(title("Zoom at playhead"))
                    .child(self.property(item, Zoom, cx))
                    .children(fx.keyframes.iter().enumerate().map(|(index, k)| {
                        let time = at + k.at;
                        row()
                            .flex_shrink_0()
                            .child(
                                button(("key-seek", index))
                                    .h(px(25.))
                                    .text_size(px(12.))
                                    .child(format!("◇  {}    {:.0}%", stamp(time), k.zoom * 100.))
                                    .on_click(cx.listener(move |s, _, _, cx| s.seek(time, cx))),
                            )
                            .child(div().flex_1())
                            .child(
                                button(("key-remove", index))
                                    .size(px(22.))
                                    .px_0()
                                    .child(icon("x", 12., MUTED))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.checkpoint();
                                        if let Some(fx) = item.fx_mut(&mut s.current().edit) {
                                            fx.keyframes.remove(index);
                                        }
                                        s.changed(cx);
                                    })),
                            )
                    }));
            }
            content = content.child(title("Playback"));
            if !matches!(item, Graphic(_)) {
                content = content
                    .child(self.property(item, Volume, cx))
                    .child(self.property(item, Speed, cx));
            }
            content = content
                .child(self.property(item, FadeIn, cx))
                .child(self.property(item, FadeOut, cx));
            if item.visual() {
                content = content.child(title("Color")).children(
                    [Brightness, Contrast, Saturation]
                        .into_iter()
                        .map(|f| self.property(item, f, cx)),
                );
            }
        } else {
            content=content.child(muted().whitespace_normal().child("Select a layer in the timeline to edit it. Import a clip for primary video controls."));
        }
        let panel = col()
            .h_full()
            .w(px(260.))
            .flex_shrink_0()
            .border_l_1()
            .border_color(rgb(LINE))
            .bg(rgb(WHITE))
            .child(
                row()
                    .h(px(53.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .px_3()
                    .gap_2()
                    .child(icon("sliders-horizontal", 15., INK))
                    .child(bold().child("Inspector"))
                    .child(div().flex_1())
                    .child(
                        button("inspector-done")
                            .h(px(27.))
                            .bg(rgb(PAPER))
                            .text_size(px(12.))
                            .child("Done")
                            .on_click(cx.listener(|s, _, w, cx| s.toggle_inspector(w, cx))),
                    ),
            )
            .child(content);
        if self.motion() && !cx.reduce_motion() {
            panel
                .with_animation(
                    "inspector-in",
                    Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                    |v, t| v.relative().left(px(15. * (1. - t))).opacity(t),
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
    pub fn transform_box(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Option<Div> {
        if !self.editing_timeline() || !self.inspector.transform {
            return None;
        }
        let c = self.chat();
        let item = self.active_layer()?;
        let fx = item.fx(&c.edit)?;
        let (at, len) = item.timing(&c.edit)?;
        if !item.visual() || c.time < at || c.time >= at + len {
            return None;
        }
        let (x, y, scale) = self
            .inspector
            .drag
            .filter(|d| d.item == item)
            .map_or((fx.x, fx.y, fx.scale), |d| (d.x, d.y, d.scale));
        let zoom = (scale * fx.zoom(c.time - at)) as f32;
        let color = self.accent_fill();
        let w = (width * zoom).max(18.);
        let h = (height * zoom).max(18.);
        let x = width * x as f32 - w * 0.5;
        let y = height * y as f32 - h * 0.5;
        let guide = div().absolute().size_full().when(
            self.inspector.drag.is_some() && self.inspector.snap,
            |v| {
                v.child(
                    div()
                        .absolute()
                        .left(relative(0.5))
                        .h_full()
                        .w(px(1.))
                        .bg(rgba(0xffffff99)),
                )
                .child(
                    div()
                        .absolute()
                        .top(relative(0.5))
                        .w_full()
                        .h(px(1.))
                        .bg(rgba(0xffffff99)),
                )
            },
        );
        Some(
            guide.child(
                div()
                    .id("pan-layer")
                    .absolute()
                    .top(px(y))
                    .left(px(x))
                    .w(px(w))
                    .h(px(h))
                    .border_2()
                    .border_color(rgb(color))
                    .cursor_move()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e, w, cx| {
                            s.start_gesture(item, Handle::Pan, e, w, cx, width, height)
                        }),
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                    .child(
                        div()
                            .id("scale-layer")
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .size(px(14.))
                            .bg(rgb(WHITE))
                            .border_2()
                            .border_color(rgb(color))
                            .cursor(CursorStyle::ResizeLeftRight)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, e, w, cx| {
                                    s.start_gesture(item, Handle::Resize, e, w, cx, width, height)
                                }),
                            ),
                    ),
            ),
        )
    }
    fn layer_block(
        &self,
        item: Target,
        at: f64,
        len: f64,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let duration = self.length.max(0.001);
        let selection = &self.inspector.selected;
        let selected =
            selection.contains(&item) || selection.is_empty() && self.active_layer() == Some(item);
        let color = match item {
            Main(_) => 0xdbe6f3,
            Video(_) => 0xe4e0f6,
            Graphic(_) => 0xf8e9cf,
            Audio(_) => 0xd9eee0,
        };
        let d = self
            .inspector
            .drag
            .filter(|d| d.item == item && d.moved && d.insert.is_none());
        let (at, len) = d.map_or((at, len), |d| (d.at, d.duration));
        let pixels = (width as f64 * len / duration) as f32;
        let label = item.label(&self.chat().edit);
        let tip = format!(
            "{} · {} – {}\nDrag edges to trim. Ctrl/Shift selects clips. Alt skips snapping.",
            label,
            stamp(at),
            stamp(at + len)
        );
        let edge = |handle, cx: &mut Context<Self>| {
            row()
                .id(if handle == Handle::Start { "in" } else { "out" })
                .w(px(8.))
                .h_full()
                .justify_center()
                .flex_shrink_0()
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(|v| v.bg(rgba(0x1518151a)))
                .child(
                    div()
                        .w(px(2.))
                        .h(px(12.))
                        .rounded_full()
                        .bg(rgba(0x20232078)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e, w, cx| {
                        s.start_gesture(item, handle, e, w, cx, width, 1.)
                    }),
                )
        };
        row()
            .id((item.tag(), item.index()))
            .absolute()
            .top_0()
            .left(relative((at / duration) as f32))
            .w(relative((len / duration) as f32))
            .min_w(px(3.))
            .h_full()
            .rounded_sm()
            .border_1()
            .border_color(rgb(if selected { self.accent_fill() } else { WHITE }))
            .bg(rgb(color))
            .overflow_hidden()
            .cursor_move()
            .when(selected, |v| v.border_2())
            .when(pixels > 23., |v| v.child(edge(Handle::Start, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .child(format!("{}   {label}    {:.2}s", item.tag(), len)),
            )
            .when(pixels > 23., |v| v.child(edge(Handle::End, cx)))
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e, w, cx| {
                    s.start_gesture(item, Handle::Move, e, w, cx, width, 1.)
                }),
            )
    }
    pub fn layer_lanes(&self, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.chat();
        let edit = &c.edit;
        let playhead = || {
            div()
                .absolute()
                .top_0()
                .left(relative((c.time / self.length.max(0.001)) as f32))
                .h_full()
                .w(px(1.))
                .bg(rgba(0x20211eaa))
        };
        let lane = || {
            div()
                .relative()
                .w_full()
                .h(px(27.))
                .flex_shrink_0()
                .overflow_hidden()
                .bg(rgb(0xf0f1f3))
                .rounded_sm()
        };
        let mut tracks = col()
            .id("layer-lanes")
            .gap(px(2.))
            .max_h(px(116.))
            .overflow_y_scroll()
            .w_full();
        let mut at = 0.;
        if !edit.parts.is_empty() {
            tracks = tracks.child(
                lane()
                    .children(edit.parts.iter().enumerate().map(|(i, p)| {
                        let start = at;
                        at += p.duration();
                        self.layer_block(Main(i), start, p.duration(), width, cx)
                    }))
                    .child(playhead())
                    .when_some(
                        self.inspector.drag.filter(|d| d.insert.is_some()),
                        |v, d| {
                            v.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(relative((d.at / self.length.max(0.001)) as f32))
                                    .w(px(3.))
                                    .h_full()
                                    .bg(rgb(INK)),
                            )
                        },
                    ),
            );
        }
        for t in (0..edit.graphics.len())
            .map(Graphic)
            .chain((0..edit.overlays.len()).map(Video))
            .chain((0..edit.music.len()).map(Audio))
        {
            if let Some((at, len)) = t.timing(edit) {
                tracks = tracks.child(
                    lane()
                        .child(self.layer_block(t, at, len, width, cx))
                        .child(playhead()),
                );
            }
        }
        tracks
    }
}
#[cfg(test)]
mod tests {
    use super::{Fx, Speed, Zoom, move_indices, near};
    #[test]
    fn group_reorder_preserves_relative_order() {
        assert_eq!(move_indices(6, &[3, 1], 5), [0, 2, 4, 1, 3, 5]);
        assert_eq!(move_indices(4, &[2, 3], 0), [2, 3, 0, 1]);
    }
    #[test]
    fn snapping_chooses_closest_only_in_threshold() {
        assert_eq!(near(0.49, [0.4, 0.5], 0.02), 0.5);
        assert_eq!(near(0.43, [0.4, 0.5], 0.02), 0.43);
    }
    #[test]
    fn property_units_and_keyframe_replacement() {
        let mut fx = Fx::default();
        Zoom.set(&mut fx, 150., 1.);
        Zoom.set(&mut fx, 200., 1.005);
        assert_eq!(fx.keyframes.len(), 1);
        Speed.set(&mut fx, 2., 0.);
        assert_eq!(fx.keyframes[0].at, 0.5025);
        assert_eq!(fx.zoom(1.), 2.);
    }
}
