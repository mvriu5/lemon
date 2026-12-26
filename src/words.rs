//! Source text is never edited in place here. Deletions become reviewable
//! timeline ranges, so rejecting the proposal leaves both media and cues intact.
use super::*;
use crate::{editor::Dialog, transcript::Cue, ui::*};
use std::ops::Range;

type Ranges = Vec<(f64, f64)>;

fn token(s: &str) -> String {
    let word = s.trim_matches(|c: char| !c.is_alphanumeric());
    if word.is_empty() {
        s.to_owned()
    } else {
        word.to_lowercase()
    }
}

// Windows speech and SRT/VTT provide phrase timestamps. Keep the same equal
// spacing as the review renderer, including standalone punctuation tokens.
fn removed_words(cue: &Cue, edit: &str) -> Result<Ranges, &'static str> {
    let count = cue.text.split_whitespace().count();
    if count == 0 || cue.end <= cue.start {
        return Err("This line has no timed words.");
    }
    let at = |n: usize| {
        if n == count {
            cue.end
        } else {
            cue.start + (cue.end - cue.start) * n as f64 / count as f64
        }
    };
    let mut kept = edit.split_whitespace().map(token).peekable();
    let mut cuts = vec![];
    let mut start = None;
    for (index, word) in cue.text.split_whitespace().enumerate() {
        if kept.next_if(|next| *next == token(word)).is_some() {
            if let Some(a) = start.take() {
                cuts.push((a, at(index)))
            }
        } else if start.is_none() {
            start = Some(at(index))
        }
    }
    if kept.next().is_some() {
        return Err("Only remove words here. Use Captions to correct the wording.");
    }
    if let Some(a) = start {
        cuts.push((a, cue.end))
    }
    if cuts.is_empty() {
        return Err("Delete the words you want to cut first.");
    }
    Ok(cuts)
}

// Operations run from end to start. Coalesce intersecting selections, or a
// second cut could remove unrelated material from an already shorter edit.
fn ordered(mut spans: Ranges, duration: f64) -> Result<Ranges, &'static str> {
    if duration <= 0. || !duration.is_finite() {
        return Err("Wait for the video to finish loading.");
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Ranges = vec![];
    for (a, b) in spans {
        if !a.is_finite() || !b.is_finite() || a < 0. || b <= a || b > duration + 0.001 {
            return Err("These timestamps no longer match the video. Reopen the transcript.");
        }
        let b = b.min(duration);
        if let Some(last) = merged.last_mut()
            && a <= last.1 + 0.001
        {
            last.1 = last.1.max(b)
        } else {
            merged.push((a, b))
        }
    }
    if merged.is_empty() {
        return Err("Select one or more lines.");
    }
    if merged.iter().any(|(a, b)| b - a < 0.04) {
        return Err("The cut is shorter than a frame. Include another word.");
    }
    if duration - merged.iter().map(|(a, b)| b - a).sum::<f64>() < 0.04 {
        return Err("Leave at least one segment on the timeline.");
    }
    merged.reverse();
    Ok(merged)
}

impl Studio {
    pub fn open_transcript(&mut self, cx: &mut Context<Self>) {
        self.desk.transcript_selection.clear();
        self.show(Dialog::Transcript, cx);
        self.focus_transcript_panel(cx);
    }

    fn focus_transcript_panel(&self, cx: &mut Context<Self>) {
        let root = cx.entity_id();
        let focus = self.panel.focus.clone();
        cx.defer(move |cx| {
            cx.with_window(root, |window, cx| focus.focus(window, cx));
        });
    }

    fn use_indexed_speech(&mut self, cx: &mut Context<Self>) {
        if !self.chat().edit.cues.is_empty() {
            return;
        }
        let cues = crate::review::speech(&self.parts(), &self.desk.reports);
        if cues.is_empty() {
            self.notice("No transcript for this timeline yet.", cx);
            return;
        }
        self.checkpoint();
        self.current().edit.cues = cues;
        self.save();
        self.open_transcript(cx);
    }

    fn transcript_sources(&self, cx: &mut Context<Self>) -> Div {
        let active = self.editor.recognition.is_some();
        let parts = self.parts();
        let pending = parts.iter().any(|p| self.desk.pending(&p.path, false));
        // Avoid presenting the transcript of a partially indexed montage as
        // complete, and avoid cloning cues just to count them while loading.
        let count = if active || pending {
            0
        } else {
            crate::review::speech(&parts, &self.desk.reports).len()
        };
        let info = if active {
            "Transcribing video locally…"
        } else if pending {
            "Analyzing project audio…"
        } else if count > 0 {
            "A transcript is available in this project's library."
        } else {
            "Transcribe speech locally or import timed captions to edit this cut."
        };
        let mut actions = row().justify_center().gap_2().mt_2();
        if active {
            actions = actions.child(
                button("stop-words")
                    .child(icon("circle-stop", 15., INK))
                    .child("Stop transcription")
                    .on_click(cx.listener(|s, _, _, cx| s.recognize(cx))),
            );
        } else {
            if count > 0 {
                actions = actions.child(
                    self.primary("use-words")
                        .px_3()
                        .child(format!(
                            "Use {count} transcript {}",
                            if count == 1 { "line" } else { "lines" }
                        ))
                        .on_click(cx.listener(|s, _, _, cx| s.use_indexed_speech(cx))),
                );
            } else if !pending {
                actions = actions.child(
                    self.primary("transcribe-words")
                        .px_3()
                        .child(icon("audio-lines", 15., self.accent_text()))
                        .child("Transcribe locally")
                        .on_click(cx.listener(|s, _, _, cx| s.recognize(cx))),
                );
            }
            actions = actions.child(
                button("import-words")
                    .px_3()
                    .child(icon("folder-open", 15., MUTED))
                    .child("Import SRT or VTT")
                    .on_click(cx.listener(|s, _, _, cx| s.import_subtitles(cx))),
            );
        }
        col()
            .items_center()
            .py_6()
            .gap_2()
            .child(icon("letter-text", 28., MUTED))
            .child(bold().child("Edit your video using text"))
            .child(muted().child(info))
            .child(actions)
    }

    fn open_phrase(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(cue) = self.chat().edit.cues.get(i) else {
            return;
        };
        let text = cue.text.clone();
        self.desk.field.update(cx, |v, cx| v.set_value(text, cx));
        self.desk.field.focus_handle(cx).focus(w, cx);
        self.show(Dialog::Rewrite(i), cx);
    }

    fn transcript_row(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some(cue) = self.chat().edit.cues.get(i) else {
            return div();
        };
        let selected = self.desk.transcript_selection.binary_search(&i).is_ok();
        let at = cue.start;
        let active = cue.start <= self.chat().time && self.chat().time < cue.end;
        div().h(px(56.)).child(
            row()
                .id(("phrase", i))
                .h(px(54.))
                .w_full()
                .rounded_lg()
                .when_else(
                    selected,
                    |el| el.bg(rgb(SELECTED)),
                    |el| el.hover(|v| v.bg(rgb(PAPER))),
                )
                .child(
                    button(("select-phrase", i))
                        .w(px(34.))
                        .px_0()
                        .child(
                            row()
                                .size(px(16.))
                                .border_1()
                                .border_color(rgb(if selected { INK } else { 0xbac0c4 }))
                                .rounded_sm()
                                .justify_center()
                                .when(selected, |v| {
                                    v.bg(rgb(INK)).child(icon("check", 12., WHITE))
                                }),
                        )
                        .tooltip(|_, cx| cx.new(|_| Tip("Select the entire line".into())).into())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let chosen = &mut s.desk.transcript_selection;
                            match chosen.binary_search(&i) {
                                Ok(pos) => {
                                    chosen.remove(pos);
                                }
                                Err(pos) => chosen.insert(pos, i),
                            }
                            cx.notify()
                        })),
                )
                .child(
                    button(("jump-phrase", i))
                        .min_w(px(68.))
                        .text_size(px(12.))
                        .text_color(rgb(if active { INK } else { MUTED }))
                        .when(active, |v| v.font_weight(FontWeight::SEMIBOLD))
                        .child(stamp(at))
                        .tooltip(|_, cx| cx.new(|_| Tip("Jump to this line".into())).into())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.dismiss_editor(w, cx);
                            s.seek(at, cx)
                        })),
                )
                .child(
                    row()
                        .id(("phrase-body", i))
                        .group("phrase-body")
                        .h_full()
                        .px_2()
                        .gap_2()
                        .flex_1()
                        .min_w_0()
                        .cursor_pointer()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .line_clamp(2)
                                .line_height(px(19.))
                                .child(cue.text.clone()),
                        )
                        .child(
                            div()
                                .opacity(0.)
                                .group_hover("phrase-body", |v| v.opacity(1.))
                                .child(icon("pencil", 14., MUTED)),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| s.open_phrase(i, w, cx))),
                ),
        )
    }

    fn selected_lines(&self) -> Result<Ranges, &'static str> {
        let cues = &self.chat().edit.cues;
        let spans = self
            .desk
            .transcript_selection
            .iter()
            .map(|&i| cues.get(i).map(|q| (q.start, q.end)))
            .collect::<Option<Vec<_>>>()
            .ok_or("Your transcript changed. Select those lines again.")?;
        ordered(spans, self.length)
    }

    fn propose_lines(&mut self, spans: Result<Ranges, &'static str>, cx: &mut Context<Self>) {
        match spans {
            Err(e) => self.notice(e, cx),
            Ok(cuts) => {
                self.desk.transcript_selection.clear();
                self.editor.dialog = None;
                self.focus_transcript_panel(cx);
                self.review_ranges(cuts, cx);
            }
        }
    }

    pub fn transcript_panel(&self, cx: &mut Context<Self>) -> Div {
        if self.chat().demo || self.chat().path.is_none() {
            return col()
                .items_center()
                .py_6()
                .gap_2()
                .child(bold().child("Start with a project video"))
                .child(muted().child("Transcript cuts work on imported footage."))
                .child(
                    self.primary("words-browse")
                        .mt_2()
                        .px_3()
                        .child("Import video")
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.dismiss_editor(w, cx);
                            s.browse(cx)
                        })),
                );
        }
        if self.length <= 0. {
            return muted()
                .px_3()
                .py_4()
                .child("Waiting for the video to load…");
        }
        let count = self.chat().edit.cues.len();
        if count == 0 || self.editor.recognition.is_some() {
            return self.transcript_sources(cx);
        }
        let n = self.desk.transcript_selection.len();
        let cuts = self.selected_lines();
        let valid = cuts.is_ok();
        let status = if n == 0 {
            format!(
                "{count} timed {}",
                if count == 1 { "line" } else { "lines" }
            )
        } else if let Ok(spans) = cuts {
            let seconds = spans.iter().map(|(a, b)| b - a).sum::<f64>();
            format!("{n} selected · {seconds:.2}s")
        } else {
            "Check your selection".into()
        };
        col()
            .gap_2()
            .px_2()
            .pb_2()
            .child(
                muted()
                    .mx_1()
                    .child("Select lines to remove or click a phrase to cut individual words."),
            )
            .child(
                uniform_list(
                    "transcript-lines",
                    count,
                    cx.processor(|s, range: Range<usize>, _, cx| {
                        range.map(|i| s.transcript_row(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .h(px((count.min(6) * 56) as f32))
                .w_full(),
            )
            .child(
                row()
                    .pt_3()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .gap_2()
                    .child(muted().pl_1().flex_1().child(status))
                    .when(n > 0, |v| {
                        v.child(button("clear-lines").child("Clear").on_click(cx.listener(
                            |s, _, _, cx| {
                                s.desk.transcript_selection.clear();
                                cx.notify()
                            },
                        )))
                    })
                    .when_else(
                        valid,
                        |v| {
                            v.child(
                                self.primary("review-lines")
                                    .px_3()
                                    .child(icon("scissors", 15., self.accent_text()))
                                    .child("Review cuts")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.propose_lines(s.selected_lines(), cx)
                                    })),
                            )
                        },
                        |v| {
                            v.child(muted().child(if n == 0 {
                                "Select a line to begin"
                            } else {
                                "Leave some video in the timeline"
                            }))
                        },
                    ),
            )
    }

    pub fn rewrite_panel(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some(cue) = self.chat().edit.cues.get(i) else {
            return muted().child("Reopen the transcript.");
        };
        col()
            .gap_3()
            .px_3()
            .pb_3()
            .child(muted().child(format!(
                "{} – {}   ·   Estimated word timing",
                stamp(cue.start),
                stamp(cue.end)
            )))
            .child(div().child(
                "Delete the words to cut from the video. Review the timing before applying.",
            ))
            .child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0xa4a8ae))
                    .px_3()
                    .py_2()
                    .text_size(px(15.))
                    .line_height(px(23.))
                    .h(px(132.))
                    .child(self.desk.field.clone()),
            )
            .child(
                row()
                    .justify_between()
                    .child(
                        button("back-transcript")
                            .child(icon("arrow-left", 15., MUTED))
                            .child("Transcript")
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.panel.focus.focus(w, cx);
                                s.show(Dialog::Transcript, cx)
                            })),
                    )
                    .child(
                        self.primary("review-words")
                            .px_3()
                            .child(icon("scissors", 15., self.accent_text()))
                            .child("Review cuts")
                            .on_click(cx.listener(move |s, _, _, cx| s.commit_rewrite(i, cx))),
                    ),
            )
    }

    pub fn commit_rewrite(&mut self, i: usize, cx: &mut Context<Self>) {
        if !matches!(self.editor.dialog, Some(Dialog::Rewrite(index)) if index==i) {
            return;
        }
        let Some(cue) = self.chat().edit.cues.get(i) else {
            self.open_transcript(cx);
            return;
        };
        let cuts = removed_words(cue, &self.desk.field.read(cx).value())
            .and_then(|ranges| ordered(ranges, self.length));
        self.propose_lines(cuts, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Cue, ordered, removed_words};
    fn cue() -> Cue {
        Cue {
            start: 1.,
            end: 7.,
            text: "Heute, äh, sprechen wir über Rust.".into(),
        }
    }

    #[test]
    fn deleted_words_become_source_clock_ranges() {
        let cut = removed_words(&cue(), "heute sprechen über Rust!").unwrap();
        assert_eq!(ordered(cut, 8.).unwrap(), vec![(4., 5.), (2., 3.)]);
        assert_eq!(
            removed_words(&cue(), "sprechen wir").unwrap(),
            vec![(1., 3.), (5., 7.)]
        );
        assert_eq!(removed_words(&cue(), "").unwrap(), vec![(1., 7.)]);
    }
    #[test]
    fn corrections_and_reordering_cannot_create_cuts() {
        assert!(removed_words(&cue(), "Heute sprechen wir über Java").is_err());
        assert!(removed_words(&cue(), "Rust über").is_err());
        assert!(removed_words(&cue(), "Heute äh sprechen wir über Rust").is_err());
    }
    #[test]
    fn coalesce_overlaps_and_preserve_nonempty_video() {
        assert_eq!(
            ordered(vec![(4., 6.), (1., 2.), (1.5, 3.), (6., 7.)], 8.).unwrap(),
            vec![(4., 7.), (1., 3.)]
        );
        assert!(ordered(vec![(0., 4.), (3., 6.)], 6.).is_err());
        assert!(ordered(vec![(2., 3.)], 2.5).is_err());
        assert!(ordered(vec![(1., 1.02)], 5.).is_err());
    }
}
