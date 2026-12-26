//! Keep real text offsets for copy, search, IME and the agent. Only presentation changes.
use crate::{Studio, formatted, ui::*};
use gpui::{prelude::*, *};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

#[derive(Debug, PartialEq)]
pub struct Mark {
    pub span: Range<usize>,
    pub start: f64,
    pub end: Option<f64>,
}
fn seconds(value: &str) -> Option<f64> {
    let mut fields = value.split(':');
    let first = fields.next()?.parse::<f64>().ok()?;
    fields.try_fold(first, |total, s| {
        let n = s.replace(',', ".").parse::<f64>().ok()?;
        (n < 60.).then_some(total * 60. + n)
    })
}
pub fn marks(text: &str) -> Vec<Mark> {
    if !text.contains('@') {
        return vec![];
    }
    static TIMES: LazyLock<Regex> = LazyLock::new(|| {
        let t = r"[0-9]{1,5}(?::[0-9]{2}){1,2}(?:[.,][0-9]{1,3})?";
        Regex::new(&format!(r"@ ?({t})(?: *[–—-] *@?({t}))?")).unwrap()
    });
    TIMES
        .captures_iter(text)
        .filter_map(|m| {
            let span = m.get(0)?.range();
            if text[..span.start].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                || text[span.end..]
                    .starts_with(|c: char| c.is_alphanumeric() || c == ':' || c == '_')
            {
                return None;
            }
            let start = seconds(&m[1])?;
            let end = if let Some(value) = m.get(2) {
                Some(seconds(value.as_str())?)
            } else {
                None
            };
            if end.is_some_and(|v| v <= start) {
                return None;
            }
            Some(Mark { span, start, end })
        })
        .collect()
}
impl Studio {
    pub fn user_text(&self, key: (u64, usize), msg: &str, cx: &mut Context<Self>) -> AnyElement {
        if !msg.contains('@') || marks(msg).is_empty() {
            return formatted::plain(key, msg).into_any_element();
        }
        let mut block = col();
        let mut id = 0usize;
        for line in msg.split('\n') {
            let mut body = row().flex_wrap().min_h(px(23.)).min_w_0().max_w_full();
            let mut at = 0;
            for mark in marks(line) {
                body = body.children(
                    line[at..mark.span.start]
                        .split_inclusive(char::is_whitespace)
                        .map(|t| div().max_w_full().child(t.to_owned())),
                );
                let (a, b) = (mark.start, mark.end);
                let label = line[mark.span.clone()].to_owned();
                let valid =
                    a <= self.length && self.length > 0. && b.is_none_or(|v| v <= self.length);
                body = body.child(
                    row()
                        .id(("timestamp", id))
                        .flex_shrink_0()
                        .gap_1()
                        .px_1()
                        .mx(px(1.))
                        .h(px(21.))
                        .bg(rgb(0xe2e6ec))
                        .rounded_md()
                        .text_color(rgb(0x39475b))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(icon("clock-3", 12., 0x526076))
                        .child(label)
                        .when(valid, |v| {
                            v.cursor_pointer()
                                .hover(|d| d.bg(rgb(0xd2dae5)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if a > s.length || b.is_some_and(|v| v > s.length) {
                                        return;
                                    }
                                    if let Some(end) = b {
                                        s.current().trim = Some((a, end))
                                    }
                                    s.seek(a, cx)
                                }))
                        }),
                );
                id += 1;
                at = mark.span.end;
            }
            body = body.children(
                line[at..]
                    .split_inclusive(char::is_whitespace)
                    .map(|t| div().max_w_full().child(t.to_owned())),
            );
            block = block.child(body);
        }
        block.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::marks;
    #[test]
    fn unicode_offsets_and_ranges() {
        let text = "🍋 Schnitt @1:04,5 und @00:07.1–00:10.3\n@1:23:45.";
        let result = marks(text);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].start, 64.5);
        assert_eq!(&text[result[1].span.clone()], "@00:07.1–00:10.3");
        assert_eq!(result[1].end, Some(10.3));
        assert_eq!(result[2].start, 5025.);
    }
    #[test]
    fn media_mentions_and_incomplete_input_stay_plain() {
        assert!(
            marks("mail@12:34 @1 @2 @00: @4:4 @00:60 @01:30fps @0:01.1234 @00:40–00:20").is_empty()
        );
        assert_eq!(marks("(@ 00:08), @00:12 - @00:16")[1].end, Some(16.));
    }
}
