//! Plans build an isolated timeline. The workspace only changes on explicit approval.
use super::*;
use crate::{
    agent::Step,
    analysis::Report,
    editor::{Edit, Version},
    engine::Segment,
    library::Clip,
    transcript::Cue,
    ui::*,
};
use std::{collections::HashMap, sync::Arc};
type Reports = HashMap<PathBuf, Arc<Report>>;

#[derive(Clone, Serialize, Deserialize)]
pub struct Plan {
    pub project: u64,
    pub revision: u64,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub assets: Vec<(usize, PathBuf)>,
    pub sources: Vec<(usize, PathBuf)>,
    pub applied: bool,
    pub transcript: bool,
}
impl Plan {
    pub fn bind_files(mut self, files: &[PathBuf]) -> Self {
        for step in &self.steps {
            if let Step::Layer(x) = step
                && x.asset()
                && let Some(p) = x.index.checked_sub(1).and_then(|i| files.get(i))
            {
                self.assets.push((x.index, p.clone()));
            }
        }
        self
    }
    pub fn new(project: u64, revision: u64, steps: Vec<Step>, catalog: &[PathBuf]) -> Self {
        let sources = steps
            .iter()
            .filter_map(|s| match s {
                Step::Use(i) | Step::Append(i) => {
                    Some((*i, catalog.get(i.checked_sub(1)?)?.clone()))
                }
                Step::Layer(x) if x.kind == "overlay" => {
                    Some((x.index, catalog.get(x.index.checked_sub(1)?)?.clone()))
                }
                _ => None,
            })
            .collect();
        Self {
            project,
            revision,
            steps,
            sources,
            assets: vec![],
            applied: false,
            transcript: false,
        }
    }
}
pub struct Review {
    pub temp: Chat,
    plan: Plan,
    chosen: Vec<bool>,
    errors: Vec<Option<String>>,
    after: Version,
    before: bool,
    original: f64,
    duration: f64,
    source: Option<usize>,
}
impl Review {
    fn ready(&self) -> bool {
        self.chosen.contains(&true) && self.errors.iter().all(Option::is_none)
    }
}
pub fn label(step: &Step) -> String {
    match step {
        Step::Layer(x) => x.label(),
        Step::Keep(a, b) => format!("Keep {} – {}", stamp(*a), stamp(*b)),
        Step::Remove(a, b) => format!("Remove {} – {}", stamp(*a), stamp(*b)),
        Step::Split(t) => format!("Split at {}", stamp(*t)),
        Step::Seek(t) => format!("Jump to {}", stamp(*t)),
        Step::Title(s) => format!("Opening title · {s}"),
        Step::Note(a, b, text) => format!("Note {} – {} · {text}", stamp(*a), stamp(*b)),
        Step::Use(i) => format!("Start over with clip @{i}"),
        Step::Append(i) => format!("Append clip @{i}"),
        Step::Captions => "Generate captions".into(),
        Step::RemoveSilence => "Remove pauses".into(),
        Step::Style(i) => format!(
            "Color · {}",
            ["Natural", "Warm", "Cool", "Film"]
                .get(*i)
                .unwrap_or(&"Unknown")
        ),
    }
}
fn ranges(parts: &[Segment], reports: &Reports, mut collect: impl FnMut(&Report, &Segment, f64)) {
    let mut at = 0.;
    for part in parts {
        if let Some(r) = reports.get(&part.path) {
            collect(r, part, at)
        }
        at += part.duration();
    }
}
pub fn speech(parts: &[Segment], reports: &Reports) -> Vec<Cue> {
    let mut cues = vec![];
    ranges(parts, reports, |r, p, at| {
        for cue in &r.speech {
            let a = cue.start.max(p.start);
            let b = cue.end.min(p.end);
            if b - a > 0.01 {
                cues.push(Cue {
                    start: at + (a - p.start) / p.fx.speed,
                    end: at + (b - p.start) / p.fx.speed,
                    text: cue.text.clone(),
                })
            }
        }
    });
    cues
}
fn without_silence(parts: &[Segment], reports: &Reports) -> Vec<(f64, f64)> {
    let mut out = vec![];
    let mut last = 0.;
    ranges(parts, reports, |r, p, at| {
        for &(a, b) in &r.silences {
            let a = at + (a.max(p.start) - p.start) / p.fx.speed;
            let b = at + (b.min(p.end) - p.start) / p.fx.speed;
            if b - a < 0.12 {
                continue;
            }
            if a - last >= 0.04 {
                out.push((last, a))
            }
            last = last.max(b)
        }
    });
    let d = media::duration(parts);
    if d - last >= 0.04 {
        out.push((last, d))
    }
    out
}
fn transcript_cut(edit: &Edit, a: f64, b: f64, d: f64) -> Edit {
    let mut out = edit.ranged(&edit.parts, &[(0., a), (b, d)]);
    out.cues.clear();
    for cue in &edit.cues {
        // Keep the midpoint of a word if the word is outside the deleted span.
        // The recognizer provides phrase boundaries, so partial timing is estimated.
        let shift = |x: f64| {
            if x <= a {
                x
            } else if x >= b {
                x - b + a
            } else {
                a
            }
        };
        let (start, end) = (shift(cue.start), shift(cue.end));
        if end - start < 0.001 {
            continue;
        }
        let text = if cue.start < b && cue.end > a {
            let n = cue.text.split_whitespace().count().max(1) as f64;
            cue.text
                .split_whitespace()
                .enumerate()
                .filter_map(|(i, w)| {
                    let mid = cue.start + (cue.end - cue.start) * (i as f64 + 0.5) / n;
                    (mid < a || mid >= b).then_some(w)
                })
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            cue.text.clone()
        };
        if !text.trim().is_empty() {
            out.cues.push(Cue { start, end, text })
        }
    }
    out
}
fn prepare(base: &Chat, d: f64) -> Chat {
    let mut c = Chat {
        id: base.id,
        name: base.name.clone(),
        project: base.project,
        selection: base.selection.clone(),
        effort: base.effort.clone(),
        ..Default::default()
    };
    c.restore(base.snapshot(String::new()));
    if c.edit.parts.is_empty()
        && let Some(path) = &c.path
        && d > 0.
    {
        c.edit.parts.push(Segment {
            fx: Default::default(),
            path: path.clone(),
            start: 0.,
            end: d,
        });
    }
    c
}
fn execute(
    c: &mut Chat,
    plan: &Plan,
    step: &Step,
    catalog: &[Clip],
    reports: &Reports,
) -> Result<(), String> {
    let d = if c.demo {
        18.
    } else {
        media::duration(&c.edit.parts)
    };
    let valid = |a: f64, b: f64| a >= 0. && b - a >= 0.015 && b <= d + 0.0001;
    if !matches!(step, Step::Use(_) | Step::Append(_)) && d <= 0. {
        return Err("Choose a source clip first.".into());
    }
    match step {
        Step::Use(i) | Step::Append(i) => {
            let path = &plan
                .sources
                .iter()
                .find(|(key, _)| key == i)
                .ok_or("Unknown project clip.")?
                .1;
            let clip = catalog
                .iter()
                .find(|s| &s.path == path)
                .ok_or("This clip has left the project.")?;
            if !clip.duration.is_finite() || clip.duration <= 0. {
                return Err("Open the clip to read its duration.".into());
            }
            if matches!(step, Step::Use(_)) {
                c.edit = if c.path.is_none() {
                    Edit {
                        style: c.edit.style.clone(),
                        ..Default::default()
                    }
                } else {
                    Edit::default()
                };
                c.time = 0.
            } else if c.demo {
                return Err("Begin with a project video before appending.".into());
            }
            c.demo = false;
            c.trim = None;
            c.edit.parts.push(Segment {
                fx: Default::default(),
                path: path.clone(),
                start: 0.,
                end: clip.duration,
            });
        }
        Step::Seek(t) if *t >= 0. && *t <= d => c.time = *t,
        Step::Layer(x) => x.apply(c, d, plan, catalog)?,
        Step::Title(t) => c.edit.title = t.clone(),
        Step::Style(i) if *i <= 3 => {
            c.edit.style.look = *i;
            c.edit.style.name.clear()
        }
        Step::Note(a, b, text) if valid(*a, *b) => c.edit.notes.push(Cue {
            start: *a,
            end: *b,
            text: text.clone(),
        }),
        Step::Keep(a, b) if valid(*a, *b) => {
            if c.demo {
                c.trim = Some((*a, *b));
                c.time = *a
            } else {
                c.edit = c.edit.ranged(&c.edit.parts, &[(*a, *b)]);
                c.time = 0.;
                c.trim = None
            }
        }
        Step::Remove(a, b) if valid(*a, *b) && d - b + a >= 0.04 && !c.demo => {
            c.edit = if plan.transcript {
                transcript_cut(&c.edit, *a, *b, d)
            } else {
                c.edit.ranged(&c.edit.parts, &[(0., *a), (*b, d)])
            };
            c.time = (*a - 0.5).max(0.);
            c.trim = None
        }
        Step::Split(t) if *t > 0.03 && *t < d - 0.03 && !c.demo => {
            let split = c.edit.ranged(&c.edit.parts, &[(0., *t), (*t, d)]);
            if split.parts.len() == c.edit.parts.len() {
                return Err("Already a clip boundary.".into());
            }
            c.edit.parts = split.parts;
            c.time = *t;
            c.trim = None;
        }
        Step::RemoveSilence | Step::Captions => {
            if c.demo {
                return Err("Import a video with sound.".into());
            }
            if c.edit.parts.iter().any(|p| !reports.contains_key(&p.path)) {
                return Err("Analysis needed. Check Activity, then refresh.".into());
            }
            if matches!(step, Step::Captions) {
                let cues = speech(&c.edit.parts, reports);
                if cues.is_empty() {
                    return Err("No speech found. Check the clip’s analysis.".into());
                }
                c.edit.cues = cues
            } else {
                let cuts = without_silence(&c.edit.parts, reports);
                if cuts.is_empty() || cuts == vec![(0., d)] {
                    return Err("No pauses found to remove.".into());
                }
                c.edit = c.edit.ranged(&c.edit.parts, &cuts);
                c.time = 0.;
                c.trim = None
            }
        }
        Step::Remove(..) | Step::Split(..) if c.demo => {
            return Err("Import a project video to make this cut.".into());
        }
        _ => {
            return Err(
                "This range is outside the remaining video or would remove all of it.".into(),
            );
        }
    }
    if !c.demo {
        c.path = c.edit.parts.first().map(|p| p.path.clone())
    }
    Ok(())
}
fn build(
    base: &Chat,
    d: f64,
    plan: &Plan,
    chosen: &[bool],
    catalog: &[Clip],
    reports: &Reports,
) -> (Chat, Vec<Option<String>>) {
    let mut next = prepare(base, d);
    next.time = 0.;
    next.trim = None;
    let errors = plan
        .steps
        .iter()
        .zip(chosen)
        .map(|(step, on)| {
            if !on {
                return None;
            }
            execute(&mut next, plan, step, catalog, reports).err()
        })
        .collect();
    (next, errors)
}
impl Studio {
    pub fn review_ranges(&mut self, ranges: Vec<(f64, f64)>, cx: &mut Context<Self>) {
        if ranges.is_empty() {
            return;
        }
        let mut plan = Plan::new(
            self.data.projects[self.chat().project].id,
            self.chat().media_revision,
            ranges
                .into_iter()
                .map(|(a, b)| Step::Remove(a, b))
                .collect(),
            &[],
        );
        plan.transcript = true;
        self.begin_review(plan, None, cx)
    }
    pub fn review_message(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(plan) = self.chat().plans.get(&i).cloned() {
            self.begin_review(plan, Some(i), cx)
        }
    }
    fn begin_review(&mut self, plan: Plan, source: Option<usize>, cx: &mut Context<Self>) {
        if plan.assets.iter().any(|(_, path)| {
            !self.data.projects[self.chat().project]
                .files
                .iter()
                .any(|f| &f.path == path)
        }) {
            self.notice("An asset has left this project.", cx);
            return;
        }
        if plan.revision != self.chat().media_revision
            || plan.project != self.data.projects[self.chat().project].id
        {
            self.notice("This plan belongs to an earlier cut or project.", cx);
            return;
        }
        if self.chat().path.is_some() && self.length == 0. {
            self.notice("Wait for the preview to load.", cx);
            return;
        }
        self.editor.dialog = None;
        self.panel.picker = None;
        let chosen = vec![true; plan.steps.len()];
        let (temp, errors) = build(
            self.chat(),
            self.length,
            &plan,
            &chosen,
            self.catalog(),
            &self.desk.reports,
        );
        let after = temp.snapshot(String::new());
        self.review = Some(Review {
            duration: total(&temp),
            temp,
            chosen,
            errors,
            plan,
            source,
            original: self.length,
            after,
            before: false,
        });
        self.load(cx)
    }
    pub fn analysis_ready(&mut self, cx: &mut Context<Self>) {
        if self.clock.is_none()
            && self.review.as_ref().is_some_and(|r| {
                !r.before
                    && r.errors
                        .iter()
                        .flatten()
                        .any(|msg| msg.starts_with("Analysis needed"))
                    && r.temp
                        .edit
                        .parts
                        .iter()
                        .all(|p| self.desk.reports.contains_key(&p.path))
            })
        {
            self.refresh_review(None, cx)
        }
    }
    fn refresh_review(&mut self, toggle: Option<usize>, cx: &mut Context<Self>) {
        let Some(mut r) = self.review.take() else {
            return;
        };
        if let Some(i) = toggle {
            r.chosen[i] = !r.chosen[i]
        }
        let (temp, errors) = build(
            self.chat(),
            r.original,
            &r.plan,
            &r.chosen,
            self.catalog(),
            &self.desk.reports,
        );
        r.errors = errors;
        r.before = false;
        r.duration = total(&temp);
        r.after = temp.snapshot(String::new());
        r.temp = temp;
        self.review = Some(r);
        self.load(cx)
    }
    fn compare(&mut self, before: bool, cx: &mut Context<Self>) {
        let Some(r) = self.review.as_mut() else {
            return;
        };
        if r.before == before {
            return;
        }
        let t = r.temp.time;
        r.before = before;
        if before {
            r.temp = prepare(&self.data.chats[self.data.active], r.original);
            r.temp.trim = None
        } else {
            r.temp.restore(r.after.clone())
        }
        r.temp.time = t.min(total(&r.temp));
        self.load(cx)
    }
    pub fn end_review(&mut self, apply: bool, cx: &mut Context<Self>) {
        let Some(r) = self.review.take() else { return };
        if apply && r.ready() && r.plan.revision == self.chat().media_revision {
            self.checkpoint();
            let name = if r.plan.transcript {
                "Before transcript edit"
            } else {
                "Before agent edit"
            };
            let backup = self.chat().snapshot(name.into());
            self.current().versions.push(backup);
            self.current().restore(r.after);
            if !r.plan.transcript {
                self.current().baseline = Some(self.chat().edit.clone());
            }
            if let Some(i) = r.source
                && let Some(plan) = self.current().plans.get_mut(&i)
            {
                plan.applied = true
            }
            let descriptions = r
                .plan
                .steps
                .iter()
                .zip(r.chosen)
                .filter(|(_, on)| *on)
                .map(|(s, _)| label(s))
                .collect::<Vec<_>>();
            let p = self.chat().project;
            if !self.data.projects[p].private {
                let log = &mut self.data.projects[p].decisions;
                log.push(descriptions.join(" · ").chars().take(480).collect());
                if log.len() > 16 {
                    log.remove(0);
                }
            }
            self.changed(cx);
            self.notice(
                format!(
                    "Applied {} · Saved previous version",
                    counted(descriptions.len(), "edit")
                ),
                cx,
            )
        } else {
            self.load(cx)
        }
    }
}
fn total(c: &Chat) -> f64 {
    if c.demo {
        18.
    } else {
        media::duration(&c.edit.parts)
    }
}

impl Studio {
    pub fn review_view(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let r = self.review.as_ref().unwrap();
        let count = r.chosen.iter().filter(|&&on| on).count();
        let ok = r.ready() && self.error.is_empty() && self.length > 0. && !r.before;
        let details = col()
            .w(px(355.))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                col()
                    .p_5()
                    .gap_1()
                    .child(bold().text_size(px(19.)).child(if r.plan.transcript {
                        "Review transcript cuts"
                    } else {
                        "Review edits"
                    }))
                    .child(muted().child(format!(
                        "{} of {} selected  ·  {} → {}",
                        count,
                        r.plan.steps.len(),
                        stamp(r.original),
                        stamp(r.duration)
                    ))),
            )
            .child(
                col()
                    .id("review-choices")
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .px_3()
                    .gap_1()
                    .children(r.plan.steps.iter().enumerate().map(|(i, step)| {
                        let on = r.chosen[i];
                        let mut description = label(step);
                        if let Step::Use(index) | Step::Append(index) = step
                            && let Some((_, path)) =
                                r.plan.sources.iter().find(|(key, _)| key == index)
                        {
                            description.push_str(&format!(
                                " · {}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            ))
                        }
                        row()
                            .id(("choice", i))
                            .px_3()
                            .py_3()
                            .cursor_pointer()
                            .gap_3()
                            .flex_shrink_0()
                            .rounded_lg()
                            .bg(rgb(if on { 0xf1f2f3 } else { WHITE }))
                            .hover(|v| v.bg(rgb(SELECTED)))
                            .child(
                                row()
                                    .justify_center()
                                    .size(px(17.))
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(rgb(if on { INK } else { 0xbdc0c3 }))
                                    .bg(rgb(if on { INK } else { WHITE }))
                                    .when(on, |v| v.child(icon("check", 13., WHITE))),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().text_size(px(13.)).child(description))
                                    .when_some(r.errors[i].as_ref(), |v, e| {
                                        v.child(muted().text_color(rgb(0xb03a34)).child(e.clone()))
                                    }),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| s.refresh_review(Some(i), cx)))
                    })),
            )
            .child(
                col()
                    .p_4()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .flex_shrink_0()
                    .child(muted().child(if r.before {
                        "Switch to After to approve."
                    } else if r.plan.transcript {
                        "Partial phrases use estimated word timing."
                    } else {
                        "Edits run in order. A version is saved before applying."
                    }))
                    .child(
                        row()
                            .gap_2()
                            .child(
                                button("reject")
                                    .px_3()
                                    .child("Cancel")
                                    .on_click(cx.listener(|s, _, _, cx| s.end_review(false, cx))),
                            )
                            .child(
                                hint_tool("refresh-cw", "Recheck analysis").on_click(
                                    cx.listener(|s, _, _, cx| s.refresh_review(None, cx)),
                                ),
                            )
                            .child(
                                self.primary("approve")
                                    .flex_1()
                                    .child("Apply selected")
                                    .when(!ok, |v| v.opacity(0.42))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if ok {
                                            s.end_review(true, cx)
                                        }
                                    })),
                            ),
                    ),
            );
        let aspect = if self.resolution.1 > 0 {
            self.resolution.0 as f32 / self.resolution.1 as f32
        } else {
            16. / 9.
        };
        let video = (width - 415.)
            .min((height - 245.).max(140.) * aspect)
            .max(60.);
        let bar = (width - 430.).min(620.);
        let mut modes = row().p_1().gap_1().bg(rgb(0xedeef0)).rounded_lg();
        for before in [true, false] {
            let name = if before { "Before" } else { "After" };
            modes = modes.child(
                button(name)
                    .px_5()
                    .h(px(29.))
                    .text_size(px(13.))
                    .child(name)
                    .when(r.before == before, |v| {
                        v.bg(rgb(WHITE))
                            .shadow_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.compare(before, cx))),
            )
        }
        let pos = (r.temp.time / self.length.max(0.01)).clamp(0., 1.) as f32;
        let handle = self.track.clone();
        let display = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_center()
            .items_center()
            .bg(rgb(PAPER))
            .gap_4()
            .child(modes)
            .when_else(
                r.temp.demo || r.temp.path.is_some(),
                |v| v.child(self.screen(video, video / aspect, cx)),
                |v| v.child(muted().py_8().child("Empty timeline")),
            )
            .when(!self.error.is_empty(), |v| {
                v.child(muted().child(self.error.clone()))
            })
            .child(
                row()
                    .gap_3()
                    .w(px(bar))
                    .child(
                        tool(if self.clock.is_some() {
                            "pause"
                        } else {
                            "play"
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.toggle(cx))),
                    )
                    .child(muted().child(stamp(r.temp.time)))
                    .child(
                        row()
                            .id("review-scrub")
                            .relative()
                            .flex_1()
                            .h(px(24.))
                            .cursor_pointer()
                            .child(
                                canvas(move |bounds, _, _| handle.set(bounds), |_, _, _, _| {})
                                    .absolute()
                                    .inset_0(),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(rgb(SELECTED))
                                    .child(
                                        div().rounded_full().h_full().w(relative(pos)).bg(rgb(INK)),
                                    ),
                            )
                            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                let b = s.track.get();
                                if b.size.width <= px(0.) {
                                    return;
                                }
                                let t =
                                    ((e.position().x - b.origin.x) / b.size.width).clamp(0., 1.);
                                s.seek(s.length * t as f64, cx)
                            })),
                    )
                    .child(muted().child(stamp(self.length))),
            );
        row()
            .w_full()
            .min_h_0()
            .flex_1()
            .child(details)
            .child(display)
    }
}
#[cfg(test)]
mod tests {
    use super::{Chat, Cue, Plan, Report, Reports, Step, build, prepare, transcript_cut};
    use std::sync::Arc;
    #[test]
    fn german_multistep_prompt_rebuilds_after_deselecting_middle_step() {
        let prompt =
            "Behalte die ersten 4 Sekunden, teile bei 2 und setze den Titel „Morgenlicht“.";
        let reply = crate::agent::run(
            &crate::Config::default(),
            &[(true, prompt.to_owned())],
            Some(("flower", 5., 0.)),
            vec![],
            "",
            Default::default(),
            |_| {},
        )
        .unwrap();
        assert_eq!(reply.steps.len(), 3);
        let base = Chat {
            path: Some("flower.mp4".into()),
            ..Chat::default()
        };
        let plan = Plan::new(1, 0, reply.steps, &[]);
        for split in [true, false] {
            let (c, errors) = build(&base, 5., &plan, &[true, split, true], &[], &Reports::new());
            assert!(errors.iter().all(Option::is_none));
            assert_eq!(super::total(&c), 4.);
            assert_eq!(c.edit.parts.len(), if split { 2 } else { 1 });
            assert_eq!(c.edit.title, "Morgenlicht");
        }
    }
    #[test]
    fn preview_is_isolated_and_individual_steps_are_optional() {
        let original = Chat {
            path: Some("a".into()),
            ..Chat::default()
        };
        let plan = Plan::new(
            1,
            0,
            vec![
                Step::Keep(2., 9.),
                Step::Remove(1., 2.),
                Step::Title("Hello".into()),
            ],
            &[],
        );
        let (edited, errors) = build(
            &original,
            10.,
            &plan,
            &[true, true, false],
            &[],
            &Reports::new(),
        );
        assert!(errors.iter().all(Option::is_none));
        assert_eq!(super::total(&edited), 6.);
        assert!(edited.edit.title.is_empty() && original.edit.parts.is_empty());
        assert_eq!(edited.edit.parts[1].start, 4.);
        let (edited, _) = build(
            &original,
            10.,
            &plan,
            &[false, true, true],
            &[],
            &Reports::new(),
        );
        assert_eq!(super::total(&edited), 9.);
        assert_eq!(edited.edit.title, "Hello");
    }
    #[test]
    fn transcript_edits_cut_words_and_shift_captions() {
        let mut c = prepare(
            &Chat {
                path: Some("a".into()),
                ..Chat::default()
            },
            5.,
        );
        c.edit.cues.push(Cue {
            start: 0.,
            end: 4.,
            text: "hello really great world".into(),
        });
        let edit = transcript_cut(&c.edit, 1., 3., 5.);
        assert_eq!(edit.cues[0].text, "hello world");
        assert_eq!(edit.cues[0].end, 2.);
        assert_eq!(edit.parts[1].start, 3.);
    }
    #[test]
    fn pauses_and_captions_share_the_edited_clock() {
        let base = Chat {
            path: Some("a".into()),
            ..Chat::default()
        };
        let plan = Plan::new(1, 0, vec![Step::RemoveSilence, Step::Captions], &[]);
        let mut reports = Reports::new();
        reports.insert(
            "a".into(),
            Arc::new(Report {
                silences: vec![(1., 4.)],
                speech: vec![Cue {
                    start: 5.,
                    end: 6.,
                    text: "Test".into(),
                }],
                ..Report::default()
            }),
        );
        let (c, errors) = build(&base, 8., &plan, &[true, true], &[], &reports);
        assert_eq!(super::total(&c), 5.);
        assert!(errors.iter().all(Option::is_none));
        assert_eq!(c.edit.cues[0].start, 2.);
    }
}
