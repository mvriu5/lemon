//! Render agent Markdown directly into GPUI text runs. No HTML engine or
//! remote assets. Only confirmed web links can leave the application.
use gpui::{prelude::*, *};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

type Span = Range<usize>;

#[derive(Default)]
enum Kind {
    #[default]
    Paragraph,
    Heading(u8),
    Code(SharedString),
    Rule,
}

#[derive(Default)]
struct Block {
    kind: Kind,
    marker: Option<SharedString>,
    indent: usize,
    quote: bool,
    text: SharedString,
    highlights: Vec<(Span, HighlightStyle)>,
    mono: Vec<(Span, SharedString)>,
    links: Vec<(Span, SharedString)>,
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    current: Block,
    text: String,
    lists: Vec<Option<u64>>,
    quote_depth: usize,
    strong: usize,
    italic: usize,
    strike: usize,
    link: Option<(usize, SharedString)>,
}

// Explicit schemes only. The browser sees the same normalized address as
// the confirmation dialog, including punycode for non-ASCII domain names.
fn web_url(raw: &str) -> Option<SharedString> {
    if raw.len() > 2048
        || raw.contains(['\\', '\r', '\n', '\t'])
        || !(raw.starts_with("https://") || raw.starts_with("http://"))
    {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    if url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url.to_string().into())
}

impl Builder {
    fn finish(&mut self) {
        let mut block = std::mem::take(&mut self.current);
        if self.text.is_empty() && matches!(block.kind, Kind::Paragraph) {
            return;
        }
        if matches!(block.kind, Kind::Code(_)) && self.text.ends_with('\n') {
            self.text.pop();
        }
        block.indent = self.lists.len().min(4);
        block.quote = self.quote_depth > 0;
        block.text = std::mem::take(&mut self.text).into();
        self.blocks.push(block);
    }

    fn push(&mut self, text: &str, mono: bool) {
        if text.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        if matches!(self.current.kind, Kind::Code(_)) {
            return;
        }
        let range = start..self.text.len();
        let mut style = HighlightStyle::default();
        if self.strong > 0 {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if self.italic > 0 {
            style.font_style = Some(FontStyle::Italic);
        }
        if self.strike > 0 {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            });
        }
        if mono {
            style.background_color = Some(rgb(0xeff1ef).into());
            style.color = Some(rgb(0x344c46).into());
            self.current.mono.push((range.clone(), "Consolas".into()));
        }
        if self.link.is_some() {
            style.color = Some(rgb(0x2263ab).into());
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            });
        }
        if style != HighlightStyle::default() {
            self.current.highlights.push((range, style));
        }
    }

    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                self.finish();
                self.current.kind = Kind::Heading(level as u8);
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                self.finish();
                let label = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(26)
                        .collect::<String>(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.current.kind = Kind::Code(label.into());
            }
            Event::Start(Tag::BlockQuote(_)) => {
                self.finish();
                self.quote_depth += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.finish();
                self.quote_depth -= 1;
            }
            Event::Start(Tag::List(first)) => {
                self.finish();
                self.lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                self.finish();
                self.lists.pop();
            }
            Event::Start(Tag::Item) => {
                self.finish();
                self.current.marker = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let marker = format!("{n}.");
                        *n = n.saturating_add(1);
                        marker.into()
                    }
                    _ => "•".into(),
                });
            }
            Event::TaskListMarker(done) => {
                self.current.marker = Some(if done { "✓" } else { "□" }.into())
            }
            Event::Start(Tag::Strong) => self.strong += 1,
            Event::End(TagEnd::Strong) => self.strong -= 1,
            Event::Start(Tag::Emphasis) => self.italic += 1,
            Event::End(TagEnd::Emphasis) => self.italic -= 1,
            Event::Start(Tag::Strikethrough) => self.strike += 1,
            Event::End(TagEnd::Strikethrough) => self.strike -= 1,
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.link = web_url(&dest_url).map(|url| (self.text.len(), url));
            }
            Event::End(TagEnd::Link) => {
                if let Some((start, url)) = self.link.take()
                    && start < self.text.len()
                {
                    self.current.links.push((start..self.text.len(), url));
                }
            }
            Event::Rule => {
                self.finish();
                self.current.kind = Kind::Rule;
                self.finish();
            }
            Event::End(
                TagEnd::Heading(_)
                | TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock,
            ) => self.finish(),
            Event::Text(text) | Event::InlineHtml(text) | Event::Html(text) => {
                self.push(&text, false)
            }
            Event::Code(text) => self.push(&text, true),
            Event::HardBreak | Event::SoftBreak => self.push("\n", false),
            _ => {}
        }
    }
}

fn parse(text: &str) -> Vec<Block> {
    let mut doc = Builder::default();
    for event in Parser::new_ext(
        text,
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    ) {
        doc.event(event);
    }
    doc.finish();
    doc.blocks
}

// The window redraws during playback. Look up messages by stable chat ID
// and position, then compare content in case this slot was edited/reused.
// Parsing and SharedString allocation are independent of the pane width.
type Key = (u64, usize);
struct Entry {
    source: SharedString,
    blocks: Rc<Vec<Block>>,
    rich: bool,
    used: u64,
    cost: usize,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Key, Entry>,
    clock: u64,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: Key, text: &str, rich: bool) -> Rc<Vec<Block>> {
        self.clock += 1;
        if let Some(entry) = self.entries.get_mut(&key)
            && entry.rich == rich
            && &*entry.source == text
        {
            entry.used = self.clock;
            return entry.blocks.clone();
        }
        let source = SharedString::new(text);
        let doc = Rc::new(if rich {
            parse(text)
        } else {
            vec![Block {
                text: source.clone(),
                ..Default::default()
            }]
        });
        let cost = text.len()
            + doc
                .iter()
                .map(|b| {
                    std::mem::size_of::<Block>()
                        + b.text.len()
                        + std::mem::size_of_val(b.highlights.as_slice())
                        + std::mem::size_of_val(b.mono.as_slice())
                        + std::mem::size_of_val(b.links.as_slice())
                        + b.links.iter().map(|(_, url)| url.len()).sum::<usize>()
                })
                .sum::<usize>();
        if let Some(old) = self.entries.remove(&key) {
            self.bytes -= old.cost;
        }
        const LIMIT: usize = 8 * 1024 * 1024;
        if cost > LIMIT {
            return doc;
        }
        while self.entries.len() >= 256 || self.bytes + cost > LIMIT {
            let oldest = *self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .unwrap()
                .0;
            self.bytes -= self.entries.remove(&oldest).unwrap().cost;
        }
        self.entries.insert(
            key,
            Entry {
                source,
                blocks: doc.clone(),
                rich,
                used: self.clock,
                cost,
            },
        );
        self.bytes += cost;
        doc
    }
}

thread_local! { static CACHE: RefCell<Cache> = RefCell::new(Cache::default()); }

impl Block {
    fn body(&self, index: usize) -> AnyElement {
        if self.highlights.is_empty() && self.links.is_empty() {
            return self.text.clone().into_any_element();
        }
        let text = StyledText::new(self.text.clone())
            .with_highlights(self.highlights.iter().cloned())
            .with_font_family_overrides(self.mono.iter().cloned());
        if self.links.is_empty() {
            return text.into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = self.links.iter().cloned().unzip();
        InteractiveText::new(("markdown-link", index), text)
            .on_click(ranges, move |i, window, cx| {
                let url = urls[i].clone();
                let choice = window.prompt(
                    PromptLevel::Info,
                    "Open in your browser?",
                    Some(&url),
                    &[PromptButton::ok("Open"), PromptButton::cancel("Cancel")],
                    cx,
                );
                cx.spawn(async move |cx| {
                    if choice.await == Ok(0) {
                        cx.update(|cx| cx.open_url(&url))
                    }
                })
                .detach();
            })
            .into_any_element()
    }

    fn render(
        &self,
        index: usize,
        copy: &mut impl FnMut(usize, SharedString) -> AnyElement,
    ) -> Div {
        if matches!(self.kind, Kind::Rule) {
            return div().w_full().h(px(1.)).my_2().bg(rgb(0xe2e4e1));
        }
        let mut body = div().flex_1().min_w_0().whitespace_normal();
        match &self.kind {
            Kind::Heading(level) => {
                let size = match level {
                    1 => 20.,
                    2 => 18.,
                    _ => 16.,
                };
                body = body
                    .text_size(px(size))
                    .line_height(px(size + 7.))
                    .font_weight(FontWeight::SEMIBOLD);
            }
            Kind::Code(label) => {
                body =
                    body.flex()
                        .flex_col()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(0xe4e6e4))
                        .bg(rgb(0xf7f8f7))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .pl_3()
                                .pr_1()
                                .h(px(33.))
                                .gap_1()
                                .text_size(px(12.))
                                .line_height(px(19.))
                                .text_color(rgb(0x626761))
                                .border_b_1()
                                .border_color(rgb(0xe4e6e4))
                                .child(div().flex_1().min_w_0().truncate().child(
                                    if label.is_empty() {
                                        "Code".into()
                                    } else {
                                        label.clone()
                                    },
                                ))
                                .child(copy(index, self.text.clone())),
                        )
                        .child(
                            div()
                                .p_3()
                                .w_full()
                                .min_w_0()
                                .font_family("Consolas")
                                .text_size(px(13.))
                                .line_height(px(20.))
                                .child(self.text.clone()),
                        );
            }
            _ => {}
        }
        if !matches!(self.kind, Kind::Code(_)) {
            body = body.child(self.body(index));
        }
        div()
            .flex()
            .items_start()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .when(index > 0, |d| {
                d.mt(px(if self.indent > 0 {
                    3.
                } else if matches!(self.kind, Kind::Heading(_)) {
                    15.
                } else {
                    9.
                }))
            })
            .when(self.quote, |d| {
                d.border_l_2()
                    .border_color(rgb(0xc7ccc8))
                    .pl_3()
                    .text_color(rgb(0x565e59))
            })
            .when(self.indent > 0, |d| {
                let width = self.marker.as_ref().map_or(22., |s| {
                    (s.chars().count() as f32 * 7. + 6.).clamp(22., 76.)
                });
                d.pl(px((self.indent - 1) as f32 * 15.)).child(
                    div()
                        .w(px(width))
                        .flex_shrink_0()
                        .text_color(rgb(0x707671))
                        .child(self.marker.clone().unwrap_or_default()),
                )
            })
            .child(body)
    }
}

pub fn plain(key: Key, text: &str) -> SharedString {
    CACHE.with_borrow_mut(|cache| cache.get(key, text, false)[0].text.clone())
}

pub fn message(
    key: Key,
    text: &str,
    width: f32,
    mut copy: impl FnMut(usize, SharedString) -> AnyElement,
) -> Div {
    let doc = CACHE.with_borrow_mut(|cache| cache.get(key, text, true));
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .w(px(width.max(1.)))
        .whitespace_normal()
        .text_size(px(15.))
        .line_height(px(23.))
        .children(doc.iter().enumerate().map(|(i, b)| b.render(i, &mut copy)))
}

#[cfg(test)]
mod tests {
    use super::{Cache, Kind, parse, web_url};
    use std::rc::Rc;

    #[test]
    fn nested_utf8_spans_are_disjoint_and_code_is_literal() {
        let doc = parse("## Straße ✂️\n\n**Grüße *Welt*** and `*代码*`");
        assert!(matches!(doc[0].kind, Kind::Heading(2)));
        let b = &doc[1];
        assert_eq!(&*b.text, "Grüße Welt and *代码*");
        assert_eq!(&b.text[b.mono[0].0.clone()], "*代码*");
        let mut end = 0;
        for (span, _) in &b.highlights {
            assert!(span.start >= end);
            assert!(b.text.get(span.clone()).is_some());
            end = span.end;
        }
        assert!(
            b.highlights
                .iter()
                .any(|(_, s)| s.font_weight.is_some() && s.font_style.is_some())
        );
    }

    #[test]
    fn lists_and_fences_preserve_structure() {
        let doc =
            parse("3. Alpha\n4. Beta\n   - [x] Clip\n\n> Review\n\n```rust\nlet x = **v;\n```");
        assert_eq!(doc[0].marker.as_deref(), Some("3."));
        assert_eq!(doc[1].marker.as_deref(), Some("4."));
        assert_eq!(doc[2].indent, 2);
        assert_eq!(doc[2].marker.as_deref(), Some("✓"));
        assert!(doc[3].quote);
        assert!(matches!(&doc[4].kind,Kind::Code(s) if &**s=="rust"));
        assert_eq!(&*doc[4].text, "let x = **v;");
    }

    #[test]
    fn only_explicit_web_destinations_are_interactive() {
        for target in [
            "file:///tmp/clip",
            "data:text/html,bad",
            "javascript:alert",
            "//host/a",
            "https://person:pass@example.org/",
            "https://example.org\\path",
            "https://",
        ] {
            assert!(web_url(target).is_none());
        }
        let doc = parse(
            "![Poster](https://example.org/p.png) [No](file:///tmp) [**Docs**](https://example.org)",
        );
        let b = &doc[0];
        assert_eq!(b.links.len(), 1);
        assert_eq!(&b.text[b.links[0].0.clone()], "Docs");
        assert_eq!(&*b.links[0].1, "https://example.org/");
    }

    #[test]
    fn parsing_is_reused_and_cache_is_bounded() {
        let mut cache = Cache::default();
        let a = cache.get((9, 0), "**Hello**", true);
        assert!(Rc::ptr_eq(&a, &cache.get((9, 0), "**Hello**", true)));
        for i in 0..300 {
            cache.get((1, i), &format!("Message {i}"), true);
        }
        assert_eq!(cache.entries.len(), 256);
        assert!(!Rc::ptr_eq(&a, &cache.get((9, 0), "**Hello**", true)));
    }
    #[test]
    fn edited_reused_and_cross_chat_slots_are_isolated() {
        let mut c = Cache::default();
        let doc = c.get((1, 0), "**One**", true);
        assert_eq!(&*doc[0].text, "One");
        assert_eq!(&*c.get((2, 0), "Two", true)[0].text, "Two");
        assert!(Rc::ptr_eq(&doc, &c.get((1, 0), "**One**", true)));
        assert_eq!(&*c.get((1, 0), "**One**", false)[0].text, "**One**");
        assert_eq!(&*c.get((1, 0), "Edited", true)[0].text, "Edited");
        assert_eq!(c.entries.len(), 2);
    }
}
