//! Tiny declarative editing language. Only describe proposals here. The editor
//! must still validate each operation against the actual clips and user choices.
use super::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Step {
    Layer(Box<crate::direction::Direction>),
    Keep(f64, f64),
    Remove(f64, f64),
    Split(f64),
    Seek(f64),
    Title(String),
    Captions,
    RemoveSilence,
    Append(usize),
    Use(usize),
    Style(usize),
    Note(f64, f64, String),
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub text: String,
    pub tokens: Option<u64>,
    pub steps: Vec<Step>,
}

pub(super) const INSTRUCTIONS: &str = r#"You are Lemon, a video editing assistant. Reply in the user's language with a concise answer or explanation of the proposed edits. No tools or external actions. The user reviews edits before applying. Never say you already made them.
Only for explicit editing requests, append an ordered plan AFTER your answer. Use one command per line, no code fence, up to 48 steps. Use exactly this syntax:
[[use 1]] start with library item @1, replacing the current edit
[[append 2]] append item @2
[[keep 1 9.5]] keep only a time range
[[remove 2 4]] cut out a range and join what remains
[[split 1]] split a clip at a timestamp
[[remove_silence]] remove detected speech pauses
[[captions]] add captions from speech
[[title Morning light]] set opening title to the supplied text
[[style 2]] choose look 0 natural, 1 warm, 2 cool, 3 film
[[note 1 2.5 Tighten intro]] attach a note to a range
[[seek 1]] move the playhead.
[[layer {"kind":"text","at":0,"duration":2,"text":"Hello","color":"FFEE77","animation":"slide","x":0.5,"y":0.75,"scale":0.4}]] add timed text. kind shape for rectangle, image for project picture, music for project sound, overlay for project video. For image/music use index from File list, overlay uses library @ number. Use only listed assets. Always include at and duration in seconds within the cut.
[[layer {"kind":"clip","index":1,"volume":0.8,"brightness":0.1,"keyframes":[{"at":0,"zoom":1},{"at":1,"zoom":1.3}]}]] modify existing timeline clip by 1-based sequence index. Keyframes are seconds within that clip, strictly ascending, zoom 0.05..8.
Layer JSON optional fields: x/y normalized centers 0..1, scale 0.02..4, rotation degrees, opacity 0..1, mask none/circle/rounded, animation none/fade/slide/bounce for graphics, color six hex digits, volume 0..1, fade_in/fade_out seconds, brightness -1..1, contrast and saturation 0..2. No paths or extra keys.
Times are absolute seconds on the CURRENT timeline AFTER preceding commands. Use existing library numbers only. Remove multiple original time ranges from last to first. Do not guess timings after removing silence. Do not replace the timeline unless asked. Do not suggest edits for ordinary questions or quote any [[...]] commands in your explanation."#;

const MAX_STEPS: usize = 48;
const UNKNOWN: f64 = f64::MAX;

fn parse_time(s: &str) -> Option<f64> {
    let n = s
        .trim_end_matches('s')
        .split(':')
        .try_fold(0., |sum, part| {
            let v = part.replace(',', ".").parse::<f64>().ok()?;
            (v.is_finite() && v >= 0.).then_some(sum * 60. + v)
        })?;
    (n <= 31_536_000.).then_some(n)
}

fn label(s: &str) -> Option<String> {
    let text = s.trim().trim_matches(['"', '“', '”', '„', '«', '»']).trim();
    if text.is_empty() || text.chars().count() > 1024 || text.chars().any(char::is_control) {
        return None;
    }
    Some(text.to_owned())
}

fn command(line: &str) -> Option<Step> {
    let inner = line.trim().strip_prefix("[[")?.strip_suffix("]]")?.trim();
    if inner.contains("[[") || inner.contains("]]") {
        return None;
    }
    let mut words = inner.split_whitespace();
    let op = words.next()?.to_ascii_lowercase();
    let step = match op.as_str() {
        "layer" => {
            return Some(Step::Layer(Box::new(crate::direction::Direction::parse(
                inner[op.len()..].trim(),
            )?)));
        }
        "keep" | "trim" => Step::Keep(parse_time(words.next()?)?, parse_time(words.next()?)?),
        "remove" | "cutout" => Step::Remove(parse_time(words.next()?)?, parse_time(words.next()?)?),
        "split" => Step::Split(parse_time(words.next()?)?),
        "seek" => Step::Seek(parse_time(words.next()?)?),
        "captions" => Step::Captions,
        "remove_silence" | "removesilence" => Step::RemoveSilence,
        "use" | "append" => {
            let i = words
                .next()?
                .trim_start_matches('@')
                .parse::<usize>()
                .ok()?;
            if i == 0 {
                return None;
            }
            if op == "use" {
                Step::Use(i)
            } else {
                Step::Append(i)
            }
        }
        "style" => {
            let n = words.next()?.parse::<usize>().ok()?;
            if n > 3 {
                return None;
            }
            Step::Style(n)
        }
        "title" => return Some(Step::Title(label(&inner[op.len()..])?)),
        "note" => {
            let a = parse_time(words.next()?)?;
            let b = parse_time(words.next()?)?;
            return Some(Step::Note(
                a,
                b,
                label(&words.collect::<Vec<_>>().join(" "))?,
            ));
        }
        _ => return None,
    };
    if words.next().is_some() {
        return None;
    }
    Some(step)
}

/// Track the duration and playhead while evaluating a sequence. A media lookup
/// can leave the duration unknown until the editor loads the selected asset.
struct Clock {
    duration: f64,
    position: f64,
}

impl Clock {
    fn new(clip: Clip<'_>) -> Self {
        let (_, duration, position) = clip.unwrap_or(("", 0., 0.));
        Self { duration, position }
    }
    fn advance(&mut self, step: &Step, context: &str) -> bool {
        let d = self.duration;
        let ts = |t: f64| (0.0..=d).contains(&t);
        let range = |a: f64, b: f64| ts(a) && ts(b) && b > a;
        match *step {
            Step::Use(i) => {
                self.duration = library_duration(context, i).unwrap_or(UNKNOWN);
                self.position = 0.;
            }
            Step::Append(i) => {
                let len = library_duration(context, i).unwrap_or(UNKNOWN);
                self.duration = (d + len).min(UNKNOWN)
            }
            _ if d <= 0. => return false,
            Step::Keep(a, b) if range(a, b) => {
                self.duration = b - a;
                self.position = 0.;
            }
            Step::Remove(a, b) if range(a, b) && (a > 0. || b < d) => {
                self.duration -= b - a;
                self.position = (a - 0.5).max(0.);
            }
            Step::Split(t) if t > 0. && t < d => self.position = t,
            Step::Seek(t) if ts(t) => self.position = t,
            Step::Layer(_) | Step::Title(_) | Step::Captions | Step::Style(_) => {}
            Step::RemoveSilence => {
                self.duration = UNKNOWN;
                self.position = 0.;
            }
            Step::Note(a, b, _) if range(a, b) => {}
            _ => return false,
        }
        true
    }
}

fn library_duration(context: &str, index: usize) -> Option<f64> {
    // The library writes "(12.34s)" after the filename, followed by analysis
    // such as "Scene starts (4)". A count or a version in the name is not time.
    static DURATION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\(([0-9]+(?:[.,][0-9]+)?)\s*s\)").unwrap());
    static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\(([0-9]+(?::[0-9]{1,2}){1,2}(?:[.,][0-9]+)?)\s*s?\)").unwrap()
    });
    let key = format!("@{index}");
    let line = context
        .lines()
        .find(|l| l.split_whitespace().next() == Some(key.as_str()))?;
    let raw = DURATION
        .captures_iter(line)
        .last()
        .or_else(|| CLOCK.captures_iter(line).last())?;
    parse_time(&raw[1]).filter(|n| *n > 0.)
}

/// Hide the entire control tail, including a possible opening delimiter split
/// across packets. Treat malformed plans as a unit, never run partial edits.
pub(super) fn visible(s: &str) -> &str {
    let prefix = s.split_once("[[").map_or(s, |p| p.0);
    prefix.strip_suffix('[').unwrap_or(prefix).trim()
}
pub(super) fn parse(answer: &str, clip: Clip<'_>, tokens: Option<u64>) -> Result<Outcome, String> {
    let answer = answer.trim();
    if answer.is_empty() {
        return Err("Empty agent reply.".into());
    }
    let mut steps = Vec::new();
    let mut text = answer;
    if let Some(start) = answer.find("[[") {
        text = answer[..start].trim();
        if start > 0
            && !answer[..start]
                .trim_end_matches([' ', '\t'])
                .ends_with('\n')
        {
            return Err(
                "Edit commands must appear on separate lines. No changes were made.".into(),
            );
        }
        let mut clock = Clock::new(clip);
        for line in answer[start..]
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let step = command(line).ok_or("Unsupported edit command. No changes were made.")?;
            if steps.len() >= MAX_STEPS || !clock.advance(&step, "") {
                return Err(
                    "The proposed edit is outside the timeline or too long. No changes were made."
                        .into(),
                );
            }
            steps.push(step)
        }
    }
    Ok(Outcome {
        text: if text.is_empty() {
            "Review this edit.".into()
        } else {
            text.to_owned()
        },
        tokens,
        steps,
    })
}

fn clauses(input: &str) -> Vec<&str> {
    // Protect punctuation/conjunctions in quoted captions and decimal commas.
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)"[^"]*"|„[^“]*“|“[^”]*”|«[^»]*»|\b(?:and|then|und|dann|danach|anschließend|sowie)\b|[,.;\r\n]"#).unwrap()
    });
    let mut from = 0;
    let mut result = vec![];
    for m in SEPARATOR.find_iter(input) {
        if m.as_str().starts_with(['"', '„', '“', '«']) {
            continue;
        }
        if matches!(m.as_str(), "," | ".")
            && input
                .as_bytes()
                .get(m.start().wrapping_sub(1))
                .is_some_and(u8::is_ascii_digit)
            && input
                .as_bytes()
                .get(m.end())
                .is_some_and(u8::is_ascii_digit)
        {
            continue;
        }
        let part = input[from..m.start()].trim();
        if !part.is_empty() {
            result.push(part)
        }
        from = m.end()
    }
    let final_part = input[from..].trim();
    if !final_part.is_empty() {
        result.push(final_part)
    }
    result
}

fn mentions(q: &str) -> Vec<usize> {
    static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@[0-9]+").unwrap());
    ITEM.find_iter(q)
        .filter(|m| {
            let suffix = &q[m.end()..];
            !suffix.starts_with(':')
                && !suffix
                    .strip_prefix('.')
                    .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
                && !q[..m.start()].ends_with(|c: char| c.is_alphanumeric())
        })
        .filter_map(|m| m.as_str()[1..].parse::<usize>().ok().filter(|i| *i > 0))
        .collect()
}

/// Let users consult indexed clip summaries without sending anything away
/// or offering to append a clip simply because it was named in a question.
fn library_answer(input: &str, context: &str) -> Option<Outcome> {
    let q = input.trim().to_lowercase();
    let ids = mentions(&q);
    let list = [
        "list project clips",
        "list clips",
        "list videos",
        "project library",
        "projektvideos anzeigen",
        "zeige alle videos",
        "zeige die bibliothek",
        "welche videos",
        "welche clips",
    ]
    .iter()
    .any(|word| q.contains(word));
    let query = q.ends_with('?')
        || [
            "what ",
            "how ",
            "when ",
            "where ",
            "which ",
            "describe ",
            "show ",
            "summarize ",
            "analyze ",
            "was ",
            "wie ",
            "wo ",
            "wann ",
            "welche ",
            "beschreibe ",
            "zeige ",
            "analysiere ",
            "vergleiche ",
        ]
        .iter()
        .any(|w| q.starts_with(w));
    if !list && (ids.is_empty() || !query) {
        return None;
    }
    let lines = context
        .lines()
        .filter_map(|line| {
            let number = line
                .split_whitespace()
                .next()?
                .strip_prefix('@')?
                .parse::<usize>()
                .ok()?;
            if !ids.is_empty() && !ids.contains(&number) {
                return None;
            }
            Some(format!("- {}", line.trim()))
        })
        .take(50)
        .collect::<Vec<_>>();
    let text = if lines.is_empty() {
        "No matching clips in the current project context.".to_owned()
    } else {
        lines.join("\n")
    };
    Some(Outcome {
        text,
        tokens: None,
        steps: vec![],
    })
}

fn local_clause(raw: &str, clock: &Clock) -> Vec<Step> {
    static NUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[0-9]+(?::[0-9]{1,2}){0,2}(?:[.,][0-9]+)?").unwrap());
    static TITLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:title|titel|vorspann)\b(?:\s+(?:auf|to|is|lautet))?\s*[:=]?\s*(.*)")
            .unwrap()
    });
    let q = raw.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| q.contains(w));
    if has(&[
        "don't ", "do not ", "nicht ", "kein ", "keine ", "without ", "ohne ",
    ]) {
        return vec![];
    }
    static ANIMATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?i)^(?:animated text|animierter text|textebene|text layer)\s+([0-9.,:]+)\s*(?:bis|to|–|-)\s*([0-9.,:]+)\s+(fade|slide|bounce|none)\s+(.+)$"#
    ).unwrap()
    });
    if let Some(m) = ANIMATED.captures(raw.trim()) {
        if let (Some(a), Some(b), Some(text)) = (parse_time(&m[1]), parse_time(&m[2]), label(&m[4]))
            && b <= clock.duration
            && b > a
            && let Some(layer) = crate::direction::Direction::parse(
                &json!({
                    "kind":"text","text":text,"at":a,"duration":b-a,
                    "animation":m[3].to_lowercase(),"scale":0.45
                })
                .to_string(),
            )
        {
            return vec![Step::Layer(Box::new(layer))];
        }
        return vec![];
    }
    if let Some(c) = TITLE.captures(raw)
        && let Some(text) = label(&c[1])
    {
        return vec![Step::Title(text)];
    }
    let ids = mentions(&q);
    if !ids.is_empty() {
        let replace = has(&[
            "use ",
            "start with",
            "nutze ",
            "verwende ",
            "benutze ",
            "ersetze ",
            "replace ",
            "öffne ",
            "beginne ",
        ]) || clock.duration == 0.;
        return ids
            .into_iter()
            .enumerate()
            .map(|(k, i)| {
                if k == 0 && replace {
                    Step::Use(i)
                } else {
                    Step::Append(i)
                }
            })
            .collect();
    }
    if has(&[
        "pause",
        "silence",
        "silent parts",
        "stille",
        "sprechlück",
        "dead air",
    ]) {
        return vec![Step::RemoveSilence];
    }
    if has(&["untertitel", "caption", "subtitle", "transcri", "transkri"]) {
        return vec![Step::Captions];
    }
    if has(&[
        "look", "stil", "style", "farbe", "color", "warm", "kühl", "cool", "filmisch",
    ]) {
        for (i, words) in [
            vec!["natural", "natürlich", "neutral"],
            vec!["warm"],
            vec!["cool", "kühl", "kalt"],
            vec!["film", "cinematic"],
        ]
        .iter()
        .enumerate()
        {
            if has(words) {
                return vec![Step::Style(i)];
            }
        }
    }
    let mut numbers = NUM.find_iter(raw);
    if has(&[
        "split",
        "teile ",
        "trenne ",
        "teilen ",
        "cut at",
        "schnitt bei",
    ]) {
        let t = numbers
            .next()
            .and_then(|m| parse_time(m.as_str()))
            .unwrap_or(clock.position);
        return vec![Step::Split(t)];
    }
    if has(&["note ", "notiz "])
        && let (Some(a), Some(b)) = (numbers.next(), numbers.next())
        && let (Some(start), Some(end), Some(text)) = (
            parse_time(a.as_str()),
            parse_time(b.as_str()),
            label(raw[b.end()..].trim_start_matches([' ', ':', '-'])),
        )
    {
        return vec![Step::Note(start, end, text)];
    }
    if clock.duration == UNKNOWN
        && has(&[
            "last", "letzt", "end of", "zum ende", "mitte", "middle", "halfway",
        ])
    {
        return vec![];
    }
    let single = offline(raw, Some(("video", clock.duration, clock.position)));
    match single.action {
        Some(Action::Trim(a, b)) => vec![Step::Keep(a, b)],
        Some(Action::CutOut(a, b)) => vec![Step::Remove(a, b)],
        Some(Action::Seek(t)) => vec![Step::Seek(t)],
        None => vec![],
    }
}

pub(super) fn local(input: &str, clip: Clip<'_>, context: &str) -> Outcome {
    if let Some(info) = library_answer(input, context) {
        return info;
    }
    let mut clock = Clock::new(clip);
    let mut steps = vec![];
    let mut skipped = false;
    let mut actions = vec![];
    for part in clauses(input) {
        let proposed = local_clause(part, &clock);
        if proposed.is_empty() {
            skipped = true
        }
        for step in proposed {
            if steps.len() >= MAX_STEPS || !clock.advance(&step, context) {
                return Outcome {
                    text:
                        "A step falls outside the current timeline. Check the times and clip order."
                            .into(),
                    steps: vec![],
                    tokens: None,
                };
            }
            actions.push(match &step {
                Step::Layer(layer) => layer.label(),
                Step::Keep(a, b) => format!("Keep {a:.2}–{b:.2}s"),
                Step::Remove(a, b) => format!("Remove {a:.2}–{b:.2}s"),
                Step::Seek(t) => format!("Preview at {t:.2}s"),
                Step::Split(t) => format!("Split at {t:.2}s"),
                Step::Title(text) => format!("Title “{text}”"),
                Step::Use(i) => format!("Start with @{i}"),
                Step::Append(i) => format!("Append @{i}"),
                Step::Note(a, b, text) => format!("Note at {a:.2}–{b:.2}s · {text}"),
                Step::Style(i) => format!("Apply {} look", ["natural", "warm", "cool", "film"][*i]),
                Step::Captions => "Add captions".to_owned(),
                Step::RemoveSilence => "Remove pauses".to_owned(),
            });
            steps.push(step)
        }
    }
    let mut text = if actions.is_empty() {
        offline(input, clip).text
    } else {
        actions.join(" → ")
    };
    if skipped && !steps.is_empty() {
        text.push_str("\n\nOnly recognized edits are included. Check the proposed steps.")
    }
    Outcome {
        text,
        tokens: None,
        steps,
    }
}
