use super::*;
use crate::{editor::Dialog, ui::*};
#[path = "find.rs"]
mod find;
pub use find::Find;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn turn_history(c: &Chat) -> Vec<(bool, String)> {
    let mut out = Vec::<(bool, String)>::new();
    for (user, text, _) in c.messages.iter().skip(c.messages.len().saturating_sub(20)) {
        if *user && let Some((true, prior)) = out.last_mut() {
            prior.push_str("\nCorrection to the current request (takes precedence): ");
            prior.push_str(text);
        } else {
            out.push((*user, text.clone()))
        }
    }
    out
}

#[cfg(test)]
mod workflow_tests {
    use super::{Chat, turn_history};
    #[test]
    fn repeated_steering_preserves_original_and_all_corrections() {
        let mut c = Chat::default();
        for q in ["Original", "First change", "Second change"] {
            c.messages.push((true, q.into(), None));
        }
        let h = turn_history(&c);
        assert_eq!(h.len(), 1);
        assert!(
            h[0].1.starts_with("Original")
                && h[0].1.contains("First change")
                && h[0].1.ends_with("Second change")
        );
        assert_eq!(c.messages.len(), 3);
    }
}
struct Turn {
    q: String,
    config: Config,
    creative: creative::Request,
    frames: bool,
    project: u64,
}
#[derive(Default)]
pub struct Jobs(
    HashMap<u64, Arc<AtomicBool>>,
    HashMap<u64, std::collections::VecDeque<Turn>>,
);
impl Jobs {
    pub fn prune(&mut self, data: &Workspace) {
        self.1.retain(|id, _| self.0.contains_key(id));
        self.0.retain(|id, c| {
            let keep = data.chats.iter().any(|chat| chat.id == *id);
            if !keep {
                c.store(true, Ordering::Release)
            }
            keep
        })
    }
}
impl Drop for Jobs {
    fn drop(&mut self) {
        for job in self.0.values() {
            job.store(true, Ordering::Release)
        }
    }
}
impl Studio {
    fn stop_response(&mut self, cx: &mut Context<Self>) {
        let id = self.chat().id;
        let Some(cancel) = self.jobs.0.remove(&id) else {
            return;
        };
        self.jobs.1.remove(&id);
        cancel.store(true, Ordering::Release);
        let c = self.current();
        c.busy = false;
        let mut text = std::mem::take(&mut c.partial);
        if !text.is_empty() {
            text.push_str("\n\n")
        }
        text.push_str("Response stopped.");
        c.phase.clear();
        c.messages.push((false, text, None));
        self.scroll.scroll_to_bottom();
        self.save();
        cx.notify()
    }
    pub fn send(&mut self, cx: &mut Context<Self>) {
        self.submit_turn(false, cx)
    }
    fn submit_turn(&mut self, queue: bool, cx: &mut Context<Self>) {
        if self.library.page.is_some()
            || self.review.is_some()
            || self.flow.open
            || self.finding()
            || self.settings.is_some()
            || self.editor.dialog.is_some()
            || self.project_overlay_open()
        {
            return;
        }
        let q = self.input.read(cx).value().trim().to_owned();
        if q.is_empty() {
            return;
        }
        let config = self.active_config();
        let project = self.data.projects[self.chat().project].id;
        let frames = self.editor.frames;
        let mut creative = self.creative_request(&q);
        if let Err(reason) = creative.validate() {
            self.notice(reason, cx);
            return;
        }
        let i = self.data.active;
        let id = self.chat().id;
        let mut targets = vec![i];
        for target in &self.flow.targets {
            let Some(j) = self
                .data
                .chats
                .iter()
                .position(|c| c.id == *target && c.project == self.chat().project && !c.busy)
            else {
                self.notice(
                    "A selected chat is busy or unavailable. Check the batch.",
                    cx,
                );
                return;
            };
            if !targets.contains(&j) {
                targets.push(j)
            }
        }
        if self.chat().busy && queue {
            let pending = self.jobs.1.entry(id).or_default();
            if pending.len() >= 8 {
                self.notice("Queue full. Wait for a reply.", cx);
                return;
            }
            pending.push_back(Turn {
                q,
                config,
                creative,
                frames,
                project,
            });
            self.current().creative.refs.clear();
            self.current().draft.clear();
            self.editor.frames = false;
            self.input
                .update(cx, |v, cx| v.set_value(String::new(), cx));
            self.save();
            cx.notify();
            return;
        }
        if self.chat().busy {
            if let Some(cancel) = self.jobs.0.remove(&id) {
                cancel.store(true, Ordering::Release);
            }
            let last = self.chat().messages.len().saturating_sub(1);
            if let Some(previous) = self.chat().creative.sent.get(&last) {
                creative.inherit_style(previous);
            }
        }
        let frames = frames
            || (self.chat().busy
                && self.chat().attachments.last()
                    == self.chat().messages.len().checked_sub(1).as_ref());
        self.flow.targets.clear();
        self.editor.frames = false;
        self.panel.picker = None;
        self.input
            .update(cx, |v, cx| v.set_value(String::new(), cx));
        self.current().draft.clear();
        self.current().creative.refs.clear();
        for index in targets {
            self.start_turn(
                index,
                Turn {
                    q: q.clone(),
                    config: config.clone(),
                    creative: creative.clone(),
                    frames,
                    project,
                },
                cx,
            );
        }
    }
    fn start_turn(&mut self, i: usize, turn: Turn, cx: &mut Context<Self>) {
        let Turn {
            q,
            config,
            creative,
            frames,
            project,
        } = turn;
        let source = config.provider;
        let c = &self.data.chats[i];
        let id = c.id;
        let p = &self.data.projects[c.project];
        if p.id != project {
            self.jobs.1.remove(&id);
            self.notice("Queued request cancelled after a project change.", cx);
            return;
        }
        let revision = c.media_revision;
        let files = p.files.iter().map(|v| v.path.clone()).collect::<Vec<_>>();
        let catalog = p.library.iter().map(|v| v.path.clone()).collect::<Vec<_>>();
        let mut parts = c.edit.parts.clone();
        let d = if c.demo {
            18.
        } else if !parts.is_empty() {
            media::duration(&parts)
        } else if i == self.data.active && self.review.is_none() {
            self.length
        } else {
            p.library
                .iter()
                .find(|v| Some(&v.path) == c.path.as_ref())
                .map_or(0., |v| v.duration)
        };
        if parts.is_empty()
            && let Some(path) = &c.path
        {
            parts.push(engine::Segment {
                path: path.clone(),
                start: 0.,
                end: d,
                fx: Default::default(),
            });
        }
        let overlays = c.edit.overlays.clone();
        let attach = frames && source != Provider::Offline && d > 0.;
        let mut context = self.context_for_chat(c, &q, source);
        context.push_str(&creative.context(attach));
        let baseline = c.edit.clone();
        let c = &mut self.data.chats[i];

        if c.name == "New chat" {
            c.name = q
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(45)
                .collect()
        }
        c.messages.push((true, q, None));
        let draft_refs = std::mem::take(&mut c.creative.refs);
        creative.record(c);
        c.creative.refs = draft_refs;
        if attach {
            c.attachments.push(c.messages.len() - 1)
        }
        c.busy = true;
        c.partial.clear();
        c.phase = if attach {
            "Preparing 3 frames".to_string()
        } else {
            format!("{} · Reading project context", provider(source))
        };
        c.selection = Some((source, config.model.clone()));
        let history = turn_history(c);
        let (name, time) = (c.title(), c.time);
        let cancel = Arc::new(AtomicBool::new(false));
        self.jobs.0.insert(id, cancel.clone());
        if i == self.data.active {
            self.scroll.scroll_to_bottom();
        }
        self.save();
        cx.notify();
        let stop = cancel.clone();
        let (tx, rx) = async_channel::bounded::<(String, String)>(1);
        let watch = cancel.clone();
        cx.spawn(async move |this, cx| {
            while let Ok((phase, text)) = rx.recv().await {
                if watch.load(Ordering::Acquire) {
                    break;
                }
                if this
                    .update(cx, |s, cx| {
                        if let Some(c) = s.data.chats.iter_mut().find(|c| c.id == id && c.busy) {
                            c.phase = phase;
                            c.partial = text;
                            if s.data.chats[s.data.active].id == id
                                && s.scroll.max_offset().y + s.scroll.offset().y < px(118.)
                            {
                                s.scroll.scroll_to_bottom()
                            }
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(35))
                    .await;
            }
        })
        .detach();
        let task = cx.background_executor().spawn(async move {
            if stop.load(Ordering::Acquire) {
                return Err("Response stopped.".into());
            }
            let mut images = if attach {
                media::keyframes(&parts, d, time, overlays)?
            } else {
                vec![]
            };
            if stop.load(Ordering::Acquire) {
                return Err("Response stopped.".into());
            }
            if source != Provider::Offline {
                let offset = images.len();
                creative.append_images(&mut images)?;
                context.push_str(&creative.visual_summary(&images[offset..], &stop));
            }
            let _ = tx.force_send((
                format!("{} · Building a response", provider(source)),
                String::new(),
            ));
            agent::run(
                &config,
                &history,
                (d > 0.).then_some((name.as_str(), d, time)),
                images,
                &context,
                stop,
                |text| {
                    let _ = tx.force_send((format!("{} · Writing", provider(source)), text));
                },
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                s.jobs.0.remove(&id);
                let Some(i) = s.data.chats.iter().position(|c| c.id == id) else {
                    return;
                };
                let c = &mut s.data.chats[i];
                c.busy = false;
                c.phase.clear();
                c.partial.clear();
                let index = c.messages.len();
                c.authors.insert(index, source);
                let success = result.is_ok();
                match result {
                    Ok(r) => {
                        if s.data.projects[c.project].id == project
                            && (!s.data.projects[c.project].private || source == Provider::Offline)
                        {
                            c.baseline = Some(baseline);
                        }
                        let action = match r.steps.as_slice() {
                            [agent::Step::Seek(t)] => {
                                c.actions_at.insert(index, revision);
                                Some(Action::Seek(*t))
                            }
                            [] => None,
                            _ => {
                                c.plans.insert(
                                    index,
                                    review::Plan::new(project, revision, r.steps, &catalog)
                                        .bind_files(&files),
                                );
                                None
                            }
                        };
                        c.messages.push((false, r.text, action));
                        s.record_usage(source, r.tokens, cx)
                    }
                    Err(e) => c.messages.push((
                        false,
                        format!("Could not complete this request.\n\n{e}"),
                        None,
                    )),
                }
                if i == s.data.active {
                    s.update_find_results();
                    if s.scroll.max_offset().y + s.scroll.offset().y < px(100.) {
                        s.scroll.scroll_to_bottom()
                    }
                }
                if success {
                    if let Some(next) = s.jobs.1.get_mut(&id).and_then(|q| q.pop_front()) {
                        s.start_turn(i, next, cx);
                    }
                } else {
                    s.jobs.1.remove(&id);
                }
                s.save();
                cx.notify()
            });
        })
        .detach()
    }
    pub fn insert(&mut self, q: String, w: &mut Window, cx: &mut Context<Self>) {
        self.editor.dialog = None;
        let old = self.input.read(cx).value();
        let text = if old.is_empty() {
            q
        } else {
            format!("{old}\n{q}")
        };
        self.input.update(cx, |v, cx| v.set_value(text, cx));
        self.input.focus_handle(cx).focus(w, cx);
        cx.notify()
    }
    pub fn turn_controls(&self, cx: &mut Context<Self>) -> Div {
        let id = self.chat().id;
        if self.chat().busy {
            let n = self.jobs.1.get(&id).map_or(0, |v| v.len());
            return row()
                .gap_1()
                .text_size(px(12.))
                .flex_wrap()
                .child(
                    button("steer")
                        .h(px(26.))
                        .px_2()
                        .bg(rgb(self.accent_tint()))
                        .child("Steer ↵")
                        .tooltip(|_, cx| {
                            cx.new(|_| Tip("Stop and retry with your correction · Enter".into()))
                                .into()
                        })
                        .on_click(cx.listener(|s, _, _, cx| s.send(cx))),
                )
                .child(
                    button("enqueue")
                        .h(px(26.))
                        .px_2()
                        .child(format!("Queue ({n})"))
                        .on_click(cx.listener(|s, _, _, cx| s.submit_turn(true, cx))),
                )
                .when(n > 0, |v| {
                    v.child(
                        button("clear-queue")
                            .h(px(26.))
                            .child("Clear")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.jobs.1.remove(&id);
                                cx.notify()
                            })),
                    )
                });
        }
        row()
            .gap_1()
            .child(
                button("batch")
                    .h(px(28.))
                    .px_2()
                    .bg(rgb(self.accent_tint()))
                    .child(icon("copy", 13., INK))
                    .child(format!("Send to {} chats", self.flow.targets.len() + 1))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.flow.open = true;
                        cx.notify()
                    })),
            )
            .child(
                button("clear-targets")
                    .h(px(28.))
                    .child(icon("x", 13., MUTED))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.flow.targets.clear();
                        cx.notify()
                    })),
            )
    }
    fn composer(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let p = self.active_config().provider;
        let busy = self.chat().busy;
        let id = self.chat().id;
        let full = w > 470.;
        let accent = self.accent_fill();
        let fg = self.accent_text();
        col()
            .flex_shrink_0()
            .p_3()
            .gap_2()
            .rounded(px(18.))
            .border_1()
            .border_color(rgb(if self.editor.frames {
                0xa8acb0
            } else {
                0xdedfdc
            }))
            .bg(rgb(WHITE))
            .shadow_sm()
            .when_some(self.creative_cards(cx), |v, cards| v.child(cards))
            .when(busy || !self.flow.targets.is_empty(), |v| {
                v.child(self.turn_controls(cx))
            })
            .when(self.editor.frames, |v| {
                v.child(
                    button("detach")
                        .h(px(27.))
                        .bg(rgb(self.accent_tint()))
                        .justify_start()
                        .child(icon("image", 14., INK))
                        .child(
                            muted()
                                .flex_1()
                                .truncate()
                                .child(format!("Send 3 frames to {}", provider(p))),
                        )
                        .child(icon("x", 13., MUTED))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.editor.frames = false;
                            cx.notify()
                        })),
                )
            })
            .child(
                div()
                    .px_1()
                    .h(px(66.))
                    .line_height(px(22.))
                    .text_size(px(15.))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|s, _, _, cx| s.show(Dialog::Attach, cx)),
                    )
                    .child(self.input.clone()),
            )
            .child(
                row()
                    .gap_1()
                    .child(
                        tool("plus")
                            .tooltip(|_, cx| {
                                cx.new(|_| Tip("Add files to project · Ctrl+O".into()))
                                    .into()
                            })
                            .on_click(cx.listener(|s, _, _, cx| s.browse(cx))),
                    )
                    .children(
                        [
                            ('@', "Add media, references or more chats"),
                            ('#', "Choose a reusable style"),
                        ]
                        .into_iter()
                        .map(|(symbol, tip)| {
                            button(("prompt-symbol", symbol as usize))
                                .px_1()
                                .w(px(24.))
                                .child(bold().text_color(rgb(MUTED)).child(symbol.to_string()))
                                .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
                                .on_click(
                                    cx.listener(move |s, _, w, cx| s.prompt_symbol(symbol, w, cx)),
                                )
                        }),
                    )
                    .when(full && self.length > 0., |v| {
                        v.child(
                            button("at-time")
                                .h(px(29.))
                                .px_1()
                                .gap_1()
                                .child(icon("clock-3", 13., MUTED))
                                .child(muted().child(stamp(self.chat().time)))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    let mark = if let Some((a, b)) = s.chat().trim {
                                        format!("@{}–{} ", stamp(a), stamp(b))
                                    } else {
                                        format!("@{} ", stamp(s.chat().time))
                                    };
                                    s.insert(mark, w, cx)
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(self.agent_button(p, cx))
                    .child(
                        base_button("send")
                            .size(px(34.))
                            .rounded_full()
                            .bg(rgb(if busy { INK } else { accent }))
                            .hover(|d| d.opacity(0.8))
                            .child(icon(
                                if busy { "square" } else { "arrow-up" },
                                17.,
                                if busy { WHITE } else { fg },
                            ))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    Tip(if busy {
                                        "Stop response".into()
                                    } else {
                                        "Send · Enter".into()
                                    })
                                })
                                .into()
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.chat().id == id && s.chat().busy == busy {
                                    if busy {
                                        s.stop_response(cx)
                                    } else {
                                        s.send(cx)
                                    }
                                }
                            })),
                    ),
            )
    }
    fn starters(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let loaded = self.length > 0.;
        let seconds = self.length.min(5.).floor();
        let p = self.active_config().provider;
        let visual = p != Provider::Offline;
        let mut items = vec![];
        if loaded {
            if visual {
                items.push(("eye", "Analyze three frames".to_string()))
            }
            items.push((
                "scissors",
                format!("Keep the first {} seconds", seconds.max(1.)),
            ));
            items.push(("clock-3", "Jump to the middle".into()));
        } else {
            if !self.catalog().is_empty() {
                items.push(("library", "Use a project video".into()))
            }
            items.push(("folder-open", "Import video".into()));
            if visual {
                items.push(("sparkles", "Plan a sequence".into()))
            }
        }
        if !visual {
            items.push(("plug", "Connect an agent".into()))
        }
        col()
            .gap_3()
            .px_2()
            .child(
                div()
                    .font_family("Georgia")
                    .text_size(px(if w > 460. { 33. } else { 26. }))
                    .line_height(px(44.))
                    .mb_2()
                    .child(if loaded {
                        "What’s the cut?"
                    } else {
                        "Start a new edit"
                    }),
            )
            .children(items.into_iter().enumerate().map(|(i, (symbol, label))| {
                let text = label.clone();
                button(("starter", i))
                    .justify_start()
                    .gap_3()
                    .h(px(38.))
                    .px_1()
                    .child(
                        row()
                            .justify_center()
                            .size(px(28.))
                            .rounded_lg()
                            .bg(rgb(if i == 0 { self.accent_tint() } else { PAPER }))
                            .child(icon(
                                symbol,
                                15.,
                                if i == 0 { self.accent_label() } else { MUTED },
                            )),
                    )
                    .child(div().text_color(rgb(0x515451)).child(label))
                    .on_click(cx.listener(move |s, _, w, cx| match symbol {
                        "plug" => s.configure(Provider::Codex, cx),
                        "folder-open" => s.browse(cx),
                        "library" => s.show_library_page(s.chat().project, w, cx),
                        "eye" => {
                            s.editor.frames = true;
                            s.insert(
                                "Review these three frames and suggest a stronger opening shot."
                                    .into(),
                                w,
                                cx,
                            )
                        }
                        "sparkles" => s.insert("Help me plan a short video about ".into(), w, cx),
                        _ => {
                            if s.input.read(cx).value().is_empty() {
                                s.input.update(cx, |v, cx| v.set_value(text.clone(), cx));
                                s.send(cx)
                            } else {
                                s.insert(text.clone(), w, cx)
                            }
                        }
                    }))
            }))
    }
    fn copy_code(index: usize, code: SharedString, cx: &mut Context<Self>) -> AnyElement {
        button(("copy-code", index))
            .h(px(25.))
            .px_2()
            .gap_1()
            .rounded_md()
            .text_size(px(12.))
            .child(icon("copy", 13., MUTED))
            .child("Copy code")
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(code.to_string()));
                s.notice("Code copied", cx);
            }))
            .into_any_element()
    }
    fn bubble(&self, i: usize, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let c = self.chat();
        let (user, msg, action) = &c.messages[i];
        let key = (c.id, i);
        let attached = c.attachments.contains(&i);
        let content = user.then(|| self.user_text(key, msg, cx));
        let row = col()
            .id(("message", i))
            .group("message")
            .when(self.find.highlighted(key), |v| {
                v.bg(rgb(0xe9eaea)).rounded_lg()
            })
            .gap_1()
            .flex_shrink_0()
            .when_else(*user, |v| v.items_end(), |v| v.items_start())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.show(Dialog::Message(i, e.position), cx)
                }),
            )
            .when(attached, |v| v.child(muted().child("3 frames attached")))
            .when_some(c.creative.sent.get(&i), |v, a| {
                v.child(self.creative_receipt(i, a, cx))
            })
            .when_some(c.authors.get(&i), |v, p| {
                v.child(
                    bold()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .mb_1()
                        .child(provider(*p)),
                )
            })
            .when_else(
                *user,
                |v| {
                    v.child(
                        div()
                            .max_w(px(width * 0.87))
                            .px_4()
                            .py_2()
                            .line_height(px(23.))
                            .text_size(px(15.))
                            .bg(rgb(0xf3f3f3))
                            .rounded(px(16.))
                            .child(content.unwrap()),
                    )
                },
                |v| {
                    v.child(formatted::message(key, msg, width - 3., |index, code| {
                        Self::copy_code(index, code, cx)
                    }))
                },
            )
            .when_some(*action, |v, a| {
                if c.actions_at.get(&i).is_some_and(|r| *r != c.media_revision) {
                    return v.child(muted().child("Earlier timeline"));
                }
                let label = match a {
                    Action::Seek(t) => format!("Go to {}", stamp(t)),
                    Action::Trim(a, b) => format!("Preview {} – {}", stamp(a), stamp(b)),
                    Action::CutOut(a, b) => format!("Remove {} – {}", stamp(a), stamp(b)),
                };
                v.child(
                    button(("edit", i))
                        .mt_1()
                        .px_3()
                        .bg(rgb(self.accent_tint()))
                        .rounded_full()
                        .child(icon(
                            if matches!(a, Action::CutOut(..)) {
                                "scissors"
                            } else {
                                "play"
                            },
                            14.,
                            self.accent_label(),
                        ))
                        .child(bold().text_size(px(13.)).child(label))
                        .on_click(cx.listener(move |s, _, _, cx| s.apply(a, cx))),
                )
            })
            .when_some(c.plans.get(&i), |v, plan| {
                let n = plan.steps.len();
                if plan.applied {
                    return v
                        .child(
                            row()
                                .gap_1()
                                .child(icon("circle-check", 14., MUTED))
                                .child(muted().child("Applied · Previous version saved")),
                        )
                        .when(
                            c.plans
                                .iter()
                                .rev()
                                .find(|(_, p)| p.applied)
                                .map(|(&k, _)| k)
                                == Some(i),
                            |v| {
                                v.child(
                                    button(("suggest-cut-style", i))
                                        .h(px(26.))
                                        .child(icon("sparkles", 13., MUTED))
                                        .child(muted().child("Review suggested style"))
                                        .on_click(
                                            cx.listener(|s, _, w, cx| s.suggest_style(w, cx)),
                                        ),
                                )
                            },
                        );
                }
                if plan.revision != c.media_revision
                    || plan.project != self.data.projects[c.project].id
                {
                    return v.child(muted().child("Earlier timeline"));
                }
                v.child(
                    self.primary(("review", i))
                        .mt_2()
                        .px_3()
                        .text_size(px(13.))
                        .child(icon("clapperboard", 15., self.accent_text()))
                        .child(format!(
                            "Review {n} {}",
                            if n == 1 { "edit" } else { "edits" }
                        ))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.panel.focus.focus(w, cx);
                            s.review_message(i, cx)
                        })),
                )
            })
            .child(
                row()
                    .gap_1()
                    .child(
                        button(("msg-menu", i))
                            .h(px(20.))
                            .w(px(28.))
                            .px_0()
                            .opacity(0.)
                            .group_hover("message", |d| d.opacity(1.))
                            .tooltip(|_, cx| cx.new(|_| Tip("Message actions".into())).into())
                            .child(icon("ellipsis", 15., MUTED))
                            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                s.show(Dialog::Message(i, e.position()), cx)
                            })),
                    )
                    .when(!*user, |v| {
                        v.child(
                            button(("save-reply-style", i))
                                .h(px(20.))
                                .w(px(28.))
                                .px_0()
                                .opacity(0.55)
                                .group_hover("message", |d| d.opacity(1.))
                                .tooltip(|_, cx| {
                                    cx.new(|_| Tip("Save reply as a style".into())).into()
                                })
                                .child(icon("bookmark-plus", 15., MUTED))
                                .on_click(
                                    cx.listener(move |s, _, w, cx| s.recipe_from_reply(i, w, cx)),
                                ),
                        )
                    }),
            );
        if self.motion() && i + 1 == c.messages.len() {
            row.with_animation(
                ("last-message", i),
                Animation::new(Duration::from_millis(165)),
                |el, t| el.relative().top(px((1. - t) * 5.)).opacity(0.3 + 0.7 * t),
            )
            .into_any_element()
        } else {
            row.into_any_element()
        }
    }
    pub fn assistant(&self, w: f32, cx: &mut Context<Self>) -> Div {
        let c = self.chat();
        let pad = if w < 380. { 12. } else { 24. };
        let width = w - 2. * pad;
        let first = c.messages.len().saturating_sub(40 + self.editor.older);
        let history = col()
            .id("history")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .py_4()
            .gap_3()
            .when(c.messages.is_empty(), |v| {
                v.justify_center().child(self.starters(w, cx))
            })
            .when(first > 0, |v| {
                v.child(
                    button("older")
                        .child(muted().child("Load older messages"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.editor.older += 40;
                            cx.notify()
                        })),
                )
            })
            .children((first..c.messages.len()).map(|i| self.bubble(i, width, cx)))
            .when(c.busy, |v| {
                let v = v.when(!c.partial.is_empty(), |v| {
                    v.child(
                        div()
                            .flex_shrink_0()
                            .line_height(px(23.))
                            .text_size(px(15.))
                            .child(c.partial.clone()),
                    )
                });
                let label = muted().flex_shrink_0().child(c.phase.clone());
                if self.motion() {
                    v.child(label.with_animation(
                        "thinking",
                        Animation::new(Duration::from_millis(1300)).repeat(),
                        |el, t| el.opacity(0.55 + 0.45 * (t * std::f32::consts::PI).sin()),
                    ))
                } else {
                    v.child(label)
                }
            });
        col()
            .w(px(w))
            .h_full()
            .flex_shrink_0()
            .px(px(pad))
            .pb_4()
            .child(history)
            .when_some(self.mention_query(cx), |v, q| {
                v.child(self.mention_menu(q, cx))
            })
            .when_some(self.recipe_query(cx), |v, q| {
                v.child(self.recipe_menu(q, cx))
            })
            .child(self.composer(w, cx))
    }
}
