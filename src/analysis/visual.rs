use super::*;

const COLS: usize = 12;
const ROWS: usize = 8;

// Global color distribution distinguishes pans from cuts. Spatial cells
// distinguish different shots with a similar palette. Decoded images are
// dropped immediately; only two small signatures are kept while scanning.
struct Signature {
    cells: [[f32; 3]; COLS * ROWS],
    colors: [f32; 48],
    light: f32,
    contrast: f32,
    saturation: f32,
}

impl Signature {
    fn measure(frame: &image::RgbaImage) -> Self {
        let (w, h) = (frame.width() as usize, frame.height() as usize);
        let mut cells = [[0.; 3]; COLS * ROWS];
        let mut counts = [0u32; COLS * ROWS];
        let mut colors = [0.; 48];
        let (mut light, mut power, mut saturation) = (0., 0., 0.);
        for (n, p) in frame.as_raw().as_chunks::<4>().0.iter().enumerate() {
            let index = (n / w * ROWS / h) * COLS + (n % w * COLS / w);
            counts[index] += 1;
            let [b, g, r] = [p[0], p[1], p[2]];
            let value = (0.072 * b as f32 + 0.715 * g as f32 + 0.213 * r as f32) / 255.;
            light += value;
            power += value * value;
            saturation += (r.max(g).max(b) - r.min(g).min(b)) as f32 / 255.;
            for channel in 0..3 {
                cells[index][channel] += p[channel] as f32;
                colors[channel * 16 + p[channel] as usize / 16] += 1.;
            }
        }
        let total = (w * h) as f32;
        for x in &mut colors {
            *x /= total * 3.
        }
        for (cell, n) in cells.iter_mut().zip(counts) {
            for x in cell {
                *x /= n.max(1) as f32 * 255.
            }
        }
        light /= total;
        Self {
            cells,
            colors,
            light,
            contrast: (power / total - light * light).max(0.).sqrt(),
            saturation: saturation / total,
        }
    }

    fn difference(&self, other: &Self) -> f32 {
        let spatial = self
            .cells
            .iter()
            .flatten()
            .zip(other.cells.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            / (COLS * ROWS * 3) as f32;
        let color = self
            .colors
            .iter()
            .zip(other.colors.iter())
            .map(|(a, b)| (a - b).abs())
            .sum::<f32>()
            * 0.5;
        // A flat field crossing a histogram quantization boundary must not
        // look like an abrupt change of shot.
        0.64 * spatial + 0.36 * color.min(spatial * 5.)
    }
}

#[derive(Default, Clone)]
pub(super) struct Sample {
    time: f64,
    change: f32,
    across: f32,
    light: f32,
    contrast: f32,
    saturation: f32,
}

pub(super) fn scan(
    reader: &mut video::Video,
    cancel: &AtomicBool,
    progress: &impl Fn(f32),
) -> Result<Vec<Sample>, String> {
    sampled(reader, cancel, progress, 4096)
}
pub(super) fn sampled(
    reader: &mut video::Video,
    cancel: &AtomicBool,
    progress: &impl Fn(f32),
    limit: usize,
) -> Result<Vec<Sample>, String> {
    let n = ((reader.duration * 4.).ceil() as usize).clamp(1, limit);
    let mut result = Vec::with_capacity(n);
    let (mut previous, mut two_back) = (None, None);
    for i in 0..n {
        check(cancel)?;
        let time = reader.duration * i as f64 / n as f64;
        let frame = Signature::measure(&reader.frame_preview(time, 128)?);
        result.push(Sample {
            time,
            change: previous.as_ref().map_or(0., |prev| frame.difference(prev)),
            across: two_back.as_ref().map_or(0., |prev| frame.difference(prev)),
            light: frame.light,
            contrast: frame.contrast,
            saturation: frame.saturation,
        });
        two_back = previous;
        previous = Some(frame);
        if i % ((n / 100).max(1)) == 0 {
            progress(0.05 + 0.59 * i as f32 / n as f32)
        }
    }
    Ok(result)
}

pub(super) fn describe(samples: &[Sample], report: &mut Report) {
    report.scenes = vec![0.];
    let mut motion = Vec::with_capacity(samples.len());
    let (mut light, mut saturation) = (0., 0.);
    for (i, s) in samples.iter().enumerate() {
        light += s.light;
        saturation += s.saturation;
        if i == 0 {
            continue;
        }
        let before = &samples[i - 1];
        let next = samples.get(i + 1);
        let is_flash = next
            .is_some_and(|n| n.across < s.change * 0.25 && n.change > 0.7 * s.change)
            || (i >= 2 && s.across < s.change * 0.25 && before.change > 0.7 * s.change);
        let baseline = (before.change + next.map_or(0., |s| s.change)) * 0.5;
        let at = (s.time + before.time) / 2.;
        if !is_flash
            && s.change > 0.205
            && s.change > baseline * 1.7
            && at - report.scenes.last().copied().unwrap_or_default() >= 0.35
        {
            report.scenes.push(at);
        } else if !is_flash {
            motion.push(s.change)
        }
    }
    if report.scenes.len() > 1 {
        report.tags.push("Multiple scenes".into())
    }
    let n = samples.len().max(1) as f32;
    light /= n;
    saturation /= n;
    if light < 0.25 {
        report.tags.push("Dark".into())
    }
    if light > 0.72 {
        report.tags.push("Bright".into())
    }
    if saturation > 0.26 {
        report.tags.push("Colorful".into())
    }
    if saturation < 0.03 {
        report.tags.push("Monochrome".into())
    }
    motion.sort_unstable_by(f32::total_cmp);
    let typical = motion
        .get(motion.len() * 3 / 4)
        .copied()
        .unwrap_or_default();
    report.tags.push(
        if typical >= 0.095 {
            "High motion"
        } else if typical >= 0.025 {
            "Motion"
        } else {
            "Steady"
        }
        .into(),
    );
}

pub(super) fn highlights(
    samples: &[Sample],
    d: f64,
    report: &Report,
    audio: Option<&audio::Envelope>,
) -> Vec<(f64, f64)> {
    let mut candidates = Vec::new();
    let mut cumulative = vec![0f64];
    let mut speech_until = 0.;
    let mut words = report.speech.iter().peekable();
    for s in samples {
        while let Some(c) = words.next_if(|c| c.start <= s.time) {
            speech_until = f64::max(speech_until, c.end)
        }
        let spoken = s.time < speech_until;
        let volume = audio.map_or(0., |a| a.strength(s.time));
        let motion = s.change.min(0.15) * 2.;
        let exposure = (1. - (s.light - 0.5).abs() * 2.).max(0.);
        let score = exposure * 0.15
            + s.contrast.min(0.30)
            + motion
            + volume * 0.25
            + if spoken { 0.25 } else { 0. };
        cumulative.push(cumulative.last().unwrap() + score as f64);
    }
    // Sliding windows never cross a scene boundary. Score on an average,
    // favoring sustained moments over single-frame flashes.
    for (i, &a) in report.scenes.iter().enumerate() {
        let b = report.scenes.get(i + 1).copied().unwrap_or(d);
        if b - a < d.min(0.65) {
            continue;
        }
        let span = (b - a).min(4.);
        let start = samples.partition_point(|s| s.time < a);
        let end = samples.partition_point(|s| s.time < b);
        for s in &samples[start..end] {
            let from = (s.time - span * 0.5).clamp(a, (b - span).max(a));
            let to = (from + span).min(b);
            let first = samples.partition_point(|x| x.time < from);
            let last = samples.partition_point(|x| x.time < to);
            if first >= last {
                continue;
            }
            let score = (cumulative[last] - cumulative[first]) / (last - first) as f64;
            if score > 0.03 {
                candidates.push((score * (span / 4.).sqrt(), from, to))
            }
        }
    }
    candidates.sort_by(|x, y| y.0.total_cmp(&x.0));
    let mut picks = Vec::new();
    for (_, a, b) in candidates {
        if picks.iter().all(|&(x, y)| b <= x || a >= y) {
            picks.push((a, b));
            if picks.len() == 3 {
                break;
            }
        }
    }
    picks
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_frame_flash_is_not_a_scene() {
        let mut s: Vec<_> = (0..18)
            .map(|i| Sample {
                time: i as f64 * 0.25,
                light: 0.4,
                ..Default::default()
            })
            .collect();
        s[4].change = 0.8;
        s[5].change = 0.8;
        s[11].change = 0.7;
        s[12].across = 0.7;
        let mut report = Report::default();
        describe(&s, &mut report);
        assert_eq!(report.scenes, vec![0., 2.625]);
        let hits = highlights(&s, 4.5, &report, None);
        assert_eq!(hits.len(), 2);
        assert!(
            hits.iter()
                .all(|&(a, b)| a >= 0. && a < b && b <= 4.5 && (b <= 2.625 || a >= 2.625))
        );
    }
    #[test]
    fn signatures_detect_color_changes_and_ignore_noise() {
        let color = |gray| {
            Signature::measure(&image::RgbaImage::from_pixel(
                64,
                36,
                image::Rgba([gray, gray, gray, 255]),
            ))
        };
        assert!(color(31).difference(&color(32)) < 0.02);
        assert!(color(31).difference(&color(205)) > 0.4);
    }
}
