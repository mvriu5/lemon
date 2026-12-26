//! Timeline and chat menus share the same focus, dismissal and motion rules.
use super::*;
use crate::{
    editor::{Dialog, Text},
    ui::*,
};
use std::time::Duration;

fn item(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    cx: &mut Context<Studio>,
    action: impl Fn(&mut Studio, &mut Window, &mut Context<Studio>) + 'static,
) -> Stateful<Div> {
    button(id)
        .h(px(36.))
        .w_full()
        .px_3()
        .gap_3()
        .justify_start()
        .child(icon(glyph, 15., MUTED))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .on_click(cx.listener(move |s, _, w, cx| {
            s.editor.dialog = None;
            action(s, w, cx);
            cx.notify()
        }))
}
fn line() -> Div {
    div().my_1().mx_2().h(px(1.)).bg(rgb(LINE)).flex_shrink_0()
}
fn caption(s: impl Into<SharedString>) -> Div {
    muted()
        .mx_3()
        .mt_2()
        .mb_1()
        .truncate()
        .flex_shrink_0()
        .child(s.into())
}
fn foot() -> Div {
    row().mt_4().justify_end().gap_2()
}
impl Studio {
    fn cancel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("cancel-edit")
            .px_3()
            .child("Cancel")
            .on_click(cx.listener(|s, _, w, cx| {
                s.dismiss_editor(w, cx);
            }))
    }
    fn text_panel(&self, t: Text, cx: &mut Context<Self>) -> Div {
        let (a, b) = self
            .chat()
            .trim
            .unwrap_or((self.chat().time, (self.chat().time + 3.).min(self.length)));
        let desc = match t {
            Text::Note | Text::Caption(None) => format!("{} – {}", stamp(a), stamp(b)),
            Text::EditNote(_) => "Clear the text to remove this note.".into(),
            Text::Caption(Some(_)) => "Clear the text to remove this caption.".into(),
            Text::Title => "Appears at the start. Clear the text to remove it.".into(),
            Text::Style => "Reuse these settings in any project.".into(),
            Text::Version => "Save this cut, its captions, notes and style.".into(),
        };
        col()
            .px_3()
            .pb_3()
            .gap_2()
            .child(muted().child(desc))
            .child(
                div()
                    .rounded_lg()
                    .px_3()
                    .py_2()
                    .border_1()
                    .border_color(rgb(0xa4a8ae))
                    .line_height(px(24.))
                    .h(px(42.))
                    .child(self.editor.text.clone()),
            )
            .child(
                foot().child(self.cancel(cx)).child(
                    self.primary("save-edit")
                        .px_4()
                        .child("Save")
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.commit_text(cx);
                            if s.editor.dialog.is_none() {
                                s.input.focus_handle(cx).focus(w, cx)
                            }
                        })),
                ),
            )
    }
    fn tools_menu(&self, cx: &mut Context<Self>) -> Div {
        let c = self.chat();
        let loaded = self.length > 0.;
        let mut v = col();
        if let Some((a, b)) = c.trim {
            v = v.child(caption(format!("{} – {}", stamp(a), stamp(b))));
            if !c.demo {
                v = v
                    .child(item(
                        "keep",
                        "scissors",
                        "Keep selection",
                        cx,
                        move |s, _, cx| s.cut(a, b, false, cx),
                    ))
                    .child(item(
                        "cut",
                        "trash-2",
                        "Cut out selection",
                        cx,
                        move |s, _, cx| s.cut(a, b, true, cx),
                    ))
            }
            v = v
                .child(item("clear", "x", "Clear selection", cx, |s, _, _| {
                    s.current().trim = None;
                    s.save()
                }))
                .child(line())
        }
        if loaded {
            if !c.demo {
                v = v.child(item(
                    "split",
                    "split",
                    "Split at playhead",
                    cx,
                    |s, _, cx| s.split(cx),
                ))
            }
            v = v
                .child(item("title", "type", "Opening title", cx, |s, w, cx| {
                    s.prompt_text(Text::Title, w, cx)
                }))
                .child(item("captions", "captions", "Captions", cx, |s, _, cx| {
                    s.show(Dialog::Captions, cx)
                }))
                .child(item(
                    "styles",
                    "palette",
                    "Style & transitions",
                    cx,
                    |s, _, cx| s.show(Dialog::Style, cx),
                ))
                .child(item(
                    "add-note",
                    "bookmark-plus",
                    "Add note",
                    cx,
                    |s, w, cx| s.prompt_text(Text::Note, w, cx),
                ))
                .child(item(
                    "notes",
                    "notebook-pen",
                    "Timeline notes",
                    cx,
                    |s, _, cx| s.show(Dialog::Notes, cx),
                ))
                .child(line())
        }
        v = v.child(item(
            "versions",
            "clock-3",
            "Version history",
            cx,
            |s, _, cx| s.show(Dialog::History, cx),
        ));
        if loaded {
            v = v.child(item(
                "export-mp4",
                "download",
                if c.trim.is_some() {
                    "Export selection as MP4"
                } else {
                    "Export MP4"
                },
                cx,
                |s, _, cx| s.export(false, cx),
            ))
        }
        v
    }
    fn attachment_menu(&self, cx: &mut Context<Self>) -> Div {
        let mut v = col()
            .child(item(
                "mention-clip",
                "film",
                "Mention a clip · @",
                cx,
                |s, w, cx| s.open_browser(true, w, cx),
            ))
            .child(item(
                "edit-memory",
                "notebook-pen",
                "Project memory",
                cx,
                |s, w, cx| s.open_brief(s.chat().project, w, cx),
            ))
            .child(item(
                "add-file",
                "folder-plus",
                "Import videos",
                cx,
                |s, _, cx| s.browse(cx),
            ))
            .child(item(
                "choose",
                "library",
                "Project library",
                cx,
                |s, w, cx| s.show_library_page(s.chat().project, w, cx),
            ));
        if self.length > 0. {
            let p = self.active_config().provider;
            v = v.child(line());
            if p != Provider::Offline {
                v = v.child(item(
                    "frames",
                    "image-plus",
                    format!("Attach 3 frames for {}", provider(p)),
                    cx,
                    |s, w, cx| {
                        s.editor.frames = true;
                        s.input.focus_handle(cx).focus(w, cx)
                    },
                ))
            } else {
                v = v.child(item(
                    "connect",
                    "plug",
                    "Connect an agent for images",
                    cx,
                    |s, _, cx| s.open_settings(cx),
                ))
            }
            v = v.child(item(
                "stamp",
                "clock-3",
                "Insert timecode",
                cx,
                |s, w, cx| {
                    let t = s
                        .chat()
                        .trim
                        .map(|(a, b)| format!("@{}–{} ", stamp(a), stamp(b)))
                        .unwrap_or_else(|| format!("@{} ", stamp(s.chat().time)));
                    s.insert(t, w, cx)
                },
            ));
            if !self.chat().edit.cues.is_empty() {
                v = v.child(item(
                    "use-text",
                    "captions",
                    "Insert transcript",
                    cx,
                    |s, w, cx| {
                        let mut text = String::new();
                        for cue in &s.chat().edit.cues {
                            if text.len() + cue.text.len() > 12000 {
                                text.push('…');
                                break;
                            }
                            text.push_str(&format!("{} {}\n", stamp(cue.start), cue.text));
                        }
                        s.insert(text, w, cx)
                    },
                ))
            }
            v = v.child(item(
                "notes",
                "notebook-pen",
                "Timeline notes",
                cx,
                |s, _, cx| s.show(Dialog::Notes, cx),
            ))
        }
        v
    }
    fn message_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some((user, _, _)) = self.chat().messages.get(i) else {
            return col();
        };
        let mut v = col().child(item(
            "copy-msg",
            "copy",
            "Copy message",
            cx,
            move |s, _, cx| {
                if let Some((_, text, _)) = s.chat().messages.get(i) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                }
            },
        ));
        if let Some(idx) = self.chat().messages[..=i].iter().rposition(|m| m.0) {
            v = v.child(item(
                "edit-prompt",
                "pencil",
                if *user {
                    "Edit as new prompt"
                } else {
                    "Revise last prompt"
                },
                cx,
                move |s, w, cx| {
                    if let Some((_, text, _)) = s.chat().messages.get(idx) {
                        s.insert(text.clone(), w, cx)
                    }
                },
            ))
        }
        if !user {
            v = v.child(item(
                "quote-msg",
                "message-square",
                "Quote in chat",
                cx,
                move |s, w, cx| {
                    if let Some((_, text, _)) = s.chat().messages.get(i) {
                        s.insert(text.lines().map(|l| format!("> {l}\n")).collect(), w, cx)
                    }
                },
            ))
        }
        v
    }
    fn clip_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some(clip) = self.catalog().get(i) else {
            return col();
        };
        let mut v = col()
            .child(caption(clip.name()))
            .child(item(
                "clip-stats",
                "sparkles",
                "Analysis & proxy",
                cx,
                move |s, _, cx| s.show(Dialog::Insights(i), cx),
            ))
            .child(item(
                "mention-this",
                "message-square",
                "Mention in chat",
                cx,
                move |s, w, cx| s.add_mention(i, w, cx),
            ))
            .child(item(
                "use",
                "monitor-play",
                if self.library_project() != self.chat().project {
                    "Open in project"
                } else if self.chat().path.is_some() {
                    "Replace timeline"
                } else {
                    "Use in this chat"
                },
                cx,
                move |s, _, cx| {
                    if let Some(clip) = s.catalog().get(i).cloned() {
                        s.use_clip(clip, false, cx)
                    }
                },
            ));
        if self.library_project() == self.chat().project
            && self.chat().path.is_some()
            && self.length > 0.
        {
            v = v.child(item(
                "append",
                "list-video",
                "Append to timeline",
                cx,
                move |s, _, cx| {
                    if let Some(clip) = s.catalog().get(i).cloned() {
                        s.use_clip(clip, true, cx)
                    }
                },
            ))
        }
        if self.library_project() == self.chat().project && self.length > 0. && clip.duration > 0. {
            v = v.child(item(
                "pip",
                "layers",
                "Add picture-in-picture",
                cx,
                move |s, _, cx| s.overlay_clip(i, cx),
            ))
        }
        v.child(item(
            "new-with",
            "message-square-plus",
            "Open in new chat",
            cx,
            move |s, _, cx| {
                if let Some(clip) = s.catalog().get(i).cloned() {
                    s.fresh(cx);
                    s.use_clip(clip, false, cx)
                }
            },
        ))
        .child(line())
        .child(
            item(
                "remove",
                "trash-2",
                "Remove from library",
                cx,
                move |s, _, cx| s.show(Dialog::Remove(i), cx),
            )
            .text_color(rgb(0xbc3838)),
        )
    }
    fn overlay_menu(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some(overlay) = self.chat().edit.overlays.get(i) else {
            return col();
        };
        let (a, b) = (overlay.at, overlay.finish());
        let mut v = col()
            .child(caption(format!(
                "Picture-in-picture · {} – {}",
                stamp(a),
                stamp(b)
            )))
            .child(item(
                "goto-overlay",
                "clock-3",
                "Go to start",
                cx,
                move |s, _, cx| s.seek(a, cx),
            ));
        if let Some((left, right)) = self.chat().trim {
            let from = a.max(left);
            let to = b.min(right);
            if to - from >= 0.08 && (from > a || to < b) {
                v = v.child(item(
                    "trim-pip",
                    "scissors",
                    "Trim to selection",
                    cx,
                    move |s, _, cx| {
                        s.checkpoint();
                        let o = &mut s.current().edit.overlays[i];
                        o.at = from;
                        o.start += (from - a) * o.fx.rate();
                        o.end -= (b - to) * o.fx.rate();
                        o.fx = o.fx.sliced(from - a, to - a, b - a);
                        s.current().trim = None;
                        s.current().time = from;
                        s.changed(cx)
                    },
                ))
            }
        }
        v.child(line()).child(
            item(
                "remove-pip",
                "trash-2",
                "Remove from track",
                cx,
                move |s, _, cx| {
                    s.checkpoint();
                    s.current().edit.overlays.remove(i);
                    s.changed(cx)
                },
            )
            .text_color(rgb(0xbc3838)),
        )
    }
    fn remove_panel(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let Some(clip) = self.catalog().get(i) else {
            return col();
        };
        let project = self.library_project();
        let used = self.data.chats.iter().any(|c| {
            c.project == project
                && (c.path.as_ref() == Some(&clip.path)
                    || c.edit.parts.iter().any(|p| p.path == clip.path)
                    || c.edit.overlays.iter().any(|p| p.path == clip.path))
        });
        let mut v = col()
            .px_3()
            .pb_3()
            .gap_2()
            .child(bold().truncate().child(clip.name()))
            .child(muted().child(if used {
                "A chat in this project still uses the clip. Replace it there before removing it."
            } else {
                "This only removes the library entry. The video files stay on disk."
            }));
        let mut buttons = foot().child(self.cancel(cx));
        if !used {
            buttons = buttons.child(
                base_button("remove-clip")
                    .px_4()
                    .bg(rgb(0xc93737))
                    .text_color(rgb(WHITE))
                    .child("Remove")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let clip = s.data.projects[project].library.remove(i);
                        if let Some(pic) = s.library.posters.remove(&clip.path) {
                            cx.drop_image(pic, None)
                        }
                        s.dismiss_editor(w, cx);
                        s.save()
                    })),
            )
        }
        v = v.child(buttons);
        v
    }

    fn history_menu(&self, cx: &mut Context<Self>) -> Div {
        let mut v = col().child(item(
            "snapshot",
            "bookmark-plus",
            "Save a version",
            cx,
            |s, w, cx| s.prompt_text(Text::Version, w, cx),
        ));
        if !self.chat().undo.is_empty() {
            v = v.child(item("undo", "undo-2", "Undo last edit", cx, |s, _, cx| {
                s.history_step(false, cx)
            }))
        }
        if !self.chat().redo.is_empty() {
            v = v.child(item("redo", "redo-2", "Redo", cx, |s, _, cx| {
                s.history_step(true, cx)
            }))
        }
        if !self.chat().versions.is_empty() {
            v = v.child(line()).child(caption("Restore a saved version"));
            for (i, version) in self.chat().versions.iter().enumerate().rev() {
                v = v.child(item(
                    ("version", i),
                    "rotate-ccw",
                    version.name.clone(),
                    cx,
                    move |s, _, cx| s.restore_version(i, cx),
                ))
            }
        }
        v
    }
    fn annotations(&self, notes: bool, cx: &mut Context<Self>) -> Div {
        let edit = &self.chat().edit;
        let cues = if notes { &edit.notes } else { &edit.cues };
        let mut v = col();
        if notes {
            v = v.child(item("new-note", "plus", "Add a note", cx, |s, w, cx| {
                s.prompt_text(Text::Note, w, cx)
            }))
        } else {
            let active = self.editor.recognition.is_some();
            v = v
                .child(item(
                    "open-transcript",
                    "letter-text",
                    "Edit video by transcript",
                    cx,
                    |s, _, cx| s.open_transcript(cx),
                ))
                .child(item(
                    "transcribe",
                    if active { "circle-stop" } else { "audio-lines" },
                    if active {
                        "Stop transcription"
                    } else {
                        "Transcribe locally"
                    },
                    cx,
                    |s, _, cx| s.recognize(cx),
                ))
                .child(item(
                    "new-caption",
                    "plus",
                    "Add caption",
                    cx,
                    |s, w, cx| s.prompt_text(Text::Caption(None), w, cx),
                ))
                .child(item(
                    "load-text",
                    "folder-open",
                    "Import SRT or VTT",
                    cx,
                    |s, _, cx| s.import_subtitles(cx),
                ));
            if !cues.is_empty() {
                v = v.child(item(
                    "save-text",
                    "download",
                    "Export SRT",
                    cx,
                    |s, _, cx| s.export(true, cx),
                ))
            }
        }
        if !cues.is_empty() {
            v = v.child(line()).child(caption(if notes {
                "Insert into your draft · Right-click for options"
            } else {
                "Select to edit · Drag on the timeline to retime"
            }));
            for (i, cue) in cues.iter().enumerate() {
                let t = cue.start;
                v = v.child(
                    row()
                        .gap_1()
                        .flex_shrink_0()
                        .child(
                            button(("goto", i))
                                .px_2()
                                .child(muted().child(stamp(t)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.editor.dialog = None;
                                    s.seek(t, cx)
                                })),
                        )
                        .child(
                            item(
                                ("cue", i),
                                if notes { "message-square" } else { "pencil" },
                                cue.text.clone(),
                                cx,
                                move |s, w, cx| {
                                    if notes {
                                        if let Some(c) = s.chat().edit.notes.get(i) {
                                            s.insert(
                                                format!(
                                                    "@{}–{} {}",
                                                    stamp(c.start),
                                                    stamp(c.end),
                                                    c.text
                                                ),
                                                w,
                                                cx,
                                            )
                                        }
                                    } else {
                                        s.prompt_text(Text::Caption(Some(i)), w, cx)
                                    }
                                },
                            )
                            .flex_1()
                            .min_w_0()
                            .when(notes, |v| {
                                v.on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                        s.show(Dialog::Note(i, e.position), cx)
                                    }),
                                )
                            }),
                        ),
                )
            }
        }
        v
    }
    fn styles_menu(&self, cx: &mut Context<Self>) -> Div {
        let style = &self.chat().edit.style;
        let mut v = col().gap_1().pb_1();
        let options: [(&str, usize, &[&str]); 3] = [
            ("Color", style.look, &["Natural", "Warm", "Cool", "Film"]),
            ("Type", style.font, &["Sans", "Serif", "Mono"]),
            (
                "Transition",
                style.transition,
                &["Cut", "Dip to black", "Flash"],
            ),
        ];
        for (group, (title, current, labels)) in options.into_iter().enumerate() {
            let mut buttons = row()
                .mx_2()
                .p_1()
                .gap_1()
                .bg(rgb(PAPER))
                .rounded_lg()
                .flex_shrink_0();
            for (index, &label) in labels.iter().enumerate() {
                buttons = buttons.child(
                    base_button(("preset", group * 10 + index))
                        .hover(move |el| {
                            el.bg(rgb(if current == index { SELECTED } else { 0xefeff0 }))
                        })
                        .flex_1()
                        .h(px(30.))
                        .text_size(px(12.))
                        .child(label)
                        .when(current == index, |el| {
                            el.bg(rgb(SELECTED))
                                .text_color(rgb(INK))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if index == current {
                                return;
                            }
                            s.checkpoint();
                            let style = &mut s.current().edit.style;
                            style.name.clear();
                            match group {
                                0 => style.look = index,
                                1 => style.font = index,
                                _ => style.transition = index,
                            }
                            s.save();
                            cx.notify()
                        })),
                )
            }
            v = v.child(caption(title)).child(buttons)
        }
        v = v.child(line()).child(item(
            "save-style",
            "bookmark-plus",
            "Save reusable style",
            cx,
            |s, w, cx| s.prompt_text(Text::Style, w, cx),
        ));
        for (i, style) in self.data.styles.iter().enumerate() {
            v = v.child(item(
                ("style", i),
                "palette",
                style.name.clone(),
                cx,
                move |s, _, cx| {
                    s.checkpoint();
                    s.current().edit.style = s.data.styles[i].clone();
                    s.save();
                    cx.notify()
                },
            ))
        }
        v
    }
    pub fn editor_overlay(
        &self,
        d: Dialog,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let (title, pos, body) = match d {
            Dialog::File(i) => ("File details", None, self.project_file_panel(i, false, cx)),
            Dialog::RemoveFile(i) => ("Remove file?", None, self.project_file_panel(i, true, cx)),
            Dialog::Activity => ("Activity", None, self.activity_panel(cx)),
            Dialog::Browser => ("Project library", None, self.browser_panel(cx)),
            Dialog::Insights(i) => ("Clip analysis", None, self.insights_panel(i, cx)),
            Dialog::Brief(p) => ("Project memory", None, self.memory_panel(p, cx)),
            Dialog::Transcript => ("Transcript editor", None, self.transcript_panel(cx)),
            Dialog::Rewrite(i) => ("Cut by deleting words", None, self.rewrite_panel(i, cx)),
            Dialog::Track(p) => ("", Some(p), self.tools_menu(cx)),
            Dialog::Message(i, p) => ("", Some(p), self.message_menu(i, cx)),
            Dialog::Note(i, p) => (
                "",
                Some(p),
                col()
                    .child(item(
                        "change-note",
                        "pencil",
                        "Edit note",
                        cx,
                        move |s, w, cx| s.prompt_text(Text::EditNote(i), w, cx),
                    ))
                    .child(item(
                        "range-note",
                        "clock-3",
                        "Select time range",
                        cx,
                        move |s, _, cx| {
                            if let Some(note) = s.chat().edit.notes.get(i) {
                                let (a, b) = (note.start, note.end);
                                s.checkpoint();
                                s.current().trim = (a < b).then_some((a, b));
                                s.seek(a, cx);
                                s.save()
                            }
                        },
                    )),
            ),
            Dialog::Overlay(i, p) => ("", Some(p), self.overlay_menu(i, cx)),
            Dialog::Clip(i, p) => ("", Some(p), self.clip_menu(i, cx)),
            Dialog::Attach => ("Add to chat", None, self.attachment_menu(cx)),
            Dialog::Tools => ("Timeline", None, self.tools_menu(cx)),
            Dialog::History => ("Version history", None, self.history_menu(cx)),
            Dialog::Style => ("Style & transitions", None, self.styles_menu(cx)),
            Dialog::Captions => ("Captions", None, self.annotations(false, cx)),
            Dialog::Notes => ("Timeline notes", None, self.annotations(true, cx)),
            Dialog::Remove(i) => ("Remove video?", None, self.remove_panel(i, cx)),
            Dialog::Text(t) => (
                match t {
                    Text::Note => "Add note",
                    Text::EditNote(_) => "Edit note",
                    Text::Caption(None) => "Add caption",
                    Text::Caption(Some(_)) => "Edit caption",
                    Text::Style => "Save style",
                    Text::Title => "Opening title",
                    Text::Version => "Save version",
                },
                None,
                self.text_panel(t, cx),
            ),
        };
        let limit = match d {
            Dialog::Message(..) => 130.,
            Dialog::Note(..) => 95.,
            Dialog::Clip(..) => 322.,
            Dialog::Browser
            | Dialog::Insights(..)
            | Dialog::Transcript
            | Dialog::Rewrite(..)
            | Dialog::Brief(..)
            | Dialog::Activity => 580.,
            Dialog::Overlay(..) => 168.,
            _ => 470.,
        };
        let h = (height - 72.).min(limit);
        let mut panel = col()
            .occlude()
            .bg(rgb(WHITE))
            .rounded_xl()
            .border_1()
            .border_color(rgb(0xe3e4e0))
            .shadow_lg()
            .text_size(px(13.))
            .p_2()
            .max_h(px(h))
            .w(px(if pos.is_some() {
                254.
            } else if limit > 500. {
                580.
            } else {
                404.
            }));
        if !title.is_empty() {
            panel = panel.child(
                row()
                    .justify_between()
                    .pl_3()
                    .pb_2()
                    .pt_1()
                    .flex_shrink_0()
                    .child(bold().text_size(px(16.)).child(title))
                    .child(tool("x").on_click(cx.listener(|s, _, w, cx| {
                        s.dismiss_editor(w, cx);
                    }))),
            )
        }
        let panel = panel.child(
            col()
                .id(title)
                .min_h_0()
                .overflow_y_scroll()
                .child(body.flex_shrink_0()),
        );
        let content = if self.motion() {
            panel
                .with_animation(
                    ("editor-panel", title.len()),
                    Animation::new(Duration::from_millis(135)),
                    |el, t| {
                        let a = (1. - t).powi(3);
                        el.relative().top(px(5. * a)).opacity(1. - 0.48 * a)
                    },
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        };
        let mut layer = col().absolute().inset_0().occlude().child(
            div()
                .id("editor-scrim")
                .absolute()
                .inset_0()
                .when(pos.is_none(), |v| v.bg(rgba(0x20221826)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        s.dismiss_editor(w, cx);
                        cx.stop_propagation()
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|s, _, w, cx| {
                        s.dismiss_editor(w, cx);
                        cx.stop_propagation()
                    }),
                ),
        );
        if let Some(p) = pos {
            let x = f32::from(p.x).clamp(8., (width - 264.).max(8.));
            let cursor = f32::from(p.y);
            let y = if cursor + h + 6. > height {
                (height - h - 6.).max(44.)
            } else {
                cursor.max(44.)
            };
            layer = layer.child(div().absolute().left(px(x)).top(px(y)).child(content))
        } else {
            layer = layer.justify_center().items_center().child(content)
        }
        layer
    }
}
