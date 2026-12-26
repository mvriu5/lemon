use super::*;

fn percent(n: f64) -> String {
    format!("{}%", n.clamp(0., 100.) as usize)
}
fn color(n: f64, normal: u32) -> u32 {
    if n >= 95. {
        RED
    } else if n >= 80. {
        0xaf6b00
    } else {
        normal
    }
}
fn arc(half: Option<usize>, percent: f64, ink: u32) -> Svg {
    let fraction = percent.clamp(0., 100.) / 100.;
    let shape = if let Some(i) = half {
        let dir = if i == 0 { -1. } else { 1. };
        let point = |t: f64| {
            let radians = 0.11 + (std::f64::consts::PI - 0.22) * t;
            format!(
                "{:.3} {:.3}",
                12. + dir * 9.5 * radians.sin(),
                12. + 9.5 * radians.cos()
            )
        };
        format!(
            r#"<path d="M{} A9.5 9.5 0 0 {} {}"/>"#,
            point(0.),
            1 - i,
            point(fraction)
        )
    } else {
        let circumference = std::f64::consts::TAU * 9.5;
        format!(
            r#"<circle cx="12" cy="12" r="9.5" transform="rotate(-90 12 12)" stroke-dasharray="{} {}"/>"#,
            fraction * circumference,
            circumference
        )
    };
    svg().absolute().left_0().top_0().size(px(27.)).text_color(rgb(ink)).data(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="3.2">{shape}</svg>"#).as_bytes())
}
fn meter(p: Provider, windows: usage::Usage, accent: Accent) -> Div {
    let mut ring = row()
        .relative()
        .size(px(27.))
        .justify_center()
        .flex_shrink_0()
        .child(mark(p, 14.));
    let single = windows.iter().flatten().count() == 1;
    for (i, item) in windows.into_iter().enumerate() {
        if single && item.is_none() {
            continue;
        }
        let half = (!single).then_some(i);
        ring = ring.child(arc(half, 100., 0xe1e4e4));
        if let Some(w) = item
            && w.used > 0.
        {
            let ink = if i == 0 { accent.base } else { 0x549bf4 };
            ring = ring.child(arc(half, w.used, color(w.used, ink)));
        }
    }
    ring
}
fn grid(index: usize, used: f64, ink: u32, animated: bool) -> AnyElement {
    let count = used.clamp(0., 100.) as usize;
    let paint = move |el: Div, t: f32| {
        el.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for i in 0..100 {
                        let x = (i % 10) as f32;
                        let y = (i / 10) as f32;
                        let phase = ((t - (x + y) * 0.032) / 0.41).clamp(0., 1.);
                        let side = if i < count { 2. + 2. * phase } else { 4. };
                        let corner = bounds.origin
                            + point(px(x * 6. + (4. - side) / 2.), px(y * 6. + (4. - side) / 2.));
                        let rect = Bounds::new(corner, size(px(side), px(side)));
                        let c = if i < count && phase > 0. {
                            ink
                        } else {
                            0xe3e5e7
                        };
                        window.paint_quad(fill(rect, rgb(c)).corner_radii(px(1.)));
                    }
                },
            )
            .size_full(),
        )
    };
    let base = div().size(px(58.)).flex_shrink_0();
    if animated {
        base.with_animation(
            ("limit-grid", index),
            Animation::new(Duration::from_millis(560)),
            paint,
        )
        .into_any_element()
    } else {
        paint(base, 1.).into_any_element()
    }
}
impl Studio {
    pub(super) fn summary(&self, p: Provider) -> Div {
        let mut view = row().gap(px(7.));
        let a = self.account(p);
        if !self.enabled(p) {
            return view;
        }
        if !CLI.contains(&p) {
            return view.child(hint(self.session_info(p)));
        }
        if a.windows.iter().all(Option::is_none) {
            return view.child(hint(if a.pending {
                "Loading…"
            } else {
                "Unavailable"
            }));
        }
        for (w, label) in a.windows.into_iter().zip(["5h", "7d"]) {
            if let Some(w) = w {
                view = view.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(color(w.used, 0x5d646a)))
                        .child(format!("{label} {}", percent(w.used))),
                );
            }
        }
        view
    }
    fn session_info(&self, p: Provider) -> String {
        let a = self.account(p);
        match a.tokens {
            Some(n) => format!("{n}{} tokens", if a.missing_counts { "+" } else { "" }),
            None if p == Provider::Offline && a.queries == 1 => "1 local edit".into(),
            None if p == Provider::Offline => format!("{} local edits", a.queries),
            None if a.queries == 1 => "1 request".into(),
            None => format!("{} requests", a.queries),
        }
    }
    pub(super) fn grids(&self, p: Provider, horizontal: bool) -> Div {
        let a = self.account(p);
        let mut view = if horizontal {
            row().gap_4()
        } else {
            col().gap_3()
        };
        if !CLI.contains(&p) {
            return view.child(hint(format!(
                "{} this session. No subscription limit reported.",
                self.session_info(p)
            )));
        }
        if a.windows.iter().all(Option::is_none) {
            return view.child(hint(if a.pending {
                "Loading usage…"
            } else {
                "Usage unavailable. Check the CLI sign-in and connection."
            }));
        }
        for (i, item) in a.windows.iter().enumerate() {
            let Some(w) = item else { continue };
            let mut details = col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(bold().text_size(px(13.)).child(["5 hours", "Weekly"][i]));
            if let Some(reset) = w.reset {
                let time = reset.to_zoned(jiff::tz::TimeZone::system());
                details = details.child(hint(format!(
                    "Resets {}",
                    time.strftime(if horizontal {
                        "%a %d %b, %H:%M"
                    } else {
                        "%a, %H:%M"
                    })
                )))
            }
            if !horizontal && i == 1 && a.windows[0].is_some() {
                view = view.child(div().h(px(1.)).bg(rgb(LINE)))
            }
            view = view.child(
                row()
                    .gap(px(10.))
                    .when(horizontal, |v| v.flex_1().min_w_0())
                    .child(grid(
                        i,
                        w.used,
                        color(w.used, self.accent().base),
                        !self.data.prefs.reduce_motion,
                    ))
                    .child(details)
                    .child(
                        col()
                            .items_end()
                            .child(
                                bold()
                                    .text_size(px(20.))
                                    .line_height(px(24.))
                                    .text_color(rgb(color(w.used, INK)))
                                    .child(percent(w.used)),
                            )
                            .child(hint("used")),
                    ),
            )
        }
        view
    }
    fn shown_providers(&self) -> Vec<Provider> {
        let current = self.active_config().provider;
        let mut providers: Vec<_> = CLI.into_iter().filter(|p| self.enabled(*p)).collect();
        if !CLI.contains(&current) {
            providers.push(current)
        }
        providers
    }
    fn meter_button(&self, p: Provider, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let a = self.account(p);
        let connected = self.enabled(p);
        let view = button(("usage", p as usize))
            .justify_start()
            .px_1()
            .gap_2()
            .h(px(if compact { 32. } else { 48. }))
            .child(meter(p, a.windows, self.accent()));
        let view = if compact {
            view.child(hint(provider(p))).child(self.summary(p))
        } else {
            view.w_full().child(
                col()
                    .min_w_0()
                    .child(bold().text_size(px(12.)).child(provider(p)))
                    .child(self.summary(p)),
            )
        };
        view.on_hover(cx.listener(move |s, over: &bool, _, cx| {
            if *over && s.settings.is_none() && s.panel.picker.is_none() {
                s.panel.tip = Some(p)
            } else if s.panel.tip == Some(p) {
                s.panel.tip = None
            }
            cx.notify()
        }))
        .on_click(cx.listener(move |s, _, _, cx| {
            if connected && p != Provider::Offline {
                s.configure(p, cx)
            } else {
                s.open_settings(cx)
            }
        }))
    }
    pub(crate) fn usage_footer(&self, _width: f32, cx: &mut Context<Self>) -> Div {
        col()
            .flex_shrink_0()
            .pt_2()
            .pb_1()
            .mt_2()
            .border_t_1()
            .border_color(rgb(LINE))
            .children(
                self.shown_providers()
                    .into_iter()
                    .map(|p| self.meter_button(p, false, cx)),
            )
    }
    pub(crate) fn compact_usage(&self, cx: &mut Context<Self>) -> Div {
        row()
            .w_full()
            .flex_shrink_0()
            .h(px(38.))
            .gap_3()
            .px_3()
            .border_t_1()
            .border_color(rgb(LINE))
            .children(
                self.shown_providers()
                    .into_iter()
                    .map(|p| self.meter_button(p, true, cx)),
            )
            .child(div().flex_1())
            .child(tool("settings").on_click(cx.listener(|s, _, _, cx| s.open_settings(cx))))
    }
    pub(crate) fn usage_tip(&self, p: Provider, side: f32) -> Div {
        col()
            .absolute()
            .left(px(if side > 0. { side + 6. } else { 12. }))
            .bottom(px(46.))
            .w(px(286.))
            .p(px(14.))
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(OUTLINE))
            .shadow_lg()
            .bg(rgb(WHITE))
            .child(
                row()
                    .gap_2()
                    .child(mark(p, 16.))
                    .child(caption(if p == Provider::Codex {
                        "OpenAI · Codex"
                    } else {
                        service(p)
                    })),
            )
            .child(self.grids(p, false))
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn usage_never_rounds_up_to_exhaustion() {
    assert_eq!(percent(99.9), "99%");
    assert_eq!(color(95., INK), RED);
    assert_eq!(percent(0.), "0%");
}
