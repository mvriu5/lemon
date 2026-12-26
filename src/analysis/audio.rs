//! Energy windows on the source clock. Keep one RMS value per 40 ms for
//! common clips, coarsening the window on material longer than three hours.
use super::*;

pub(super) struct Envelope {
    levels: Vec<f32>,
    duration: f64,
    step: f64,
    gate: f32,
    peak: f32,
}
impl Envelope {
    fn new(levels: Vec<f32>, duration: f64) -> Self {
        let step = duration / levels.len() as f64;
        let mut sorted = levels.clone();
        sorted.sort_unstable_by(f32::total_cmp);
        let peak = sorted[sorted.len() - 1];
        let floor = sorted[sorted.len() / 10];
        let active = sorted[sorted.len() * 95 / 100].max(peak * 0.25);
        // Follow background room tone, but never regard a continuous tone or
        // a quiet recording in its entirety as a pause.
        let gate = (floor * 1.8).clamp(0.003, 0.018).min(active * 0.25);
        Self {
            levels,
            duration,
            step,
            gate,
            peak,
        }
    }
    pub(super) fn audible(&self) -> bool {
        self.peak > 0.0001
    }
    pub(super) fn strength(&self, at: f64) -> f32 {
        let center = ((at / self.step) as usize).min(self.levels.len() - 1);
        let radius = (0.2 / self.step).ceil() as usize;
        let region = &self.levels
            [center.saturating_sub(radius)..(center + radius + 1).min(self.levels.len())];
        (region.iter().copied().sum::<f32>() / region.len() as f32 / self.peak.max(0.0001)).sqrt()
    }
    pub(super) fn pauses(&self, cues: &[Cue]) -> Vec<(f64, f64)> {
        if !self.audible() {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        let (mut quiet, mut index) = (None, 0usize);
        for i in 0..=self.levels.len() {
            if i < self.levels.len() && self.levels[i] <= self.gate {
                quiet.get_or_insert(i);
                continue;
            }
            let Some(first) = quiet.take() else { continue };
            // Leave breaths and the beginnings of consonants on the timeline.
            let mut start = if first == 0 {
                0.
            } else {
                first as f64 * self.step + 0.12
            };
            let end = if i == self.levels.len() {
                self.duration
            } else {
                i as f64 * self.step - 0.12
            };
            if end - start < 0.45 {
                continue;
            }
            // A recognizer can find quiet words below the gate. Protect each
            // cue, even when a sentence spans several energy valleys.
            while index < cues.len() && cues[index].end + 0.12 <= start {
                index += 1
            }
            for cue in &cues[index..] {
                if cue.start - 0.12 >= end {
                    break;
                }
                if cue.start - 0.12 - start >= 0.45 {
                    ranges.push((start, cue.start - 0.12))
                }
                start = start.max(cue.end + 0.12);
                if start >= end {
                    break;
                }
            }
            if end - start >= 0.45 {
                ranges.push((start, end))
            }
        }
        ranges
    }
}

pub(super) fn read(
    path: &Path,
    d: f64,
    cancel: &AtomicBool,
    progress: &impl Fn(f32),
) -> Result<Envelope, String> {
    let count = ((d / 0.04).ceil() as usize).clamp(1, 270_000);
    let step = d / count as f64;
    let mut windows = vec![(0f64, 0usize); count];
    let mut last = 0.65;
    video::pcm(path, cancel, |bytes, channels, rate, time, _| {
        let frame_count = bytes.len() / (2 * channels);
        let mut pos = ((-time * rate as f64).max(0.).ceil() as usize).min(frame_count);
        while pos < frame_count {
            let bin = ((time + pos as f64 / rate as f64) / step) as usize;
            if bin >= count {
                break;
            }
            let boundary = (((bin + 1) as f64 * step - time) * rate as f64).ceil() as usize;
            let next = boundary.clamp(pos + 1, frame_count);
            let (power, n) = &mut windows[bin];
            // Sum channel powers separately so opposing stereo channels do
            // not cancel into false silence.
            let bytes = &bytes[pos * channels * 2..next * channels * 2];
            *power += bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| {
                    let value = i16::from_le_bytes([p[0], p[1]]) as f64;
                    value * value
                })
                .sum::<f64>();
            *n += bytes.len() / 2;
            pos = next;
        }
        let pct = 0.65 + 0.15 * (time / d).clamp(0., 1.) as f32;
        if pct - last >= 0.005 {
            progress(pct);
            last = pct;
        }
        Ok(())
    })
    .map_err(|e| format!("{e:#}"))?;
    let levels = windows
        .into_iter()
        .map(|(power, n)| ((power / n.max(1) as f64).sqrt() / 32768.) as f32)
        .collect();
    Ok(Envelope::new(levels, d))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_words_and_silence_edges() {
        let mut samples = vec![0.0008; 100];
        samples[..10].fill(0.07);
        samples[90..].fill(0.07);
        let envelope = Envelope::new(samples, 4.);
        assert!(envelope.audible());
        let pauses = envelope.pauses(&[Cue {
            start: 1.5,
            end: 2.3,
            text: "quiet word".into(),
        }]);
        assert_eq!(pauses.len(), 2);
        assert!(pauses[0].0 > 0.4 && pauses[0].1 < 1.5);
        assert!(pauses[1].0 > 2.3 && pauses[1].1 < 3.6);
    }
    #[test]
    fn never_delete_an_entire_soundtrack() {
        assert!(Envelope::new(vec![0.; 300], 12.).pauses(&[]).is_empty());
        assert!(Envelope::new(vec![0.002; 300], 12.).pauses(&[]).is_empty());
    }
    #[test]
    #[ignore = "Set LEMON_TEST_WAV to a local speech recording"]
    fn pcm_windows_contain_speech() {
        let path = PathBuf::from(env::var_os("LEMON_TEST_WAV").unwrap());
        let envelope = read(&path, 30., &AtomicBool::new(false), &|_| {}).unwrap();
        assert!(envelope.audible());
        assert!(envelope.pauses(&[]).iter().any(|&(_, b)| b == 30.));
    }
}
