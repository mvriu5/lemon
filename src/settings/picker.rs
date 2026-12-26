use super::*;
fn fallback_name(p: Provider, model: &str) -> String {
    if model.is_empty() {
        return format!("{} default", provider(p));
    }
    if !CLI.contains(&p) {
        return model.into();
    }
    model
        .split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            if part.eq_ignore_ascii_case("gpt") {
                return "GPT".to_owned();
            }
            let mut name = part.to_owned();
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase()
            }
            name
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Studio {
    pub(super) fn model_name(&self, p: Provider, model: &str) -> String {
        self.account(p)
            .models
            .iter()
            .find(|m| m.id == model)
            .and_then(|m| m.display_name.clone())
            .unwrap_or_else(|| fallback_name(p, model))
    }
    pub(super) fn effort_levels(&self, c: &Config) -> Vec<&str> {
        let options = &self.account(c.provider).models;
        let selected = options.iter().find(|m| {
            if c.model.is_empty() {
                m.is_default
            } else {
                m.id == c.model
            }
        });
        if let Some(levels) = selected.and_then(|m| m.levels.as_ref()) {
            return levels.iter().map(String::as_str).collect();
        }
        match c.provider {
            Provider::Offline => vec![],
            Provider::Codex => vec!["low", "medium", "high", "xhigh"],
            Provider::Claude if c.model.to_lowercase().contains("haiku") => vec![],
            Provider::Claude => vec!["low", "medium", "high", "xhigh", "max"],
            Provider::Ollama | Provider::Compatible => vec!["low", "medium", "high"],
        }
    }
    fn effort_index(&self, c: &Config) -> usize {
        self.effort_levels(c)
            .iter()
            .position(|&v| Some(v) == c.effort.as_deref())
            .map_or(0, |i| i + 1)
    }
    fn set_effort(&mut self, index: usize, cx: &mut Context<Self>) {
        let c = self.active_config();
        let next = index
            .checked_sub(1)
            .and_then(|i| self.effort_levels(&c).get(i).map(|s| s.to_string()));
        if c.effort != next {
            self.current().selection = Some((c.provider, c.model));
            self.current().effort = next;
            cx.notify()
        }
    }
    pub(super) fn nudge_effort(&mut self, right: bool, cx: &mut Context<Self>) {
        let c = self.active_config();
        let index = self.effort_index(&c);
        let last = self.effort_levels(&c).len();
        self.set_effort(
            if right {
                (index + 1).min(last)
            } else {
                index.saturating_sub(1)
            },
            cx,
        );
        self.save()
    }
    pub(crate) fn drag_effort(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.panel.effort_track.get();
        if b.size.width <= px(0.) || self.panel.picker.is_none() {
            return;
        }
        let n = self.effort_levels(&self.active_config()).len();
        let fraction = (x - b.left()) / b.size.width;
        self.set_effort(slider_index(fraction, n), cx);
    }
    fn effort_slider(&self, c: &Config, cx: &mut Context<Self>) -> Div {
        let levels = self.effort_levels(c);
        let last = levels.len();
        if last == 0 {
            return div();
        }
        let selected = self.effort_index(c);
        let bounds = self.panel.effort_track.clone();
        let studio = cx.weak_entity();
        let active = selected as f32 / last as f32;
        let bar = row()
            .relative()
            .flex_1()
            .h(px(28.))
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |_, _, window, _| {
                        // The menu occludes the root hitbox. Follow a drag across
                        // the whole window, even outside the narrow track.
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture
                                && e.pressed_button == Some(MouseButton::Left)
                            {
                                let _ = studio.update(cx, |s, cx| {
                                    if s.panel.sliding {
                                        s.drag_effort(e.position.x, cx)
                                    }
                                });
                            }
                        })
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .w_full()
                    .rounded_full()
                    .h(px(4.))
                    .bg(rgb(SELECTED))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(INK))
                            .w(relative(active)),
                    ),
            )
            .children((0..=last).map(|i| {
                let is_on = i == selected;
                let size = if is_on { 14. } else { 6. };
                div()
                    .absolute()
                    .left(relative(i as f32 / last as f32))
                    .ml(px(-size * 0.5))
                    .rounded_full()
                    .size(px(size))
                    .bg(rgb(if i <= selected { INK } else { 0xc2c5c8 }))
                    .when(is_on, |v| v.border_2().border_color(rgb(WHITE)).shadow_md())
            }));
        col()
            .pt_2()
            .px_2()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Reasoning effort"),
                    )
                    .child(muted().child(effort_label(c.effort.as_deref()))),
            )
            .child(
                row()
                    .id("effort-slider")
                    .px_2()
                    .h(px(28.))
                    .cursor_pointer()
                    .child(bar)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, e: &MouseDownEvent, _, cx| {
                            s.panel.sliding = true;
                            s.drag_effort(e.position.x, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(row().justify_between().children((0..=last).map(|i| {
                let label = effort_label(i.checked_sub(1).map(|j| levels[j]));
                button(("effort-level", i))
                    .h(px(19.))
                    .px_0()
                    .text_size(px(11.))
                    .text_color(rgb(if i == selected { INK } else { MUTED }))
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.set_effort(i, cx);
                        s.save()
                    }))
            })))
    }
    fn choose(&mut self, p: Provider, model: String, cx: &mut Context<Self>) {
        if self.enabled(p) {
            if p != self.active_config().provider {
                self.editor.frames = false;
            }
            let current = self.active_config();
            if current.provider != p || current.model != model {
                self.current().effort = None;
            }
            self.data.remember_model(p, &model);
            self.current().selection = Some((p, model));
            if p == Provider::Offline {
                self.panel.picker = None;
            }
            self.save();
            cx.notify()
        }
    }
    pub(crate) fn agent_button(&self, p: Provider, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = self.active_config();
        let label = if c.model.is_empty() {
            provider(p).to_owned()
        } else {
            self.model_name(p, &c.model)
        };
        button("agent-picker")
            .min_w_0()
            .flex_shrink(1.)
            .gap_1()
            .child(mark(p, 15.))
            .child(
                div()
                    .text_size(px(12.))
                    .min_w_0()
                    .max_w(px(163.))
                    .truncate()
                    .child(label),
            )
            .when(!self.effort_levels(&c).is_empty(), |v| {
                v.child(
                    muted()
                        .flex_shrink_0()
                        .ml_1()
                        .child(effort_label(c.effort.as_deref())),
                )
            })
            .child(icon("chevron-down", 13., MUTED))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.panel.tip = None;
                s.panel.picker = Some(if CLI.contains(&p) {
                    p
                } else {
                    CLI.into_iter()
                        .find(|&id| s.enabled(id))
                        .unwrap_or(Provider::Codex)
                });
                cx.notify();
            }))
    }
    pub(super) fn model_list(
        &self,
        p: Provider,
        settings: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let active = self.active_config();
        let selection = if settings {
            Some(self.fields[1].read(cx).value())
        } else if active.provider == p {
            Some(active.model)
        } else {
            self.data.profile(p).map(|c| c.model.clone())
        };
        let mut names = vec![String::new()];
        for id in self
            .account(p)
            .models
            .iter()
            .map(|info| &info.id)
            .chain(self.data.profile(p).map(|c| &c.model))
            .chain(selection.as_ref())
        {
            if !names.contains(id) {
                names.push(id.clone())
            }
        }
        let mut list = col()
            .id(("available-models", p as usize))
            .gap_1()
            .max_h(px(if settings { 190. } else { 160. }))
            .overflow_y_scroll()
            .children(names.into_iter().enumerate().map(|(i, model)| {
                let chosen = selection.as_ref() == Some(&model);
                button(("model-option", i))
                    .justify_start()
                    .h(px(31.))
                    .px_3()
                    .rounded_md()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(self.model_name(p, &model)),
                    )
                    .when(chosen, |v| v.child(icon("check", 15., self.accent().ink)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if settings {
                            if s.checking {
                                return;
                            }
                            s.panel.options = false;
                            s.panel.status = None;
                            s.fields[1].update(cx, |f, cx| f.set_value(model.clone(), cx));
                            if s.enabled(p) {
                                if s.active_config().provider == p {
                                    s.choose(p, model.clone(), cx);
                                } else {
                                    s.data.remember_model(p, &model);
                                    s.save();
                                }
                                s.panel.status = Some(Ok("Model saved".into()));
                            }
                            cx.notify()
                        } else {
                            s.choose(p, model.clone(), cx)
                        }
                    }))
            }));
        if self.account(p).models.is_empty() && self.enabled(p) {
            list = list.child(
                hint(if self.account(p).pending {
                    "Loading models…"
                } else {
                    "Model list unavailable. Refresh usage to retry."
                })
                .px_2(),
            );
        }
        list
    }
    pub(crate) fn model_picker(
        &self,
        p: Provider,
        left: f32,
        w: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let a = self.accent();
        let width = w.clamp(304., 374.);
        let config = self.active_config();
        let actual = config.provider;
        let menu = col()
            .absolute()
            .bottom(px(if left == 0. { 112. } else { 74. }))
            .left(px((left + w - width - 30.).max(6.)))
            .id("model-picker-scroll")
            .max_h(relative(0.78))
            .overflow_y_scroll()
            .w(px(width))
            .text_size(px(13.))
            .gap_2()
            .p_3()
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(OUTLINE))
            .rounded_xl()
            .shadow_lg()
            .occlude()
            .child(
                row()
                    .justify_between()
                    .child(caption("Choose model"))
                    .child(
                        button("picker-settings")
                            .h(px(27.))
                            .gap_1()
                            .child(icon("settings", 14., MUTED))
                            .child(hint("Settings"))
                            .on_click(cx.listener(move |s, _, _, cx| s.configure(p, cx))),
                    ),
            )
            .child(row().gap_2().children(CLI.into_iter().map(|id| {
                let on = id == p;
                col()
                    .id(("chat-tab", id as usize))
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .p_2()
                    .cursor_pointer()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(if on { 0xa8acb0 } else { LINE }))
                    .bg(rgb(if on { a.tint } else { WHITE }))
                    .child(
                        row()
                            .gap_2()
                            .child(mark(id, 17.))
                            .child(bold().flex_1().child(title(id)))
                            .child(radio(a, on)),
                    )
                    .child(if self.enabled(id) {
                        self.summary(id)
                    } else {
                        hint("Not connected")
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.panel.picker = Some(id);
                        cx.notify()
                    }))
            })))
            .when_else(
                self.enabled(p),
                |v| v.child(self.model_list(p, false, cx)),
                |v| {
                    v.child(
                        button("configure-provider")
                            .justify_start()
                            .child(icon("plug", 14., MUTED))
                            .child(format!("Connect {}", service(p)))
                            .on_click(cx.listener(move |s, _, _, cx| s.configure(p, cx))),
                    )
                },
            )
            .when(
                !self.effort_levels(&config).is_empty() && (p == actual || API.contains(&actual)),
                |v| v.child(self.effort_slider(&config, cx)),
            )
            .child(
                col().pt_2().border_t_1().border_color(rgb(LINE)).children(
                    API.into_iter()
                        .chain([Provider::Offline])
                        .filter(|id| self.enabled(*id))
                        .map(|id| {
                            let model = self
                                .data
                                .profile(id)
                                .map(|c| c.model.clone())
                                .unwrap_or_default();
                            button(("other", id as usize))
                                .h(px(31.))
                                .justify_start()
                                .child(mark(id, 15.))
                                .child(div().flex_1().truncate().child(
                                    if id == Provider::Offline {
                                        "Local tools".into()
                                    } else {
                                        format!("{} · {model}", title(id))
                                    },
                                ))
                                .when(id == actual, |v| v.child(icon("check", 14., a.ink)))
                                .on_click(
                                    cx.listener(move |s, _, _, cx| s.choose(id, model.clone(), cx)),
                                )
                        }),
                ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .id("outside-picker")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.panel.picker = None;
                        cx.notify()
                    })),
            )
            .child(menu)
    }
}
fn effort_label(level: Option<&str>) -> String {
    let mut label = match level {
        None => "Auto".into(),
        Some("xhigh") => "XHigh".into(),
        Some(level) => level.to_owned(),
    };
    if let Some(first) = label.get_mut(..1) {
        first.make_ascii_uppercase()
    }
    label
}
fn slider_index(fraction: f32, steps: usize) -> usize {
    (fraction.clamp(0., 1.) * steps as f32).round() as usize
}
#[cfg(test)]
mod tests {
    #[test]
    fn slider_snaps_in_both_directions() {
        assert_eq!(super::slider_index(-0.01, 4), 0);
        assert_eq!(super::slider_index(0.7, 4), 3);
        assert_eq!(super::slider_index(1.15, 4), 4);
    }
}
