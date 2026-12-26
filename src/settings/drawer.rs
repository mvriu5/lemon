use super::*;
use picker::model_name;
const TABS: [(Tab, &str, &str); 5] = [
    (Tab::Appearance, "Appearance", "palette"),
    (Tab::Playback, "Playback", "monitor-play"),
    (Tab::Storage, "Storage", "folder"),
    (Tab::Ai, "AI", "sparkles"),
    (Tab::Endpoints, "API & local", "plug"),
];
fn group() -> Div {
    col()
        .flex_shrink_0()
        .p(px(15.))
        .gap(px(10.))
        .rounded(px(10.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(SOFT))
}
fn heading(s: &'static str) -> Div {
    bold().text_size(px(18.)).line_height(px(25.)).child(s)
}
fn field(input: Entity<Input>) -> Div {
    div()
        .bg(rgb(WHITE))
        .p_2()
        .border_1()
        .border_color(rgb(OUTLINE))
        .rounded_md()
        .child(div().h(px(22.)).line_height(px(22.)).child(input))
}
fn spectrum(p: Provider, on: bool, a: Accent, motion: bool) -> AnyElement {
    let draw = move |view: Div, t: f32| {
        view.children((0..40).map(|i| {
            let x = i as f32 / 39.;
            let offset = if p == Provider::Claude { 2.4 } else { 0. };
            let amount = (x * 13. + offset).sin().abs() * (x * 25. + offset).cos().abs();
            let flash = (1. - ((t * 1.5 - 0.25 - x) * 4.).abs()).max(0.);
            div()
                .flex_1()
                .rounded_full()
                .h(px(3. + amount * 13. + flash * 9.))
                .bg(rgb(if on { a.ink } else { MUTED }))
                .opacity(if on {
                    0.45 + amount * 0.25 + flash * 0.3
                } else {
                    0.32
                })
        }))
    };
    let line = row().gap(px(2.)).h(px(26.)).flex_shrink_0();
    if on && motion {
        line.with_animation(
            ("spectrum", p as usize),
            Animation::new(Duration::from_millis(650)),
            draw,
        )
        .into_any_element()
    } else {
        draw(line, 1.).into_any_element()
    }
}

impl Studio {
    fn change_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        let p = self.data.config.provider;
        match tab {
            Tab::Ai => self.configure(if CLI.contains(&p) { p } else { Provider::Codex }, cx),
            Tab::Endpoints => self.configure(
                if API.contains(&p) {
                    p
                } else {
                    Provider::Ollama
                },
                cx,
            ),
            _ => {
                self.panel
                    .search
                    .update(cx, |f, cx| f.set_value(String::new(), cx));
                self.panel.options = false;
                self.panel.tab = tab;
                if tab == Tab::Storage {
                    self.scan_storage(false, cx)
                }
                self.panel.scroll.set_offset(Default::default());
                cx.notify()
            }
        }
    }
    fn tiles(&self, selected: Provider, cx: &mut Context<Self>) -> Div {
        let a = self.accent();
        let cli = CLI.contains(&selected);
        let options = if cli { CLI } else { API };
        row()
            .gap_3()
            .flex_shrink_0()
            .children(options.into_iter().map(|p| {
                let on = selected == p;
                let default = p == self.data.config.provider;
                let enabled = self.enabled(p);
                let state = if on && self.checking {
                    "Checking…"
                } else if enabled {
                    "Connected"
                } else {
                    "Not connected"
                };
                col()
                    .id(("tile", p as usize))
                    .gap(px(6.))
                    .p_3()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(if on { 0xa8acb0 } else { OUTLINE }))
                    .bg(rgb(if on { a.tint } else { SOFT }))
                    .child(
                        row()
                            .gap_2()
                            .child(mark(p, 26.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(caption(title(p)))
                                    .child(hint(if cli {
                                        service(p)
                                    } else if p == Provider::Ollama {
                                        "Local API"
                                    } else {
                                        "Compatible"
                                    })),
                            )
                            .when(default, |v| {
                                v.child(
                                    div()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .rounded_full()
                                        .px_2()
                                        .bg(rgb(if on { WHITE } else { a.tint }))
                                        .text_color(rgb(a.ink))
                                        .child("Default"),
                                )
                            })
                            .child(radio(a, on)),
                    )
                    .when(cli, |v| {
                        v.child(spectrum(p, on, a, !self.data.prefs.reduce_motion))
                    })
                    .child(
                        row()
                            .h(px(20.))
                            .gap(px(6.))
                            .child(div().size(px(7.)).rounded_full().bg(rgb(if enabled {
                                OK
                            } else {
                                0xb7babd
                            })))
                            .child(hint(state))
                            .child(div().flex_1())
                            .when(cli && enabled, |v| v.child(self.summary(p))),
                    )
                    .when(!on && !self.checking, |v| {
                        v.cursor_pointer()
                            .hover(|v| v.border_color(rgb(0xb5b8bd)))
                            .on_click(cx.listener(move |s, _, _, cx| s.configure(p, cx)))
                    })
            }))
    }
    fn connection_panel(&self, p: Provider, cx: &mut Context<Self>) -> Div {
        let enabled = self.enabled(p);
        let cli = CLI.contains(&p);
        let default = p == self.data.config.provider;
        let model = self.fields[1].read(cx).value();
        let a = self.accent();
        let mut body = group();
        if cli {
            body = body
                .child(caption("Model"))
                .child(
                    button("model")
                        .justify_between()
                        .w_full()
                        .border_1()
                        .border_color(rgb(OUTLINE))
                        .h(px(38.))
                        .bg(rgb(WHITE))
                        .px_3()
                        .child(
                            bold()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(model_name(p, &model)),
                        )
                        .child(icon(
                            if self.panel.options {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            15.,
                            MUTED,
                        ))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.panel.options = !s.panel.options;
                            cx.notify()
                        })),
                )
                .when(self.panel.options, |v| {
                    v.child(
                        col()
                            .flex_shrink_0()
                            .bg(rgb(WHITE))
                            .rounded_md()
                            .p_1()
                            .border_1()
                            .border_color(rgb(LINE))
                            .child(self.model_list(p, true, cx)),
                    )
                });
        } else {
            body = body
                .child(caption("API base URL"))
                .child(field(self.fields[0].clone()))
                .child(caption("Model"))
                .child(field(self.fields[1].clone()))
                .child(caption("API key"))
                .child(field(self.fields[2].clone()))
                .child(hint(
                    "Keys stay in memory for this session. Use HTTPS or a local HTTP endpoint.",
                ));
        }
        if enabled {
            let pending = self.account(p).pending;
            body = body
                .child(
                    row()
                        .justify_between()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(caption(if cli {
                            "Subscription usage"
                        } else {
                            "Session usage"
                        }))
                        .when(cli, |v| {
                            v.child(
                                button("refresh")
                                    .h(px(30.))
                                    .when(pending, |v| v.child(hint("Updating…")))
                                    .child(icon("refresh-cw", 15., MUTED))
                                    .on_click(cx.listener(move |s, _, _, cx| s.refresh(p, cx))),
                            )
                        }),
                )
                .child(self.grids(p, true))
                .child(
                    row()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .when(!default, |v| {
                            v.child(
                                button("make-default")
                                    .border_1()
                                    .border_color(rgb(OUTLINE))
                                    .bg(rgb(WHITE))
                                    .px_3()
                                    .text_color(rgb(a.ink))
                                    .child("Make default")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if !s.checking
                                            && let Some(c) = s.data.profile(p).cloned()
                                        {
                                            s.data.enable(c, true);
                                            s.save();
                                            s.panel.status = Some(Ok("Default saved".into()));
                                            cx.notify()
                                        }
                                    })),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            button("disconnect")
                                .text_color(rgb(RED))
                                .child("Disconnect")
                                .on_click(cx.listener(move |s, _, _, cx| s.disconnect(p, cx))),
                        ),
                )
                .child(hint(if cli {
                    "Disconnecting here keeps the CLI signed in."
                } else {
                    "Disconnecting removes this endpoint from Lemon."
                }));
        } else if cli {
            body = body.child(hint(format!(
                "Use your existing {} sign-in. Choose Check and enable to connect it to Lemon.",
                service(p)
            )));
        }
        body
    }
    fn ai_body(&self, p: Provider, cx: &mut Context<Self>) -> Div {
        let cli = CLI.contains(&p);
        col().gap(px(14.)).flex_shrink_0()
            .child(col().gap_1().child(heading(if cli{"AI providers"}else{"API providers"}))
                .child(hint("Select a provider to configure it. New chats use the default.")))
            .child(self.tiles(p,cx))
            .child(self.connection_panel(p,cx))
            .child(group().child(row().gap_2().child(icon("shield-check",16.,MUTED)).child(caption("Agent permissions")).child(div().flex_1()).child(hint("All providers")))
                .child(hint("Messages include recent chat history and active clip details. Project memory adds the brief, accepted edits, library names and analysis summaries. Manage it in the project menu. Attach frames or transcripts explicitly.")))
    }
    fn footer(&self, p: Provider, cx: &mut Context<Self>) -> Div {
        let a = self.accent();
        let enabled = self.enabled(p);
        let changed = self.data.profile(p).is_some_and(|c| {
            self.fields
                .iter()
                .zip([&c.endpoint, &c.model, &c.api_key])
                .any(|(f, v)| f.read(cx).value() != *v)
        });
        let label = if self.checking {
            "Checking…"
        } else if !enabled {
            "Check and enable"
        } else if changed {
            "Save changes"
        } else {
            "Check connection"
        };
        col()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .px(px(22.))
            .py(px(14.))
            .gap_2()
            .when_some(
                self.panel.status.as_ref().and_then(|r| r.as_ref().err()),
                |v, msg| v.child(hint(msg.clone()).text_color(rgb(RED))),
            )
            .child(
                row()
                    .gap_2()
                    .child(mark(p, 16.))
                    .child(title(p))
                    .when(changed, |v| v.child(hint("Unsaved changes")))
                    .when_some(
                        self.panel
                            .status
                            .as_ref()
                            .and_then(|r| r.as_ref().ok())
                            .filter(|_| !changed),
                        |v, msg| {
                            v.child(icon("check", 15., OK))
                                .child(hint(msg.clone()).text_color(rgb(OK)))
                        },
                    )
                    .child(div().flex_1())
                    .child(
                        base_button("connect-submit")
                            .h(px(36.))
                            .px_4()
                            .bg(rgb(a.base))
                            .text_color(rgb(a.fg))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|v| v.opacity(0.86))
                            .child(label)
                            .on_click(cx.listener(|s, _, _, cx| s.connect(cx))),
                    ),
            )
    }
    fn toggle_setting(
        &self,
        id: &'static str,
        title: &'static str,
        on: bool,
        update: fn(&mut Preferences),
        cx: &mut Context<Self>,
    ) -> Div {
        row().justify_between().child(title).child(
            row()
                .id(id)
                .w(px(34.))
                .h(px(20.))
                .px(px(3.))
                .cursor_pointer()
                .rounded_full()
                .bg(rgb(if on { self.accent().base } else { 0xccd0d1 }))
                .when(on, |v| v.justify_end())
                .child(div().size(px(14.)).rounded_full().bg(rgb(WHITE)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    update(&mut s.data.prefs);
                    s.save();
                    cx.notify()
                })),
        )
    }
    fn appearance(&self, cx: &mut Context<Self>) -> Div {
        col().gap_4().child(heading("Appearance"))
           .child(group().child(row().justify_between().child(caption("Accent color")).child(hint(COLORS[self.data.prefs.accent.min(5)].0)))
           .child(row().gap_3().children(COLORS.into_iter().enumerate().map(|(i,(_,c))|{
                row().id(("color",i)).size(px(32.)).cursor_pointer().justify_center().rounded_full().bg(rgb(c.base))
                  .when(self.data.prefs.accent==i,|v|v.child(icon("check",18.,c.fg))).on_click(cx.listener(move|s,_,_,cx|{
                    s.data.prefs.accent=i;s.save();cx.notify()
                  }))
           }))))
           .child(group().child(self.toggle_setting("motion","Reduce interface motion",self.data.prefs.reduce_motion,|p|p.reduce_motion = !p.reduce_motion,cx)))
           .child(group().child(row().justify_between().child(caption("Panel widths"))
             .child(button("reset-columns").border_1().border_color(rgb(OUTLINE)).bg(rgb(WHITE)).child("Reset layout").on_click(cx.listener(|s,_,_,cx|{
                 s.data.video_width=None;s.data.sidebar_width=None;s.sidebar=true;s.save();cx.notify()
             }))))
             .child(hint("Drag the dividers to resize the chat and preview. Double-click a divider to reset it.")))
    }
    fn playback(&self, cx: &mut Context<Self>) -> Div {
        col()
            .gap_4()
            .child(heading("Playback"))
            .child(
                group()
                    .child(self.toggle_setting(
                        "cut-autoplay",
                        "Play cuts automatically",
                        !self.data.prefs.pause_cuts,
                        |p| p.pause_cuts = !p.pause_cuts,
                        cx,
                    ))
                    .child(hint(
                        "Start playback when you choose a suggested cut in chat.",
                    )),
            )
            .child(group().child(self.toggle_setting(
                "time-ruler",
                "Timeline time labels",
                !self.data.prefs.hide_ticks,
                |p| p.hide_ticks = !p.hide_ticks,
                cx,
            )))
    }
    fn search_results(&self, q: &str, cx: &mut Context<Self>) -> Div {
        let mut view = col().gap_2().child(heading("Search results"));
        let mut found = false;
        for (name, keywords, tab, p) in [
            (
                "Local storage",
                "cache media proxy analysis transcripts",
                Tab::Storage,
                None,
            ),
            (
                "Accent color and motion",
                "green blue violet orange yellow pink appearance",
                Tab::Appearance,
                None,
            ),
            (
                "Panel widths",
                "reset layout sidebar columns",
                Tab::Appearance,
                None,
            ),
            (
                "Playback and timeline",
                "play video autoplay cuts time labels",
                Tab::Playback,
                None,
            ),
            (
                "ChatGPT · Codex",
                "openai ai model agents usage limits subscription default",
                Tab::Ai,
                Some(Provider::Codex),
            ),
            (
                "Claude Code",
                "anthropic ai model agents usage limits subscription default",
                Tab::Ai,
                Some(Provider::Claude),
            ),
            (
                "Ollama",
                "api local model endpoint tokens",
                Tab::Endpoints,
                Some(Provider::Ollama),
            ),
            (
                "OpenAI API",
                "model compatible key url tokens endpoint",
                Tab::Endpoints,
                Some(Provider::Compatible),
            ),
        ] {
            if !format!("{name} {keywords}").to_lowercase().contains(q) {
                continue;
            }
            found = true;
            view = view.child(
                button(name)
                    .justify_between()
                    .h(px(42.))
                    .child(name)
                    .child(icon("chevron-right", 14., MUTED))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = p {
                            s.configure(p, cx)
                        } else {
                            s.change_tab(tab, cx)
                        }
                    })),
            )
        }
        view.when(!found, |v| v.child(hint("No matching settings.")))
    }
    pub(crate) fn settings_drawer(&self, p: Provider, cx: &mut Context<Self>) -> Div {
        let a = self.accent();
        let q = self.panel.search.read(cx).value().trim().to_lowercase();
        let tab = self.panel.tab;
        let header = row()
            .flex_shrink_0()
            .h(px(56.))
            .px(px(18.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(icon("settings", 18., MUTED))
            .child(heading("Settings"))
            .child(div().flex_1())
            .child(
                row()
                    .gap_2()
                    .w(px(232.))
                    .h(px(33.))
                    .px_2()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(OUTLINE))
                    .child(icon("search", 14., MUTED))
                    .child(div().flex_1().h(px(22.)).child(self.panel.search.clone())),
            )
            .child(tool("x").on_click(cx.listener(|s, _, w, cx| s.close_panel(w, cx))));
        let tabs = col()
            .w(px(168.))
            .h_full()
            .flex_shrink_0()
            .p(px(10.))
            .pt(px(18.))
            .gap_1()
            .border_r_1()
            .border_color(rgb(LINE))
            .bg(rgb(SOFT))
            .children(TABS.into_iter().map(|(t, name, glyph)| {
                let active = tab == t && q.is_empty();
                let color = if active { a.ink } else { MUTED };
                button(("settings-tab", t as usize))
                    .h(px(35.))
                    .px(px(11.))
                    .gap(px(9.))
                    .justify_start()
                    .when(active, |v| {
                        v.bg(rgb(a.tint))
                            .text_color(rgb(a.ink))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(icon(glyph, 15., color))
                    .child(name)
                    .on_click(cx.listener(move |s, _, _, cx| s.change_tab(t, cx)))
            }));
        let content = if !q.is_empty() {
            self.search_results(&q, cx)
        } else {
            match tab {
                Tab::Appearance => self.appearance(cx),
                Tab::Playback => self.playback(cx),
                Tab::Storage => self.storage_body(cx),
                _ => self.ai_body(p, cx),
            }
        };
        let body = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                col()
                    .id("settings-scroll")
                    .track_scroll(&self.panel.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(22.))
                    .child(content),
            )
            .when(
                q.is_empty() && matches!(tab, Tab::Ai | Tab::Endpoints),
                |v| v.child(self.footer(p, cx)),
            );
        let panel = col()
            .w(px(752.))
            .h_full()
            .bg(rgb(WHITE))
            .border_r_1()
            .border_color(rgb(LINE))
            .shadow_lg()
            .text_size(px(13.))
            .child(header)
            .child(row().flex_1().min_h_0().child(tabs).child(body));
        let view = if self.data.prefs.reduce_motion {
            panel.into_any_element()
        } else {
            panel
                .with_animation(
                    "drawer",
                    Animation::new(Duration::from_millis(175)),
                    |el, t| {
                        el.relative()
                            .left(px(-40. * (1. - t).powi(3)))
                            .opacity(0.7 + 0.3 * t)
                    },
                )
                .into_any_element()
        };
        row()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .top(px(44.))
            .occlude()
            .bg(rgba(0x12161516))
            .child(view)
            .child(
                div()
                    .id("dismiss-settings")
                    .flex_1()
                    .h_full()
                    .on_click(cx.listener(|s, _, w, cx| s.close_panel(w, cx))),
            )
    }
}
