use super::*;
use std::ops::Range;

pub struct Find {
    field: Entity<Input>,
    chat: Option<u64>,
    query: String,
    matches: Vec<(usize, Range<usize>)>,
    selected: usize,
    scroll: UniformListScrollHandle,
    flash: Option<(u64, usize, u64)>,
}

impl Find {
    pub fn new(cx: &mut Context<Studio>) -> Self {
        let field = cx.new(|cx| Input::new("Find in this chat", cx).single_line());
        cx.observe(&field, |s, field, cx| {
            let query = field.read(cx).value().trim().to_owned();
            if s.finding() && query != s.find.query {
                s.refresh_find(query, cx);
            }
        })
        .detach();
        Self {
            field,
            chat: None,
            query: String::new(),
            matches: vec![],
            selected: 0,
            scroll: UniformListScrollHandle::default(),
            flash: None,
        }
    }

    pub(super) fn highlighted(&self, (chat, i): (u64, usize)) -> bool {
        self.flash
            .is_some_and(|(id, index, _)| id == chat && index == i)
    }
}

// Store byte offsets only. Rows format their excerpt when scrolled into view.
fn search(chat: &Chat, query: &str) -> Vec<(usize, Range<usize>)> {
    let pattern = if query.is_empty() {
        None
    } else {
        let Ok(re) = regex::RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()
        else {
            return Vec::new();
        };
        Some(re)
    };
    chat.messages
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(i, (_, text, _))| {
            Some((
                i,
                match &pattern {
                    Some(re) => re.find(text)?.range(),
                    None => 0..0,
                },
            ))
        })
        .collect()
}

fn excerpt(text: &str, hit: Range<usize>) -> (String, Range<usize>) {
    let left = text.ceil_char_boundary(hit.start.saturating_sub(29));
    let right = text.floor_char_boundary((hit.start + 180).min(text.len()));
    let prefix = if left > 0 { "…" } else { "" };
    let start = prefix.len() + hit.start - left;
    let end = prefix.len() + hit.end.min(right) - left;
    let mut line = String::from(prefix);
    line.push_str(&text[left..right].replace(['\n', '\r', '\t'], " "));
    if right < text.len() {
        line.push('…')
    }
    (line, start..end)
}

fn history_position(count: usize, older: usize, index: usize) -> (usize, usize) {
    // The "Load older messages" button is also a scroll child.
    let older = older.max(count.saturating_sub(index + 32));
    let first = count.saturating_sub(40 + older);
    (older, index - first + usize::from(first > 0))
}

impl Studio {
    pub fn finding(&self) -> bool {
        self.find.chat == Some(self.chat().id)
    }

    pub fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some()
            || self.editor.dialog.is_some()
            || self.project_overlay_open()
            || self.theater
            || self.chat().messages.is_empty()
        {
            return;
        }
        self.panel.picker = None;
        self.panel.tip = None;
        self.find.chat = Some(self.chat().id);
        self.find
            .field
            .update(cx, |input, cx| input.set_value(String::new(), cx));
        self.refresh_find(String::new(), cx);
        self.find.field.focus_handle(cx).focus(w, cx);
    }

    pub fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.find.chat.take().is_none() {
            return false;
        }
        self.find.matches.clear();
        self.input.focus_handle(cx).focus(w, cx);
        cx.notify();
        true
    }

    fn refresh_find(&mut self, query: String, cx: &mut Context<Self>) {
        self.find.matches = search(self.chat(), &query);
        self.find.query = query;
        self.find.selected = 0;
        self.find.scroll = UniformListScrollHandle::default();
        cx.notify();
    }

    pub(super) fn update_find_results(&mut self) {
        if !self.finding() {
            return;
        }
        let selected = self.find.matches.get(self.find.selected).map(|(i, _)| *i);
        self.find.matches = search(self.chat(), &self.find.query);
        self.find.selected = self
            .find
            .matches
            .iter()
            .position(|(i, _)| Some(*i) == selected)
            .unwrap_or(0);
        if !self.find.matches.is_empty() {
            self.find
                .scroll
                .scroll_to_item(self.find.selected, ScrollStrategy::Nearest);
        }
    }

    fn step_find(&mut self, delta: isize, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let n = self.find.matches.len();
        if n == 0 {
            return;
        }
        self.find.selected = (self.find.selected as isize + delta).rem_euclid(n as isize) as usize;
        self.find
            .scroll
            .scroll_to_item(self.find.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn choose_find(&mut self, row: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(&(index, _)) = self.find.matches.get(row) else {
            return;
        };
        if !self.finding() || index >= self.chat().messages.len() {
            return;
        }
        let (older, child) = history_position(self.chat().messages.len(), self.editor.older, index);
        self.editor.older = older;
        self.close_find(w, cx);
        self.scroll.scroll_to_top_of_item(child);
        let tag = (self.chat().id, index, next_id());
        self.find.flash = Some(tag);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1900))
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.find.flash == Some(tag) {
                    s.find.flash = None;
                    cx.notify()
                }
            });
        })
        .detach();
    }

    fn find_result(&self, row_index: usize, cx: &mut Context<Self>) -> Div {
        let Some((index, range)) = self.find.matches.get(row_index) else {
            return div();
        };
        let chat = self.chat();
        let Some((user, text, _)) = chat.messages.get(*index) else {
            return div();
        };
        let sender = if *user {
            "You"
        } else {
            chat.authors
                .get(index)
                .copied()
                .map(provider)
                .unwrap_or("Assistant")
        };
        let (sample, mark) = excerpt(text, range.clone());
        let selected = self.find.selected == row_index;
        let style = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            background_color: Some(rgb(0xdedfe0).into()),
            ..Default::default()
        };
        let spans = (!mark.is_empty()).then_some((mark, style));
        div().h(px(60.)).px_2().child(
            base_button(("find-hit", row_index))
                .h(px(58.))
                .w_full()
                .px_3()
                .justify_start()
                .when_else(
                    selected,
                    |d| d.bg(rgb(0xeeeeef)),
                    |d| d.hover(|d| d.bg(rgb(PAPER))),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            row()
                                .gap_2()
                                .child(bold().text_size(px(12.)).child(sender))
                                .child(muted().child(format!("#{}", index + 1))),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(14.))
                                .child(StyledText::new(sample).with_highlights(spans)),
                        ),
                )
                .when(selected, |d| d.child(icon("arrow-right", 15., MUTED)))
                .on_click(cx.listener(move |s, _, w, cx| s.choose_find(row_index, w, cx))),
        )
    }

    pub fn find_panel(&self, cx: &mut Context<Self>) -> Div {
        let count = self.find.matches.len();
        let label = if self.find.query.is_empty() {
            "Recent messages".into()
        } else if count == 1 {
            "1 result".into()
        } else {
            format!("{count} results")
        };
        let panel = col()
            .w(px(500.))
            .bg(rgb(WHITE))
            .rounded_2xl()
            .shadow_xl()
            .border_1()
            .border_color(rgb(LINE))
            .occlude()
            .capture_action(cx.listener(|s, _: &input::Up, _, cx| s.step_find(-1, cx)))
            .capture_action(cx.listener(|s, _: &input::Down, _, cx| s.step_find(1, cx)))
            .capture_action(cx.listener(|s, _: &input::SendInput, w, cx| {
                cx.stop_propagation();
                s.choose_find(s.find.selected, w, cx);
            }))
            .child(
                row()
                    .h(px(56.))
                    .pl_4()
                    .pr_3()
                    .gap_3()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(icon("search", 17., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.))
                            .text_size(px(16.))
                            .child(self.find.field.clone()),
                    )
                    .child(
                        button("close-find")
                            .h(px(26.))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child("Esc")
                            .on_click(cx.listener(|s, _, w, cx| {
                                s.close_find(w, cx);
                            })),
                    ),
            )
            .child(
                row()
                    .px_5()
                    .py_2()
                    .gap_2()
                    .child(muted().child(label))
                    .child(div().flex_1())
                    .child(
                        muted()
                            .truncate()
                            .max_w(px(255.))
                            .child(self.chat().name.clone()),
                    ),
            )
            .when_else(
                count == 0,
                |d| {
                    d.child(
                        col()
                            .items_center()
                            .py_8()
                            .gap_1()
                            .child(bold().child("No matching messages"))
                            .child(muted().child("Try a shorter word or phrase.")),
                    )
                },
                |d| {
                    d.child(
                        uniform_list(
                            "find-results",
                            count,
                            cx.processor(|s, range: Range<usize>, _, cx| {
                                range.map(|i| s.find_result(i, cx)).collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(&self.find.scroll)
                        .h(px((count.min(5) * 60) as f32)),
                    )
                },
            )
            .child(
                row()
                    .px_5()
                    .mt_2()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(muted().child("↑ ↓  Navigate      Enter  Jump to message")),
            );
        let panel = if self.motion() {
            panel
                .with_animation(
                    "open-find",
                    Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                    |d, t| d.opacity(0.3 + 0.7 * t).relative().top(px((1. - t) * 7.)),
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        };
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .occlude()
            .bg(rgba(0x10131640))
            .child(
                div()
                    .id("find-backdrop")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.close_find(w, cx);
                    })),
            )
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{Chat, excerpt, history_position, search};
    #[test]
    fn search_is_literal_and_unicode_aware() {
        let mut c = Chat::default();
        c.messages.push((true, "Été [a]".into(), None));
        c.messages.push((false, "Été A".into(), None));
        assert_eq!(search(&c, "[a]").len(), 1);
        assert_eq!(search(&c, "été")[0].0, 1);
        let text = format!("{}\nÉté [a]", "𐍈".repeat(40));
        let (sample, mark) = excerpt(&text, text.find('É').unwrap()..text.len());
        assert_eq!(&sample[mark], "Été [a]");
    }
    #[test]
    fn older_button_is_counted_only_while_visible() {
        assert_eq!(history_position(35, 0, 4), (0, 4));
        assert_eq!(history_position(100, 0, 92), (0, 33));
        assert_eq!(history_position(100, 0, 30), (38, 9));
        assert_eq!(history_position(100, 0, 0), (68, 0));
    }
}
