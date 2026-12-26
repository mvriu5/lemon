use super::*;
use crate::ui::*;

#[derive(Default)]
pub struct Flow {
    pub targets: Vec<u64>,
    pub open: bool,
    pub storage: storage::State,
}

fn fork(source: &Chat, episode: bool) -> Chat {
    let mut c = Chat {
        id: next_id(),
        project: source.project,
        selection: source.selection.clone(),
        effort: source.effort.clone(),
        creative: source.creative.clone(),
        ..Default::default()
    };
    c.creative.sent.clear();
    if episode {
        c.name = format!("{} · Next episode", source.name);
        c.edit.style = source.edit.style.clone();
        let d = if source.demo {
            18.
        } else {
            media::duration(&source.edit.parts)
        };
        if d > 0. {
            c.draft = format!("Target duration ~{d:.1}s. ");
        }
        c.draft.push_str(&source.creative.episode_tags());
    } else {
        c.name = format!("{} · Variation", source.name);
        c.restore(source.snapshot(String::new()));
    }
    c.media_revision = next_id();
    c
}

impl Studio {
    pub fn fork_cut(&mut self, i: usize, episode: bool, cx: &mut Context<Self>) {
        if self.review.is_some() {
            return;
        }
        let Some(c) = self.data.chats.get(i) else {
            return;
        };
        let mut next = fork(c, episode);
        if episode
            && c.edit.parts.is_empty()
            && !c.demo
            && let Some(clip) = self.data.projects[c.project]
                .library
                .iter()
                .find(|clip| Some(&clip.path) == c.path.as_ref())
            && clip.duration > 0.
        {
            next.draft
                .insert_str(0, &format!("Target duration ~{:.1}s. ", clip.duration));
        }
        self.data.chats.push(next);
        self.switch(self.data.chats.len() - 1, cx);
    }
    pub fn batch_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut list = col()
            .id("batch-list")
            .max_h(px(268.))
            .overflow_y_scroll()
            .gap_1();
        for (i, c) in self
            .data
            .chats
            .iter()
            .enumerate()
            .filter(|(_, c)| c.project == self.chat().project)
        {
            let id = c.id;
            let fixed = i == self.data.active;
            let selected = fixed || self.flow.targets.contains(&id);
            list = list.child(
                button(("batch-target", i))
                    .w_full()
                    .h(px(40.))
                    .justify_start()
                    .when(selected, |v| v.bg(rgb(self.accent_tint())))
                    .child(icon(
                        if selected { "circle-check" } else { "square" },
                        16.,
                        INK,
                    ))
                    .child(div().flex_1().truncate().child(c.name.clone()))
                    .child(muted().child(if fixed {
                        "Current"
                    } else if c.busy {
                        "Busy"
                    } else {
                        ""
                    }))
                    .when(!fixed && (!c.busy || selected), |v| {
                        v.on_click(cx.listener(move |s, _, _, cx| {
                            if s.flow.targets.contains(&id) {
                                s.flow.targets.retain(|x| *x != id)
                            } else if s.flow.targets.len() < 7 {
                                s.flow.targets.push(id)
                            } else {
                                s.notice("Choose up to 8 cuts at once.", cx)
                            }
                            cx.notify()
                        }))
                    }),
            );
        }
        let card=col().w(px(430.)).p_5().gap_3().rounded_xl().shadow_lg().bg(rgb(WHITE)).occlude()
            .child(row().justify_between().child(bold().child("Edit several videos")).child(tool("x").on_click(cx.listener(|s,_,_,cx|{s.flow.open=false;cx.notify()}))))
            .child(muted().child(format!("Your next prompt and references go to {} for each selected chat, with its own history. Review each cut separately.",provider(self.active_config().provider))))
            .child(list)
            .child(row().justify_between()
                .child(button("batch-clear").child("Current only").on_click(cx.listener(|s,_,_,cx|{s.flow.targets.clear();s.flow.open=false;cx.notify()})))
                .child(self.primary("batch-done").px_3().child(format!("Use {} chats",self.flow.targets.len()+1)).on_click(cx.listener(|s,_,w,cx|{s.flow.open=false;s.input.focus_handle(cx).focus(w,cx);cx.notify()}))));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x11151b44))
            .child(if self.motion() && !cx.reduce_motion() {
                card.with_animation(
                    "batch-in",
                    Animation::new(std::time::Duration::from_millis(155)),
                    |v, t| v.opacity(0.3 + 0.7 * t),
                )
                .into_any_element()
            } else {
                card.into_any_element()
            })
    }
}

// Compare snapshots once at send time. Moving a handle repeatedly or undoing
// a change should never fill the context with intermediate gesture events.
pub fn changes(c: &Chat) -> String {
    let Some(old) = &c.baseline else {
        return String::new();
    };
    let mut changes = vec![];
    let now = &c.edit;
    macro_rules! diff {
        ($field:ident,$name:literal) => {
            if serde_json::to_vec(&old.$field).ok() != serde_json::to_vec(&now.$field).ok() {
                changes.push($name.to_owned());
            }
        };
    }
    diff!(parts, "cuts / clip effects");
    diff!(style, "look, font or transition");
    diff!(music, "music");
    diff!(graphics, "graphics");
    diff!(overlays, "video layers");
    diff!(notes, "timeline notes");
    if old.style.font != now.style.font
        || old.style.look != now.style.look
        || old.style.transition != now.style.transition
    {
        changes.push(format!(
            "look {}, font {}, transition {}",
            now.style.look, now.style.font, now.style.transition
        ));
    }
    for (i, part) in now.parts.iter().enumerate() {
        if changes.len() >= 12 {
            break;
        }
        if !old.parts.get(i).is_some_and(|prev| prev.fx == part.fx) {
            let fx = &part.fx;
            changes.push(format!("clip {} center {:.2},{:.2} scale {:.2} rotation {:.1} volume {:.2} speed {:.2} zoom keys {} grade {:.2}/{:.2}/{:.2}",i+1,fx.x,fx.y,fx.scale,fx.rotation,fx.volume,fx.speed,fx.keyframes.len(),fx.brightness,fx.contrast,fx.saturation))
        }
    }
    for (i, g) in now.graphics.iter().enumerate() {
        if changes.len() >= 12 {
            break;
        }
        if old.graphics.get(i) != Some(g) {
            changes.push(format!(
                "graphic {:?} at {:.2} for {:.2}s, center {:.2},{:.2} {}",
                g.text, g.at, g.duration, g.fx.x, g.fx.y, g.animation
            ));
        }
    }
    if old.title != now.title {
        changes.push(format!("title = {:?}", now.title));
    }
    for (i, cue) in now.cues.iter().enumerate() {
        if !old
            .cues
            .get(i)
            .is_some_and(|o| o.start == cue.start && o.end == cue.end && o.text == cue.text)
        {
            changes.push(format!(
                "caption {:.2}–{:.2} {:?}",
                cue.start, cue.end, cue.text
            ));
            if changes.len() >= 14 {
                break;
            }
        }
    }
    if old.cues.len() > now.cues.len() {
        changes.push("captions removed".into());
    }
    if changes.is_empty() {
        return String::new();
    }
    format!(
        "\nManual changes to preserve unless asked otherwise: {}\n",
        changes.join(", ").chars().take(1600).collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::{Chat, changes, fork};
    #[::core::prelude::v1::test]
    fn variation_is_independent_and_episode_starts_clean() {
        let mut base = Chat {
            demo: true,
            project: 2,
            busy: true,
            ..Default::default()
        };
        base.edit.title = "Test".into();
        base.edit.style.look = 2;
        let mut variant = fork(&base, false);
        assert_eq!(variant.edit.title, "Test");
        assert!(!variant.busy && variant.demo);
        variant.edit.title.clear();
        assert_eq!(base.edit.title, "Test");
        let episode = fork(&base, true);
        assert_eq!(episode.edit.style.look, 2);
        assert!(episode.edit.title.is_empty() && !episode.demo);
        assert_eq!(episode.project, 2);
        assert_ne!(variant.id, episode.id);
    }
    #[::core::prelude::v1::test]
    fn net_edits_skip_undone_changes() {
        let mut c = Chat {
            baseline: Some(Default::default()),
            ..Default::default()
        };
        c.edit.title = "New".into();
        assert!(changes(&c).contains("New"));
        c.edit.title.clear();
        assert!(changes(&c).is_empty());
    }
}
