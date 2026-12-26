use crate::{
    demo,
    editor::Overlay,
    engine::{self, Segment},
    proxy, video,
};
use async_channel::{Receiver, Sender};
use gpui::RenderImage;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant, SystemTime},
};
pub type Picture = Arc<RenderImage>;
pub enum Event {
    Ready(f64, u32, u32),
    Frame(Picture),
    Thumb(Picture),
    Wave(Vec<f32>),
    Error(String),
}
pub fn picture(data: image::RgbaImage) -> Picture {
    Arc::new(RenderImage::new([image::Frame::new(data)]))
}
pub fn duration(parts: &[Segment]) -> f64 {
    parts.iter().map(Segment::duration).sum()
}
pub fn at(parts: &[Segment], t: f64) -> Option<(&Path, f64)> {
    active(parts, t).map(|(s, local)| (s.path.as_path(), s.start + local * s.fx.rate()))
}
pub fn active(parts: &[Segment], mut t: f64) -> Option<(&Segment, f64)> {
    for (i, s) in parts.iter().enumerate() {
        let d = s.duration();
        if t < d || i + 1 == parts.len() {
            return Some((s, t.clamp(0., d)));
        }
        t -= d;
    }
    None
}
pub(crate) struct Decoder {
    path: Option<PathBuf>,
    reader: Option<proxy::Preview>,
    insets: HashMap<usize, proxy::Preview>,
    resolve: fn(&Path) -> Result<proxy::Preview, String>,
}
impl Decoder {
    fn open(path: Option<PathBuf>) -> Result<Self, String> {
        Self::with_reader(path, proxy::open)
    }
    pub(crate) fn with_reader(
        path: Option<PathBuf>,
        resolve: fn(&Path) -> Result<proxy::Preview, String>,
    ) -> Result<Self, String> {
        let reader = path.as_deref().map(resolve).transpose()?;
        Ok(Self {
            path,
            reader,
            insets: HashMap::new(),
            resolve,
        })
    }
    pub(crate) fn frame(
        &mut self,
        parts: &[Segment],
        overlays: &[Overlay],
        t: f64,
        limit: u32,
    ) -> Result<image::RgbaImage, String> {
        let mut local = t;
        if let Some((path, offset)) = at(parts, t) {
            if self.path.as_deref() != Some(path) {
                self.reader = Some((self.resolve)(path)?);
                self.path = Some(path.to_owned());
            }
            local = offset;
        }
        let mut frame = match self.reader.as_mut() {
            Some(v) => v.frame_preview(local, limit)?,
            None => demo::frame(t, limit.min(960)),
        };
        if let Some((segment, local)) = active(parts, t) {
            frame = crate::motion::primary(frame, &segment.fx, local, segment.duration());
        }
        self.insets.retain(|index, _| {
            overlays
                .get(*index)
                .is_some_and(|o| o.at <= t && t < o.finish())
        });
        for (i, o) in overlays
            .iter()
            .enumerate()
            .filter(|(_, o)| o.at <= t && t < o.finish())
        {
            let reader = match self.insets.entry(i) {
                std::collections::hash_map::Entry::Occupied(v) => v.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    v.insert((self.resolve)(&o.path).map_err(|e| format!("Overlay video: {e}"))?)
                }
            };
            let local = t - o.at;
            let size = ((frame.width().max(frame.height()) as f64 * o.fx.scale * o.fx.zoom(local))
                .ceil() as u32)
                .max(1);
            let inset = reader
                .frame_preview(o.start + local * o.fx.rate(), size)
                .map_err(|e| format!("Overlay video: {e}"))?;
            crate::motion::composite(&mut frame, &inset, &o.fx, local, o.duration(), false);
        }
        Ok(frame)
    }
}
#[cfg(test)]
fn overlay_rect(width: u32, height: u32) -> (u32, u32, u32, u32) {
    let scaled = |size: u32, percent: u32| (size * percent + 50) / 100;
    let (w, h) = (scaled(width, 32).max(1), scaled(height, 32).max(1));
    (
        scaled(width, 64).min(width - w),
        scaled(height, 4).min(height - h),
        w,
        h,
    )
}
fn overlay_at(overlays: &[Overlay], t: f64) -> Option<(&Path, f64)> {
    let o = overlays
        .iter()
        .rev()
        .find(|o| o.at <= t && t < o.finish())?;
    Some((o.path.as_path(), o.start + (t - o.at) * o.fx.rate()))
}
pub fn keyframes(
    parts: &[Segment],
    duration: f64,
    t: f64,
    overlays: Vec<Overlay>,
) -> Result<Vec<Vec<u8>>, String> {
    // Agent frames are explicitly requested source samples. Proxies are a
    // local viewing optimization and must not change this input.
    let mut reader = Decoder::with_reader(
        parts.first().map(|s| s.path.clone()),
        proxy::Preview::source,
    )?;
    let mut frames = vec![];
    for time in [duration * 0.1, t, duration * 0.9] {
        let mut img = reader.frame(parts, &overlays, time, 768)?;
        for p in img.pixels_mut() {
            p.0.swap(0, 2)
        }
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82)
            .encode_image(&image::DynamicImage::ImageRgba8(img).into_rgb8())
            .map_err(|e| e.to_string())?;
        frames.push(bytes)
    }
    Ok(frames)
}

// Reuse individual 160px thumbnails across chats, reordered segments and
// trims. A different inset at the same source time must be a distinct entry.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ThumbKey {
    source: Option<u64>,
    time: u64,
    inset: Option<(u64, u64)>,
}
fn thumb_key<'a>(
    path: Option<&'a Path>,
    parts: &'a [Segment],
    overlays: &'a [Overlay],
    t: f64,
    stamps: &mut HashMap<&'a Path, Option<u64>>,
) -> Option<ThumbKey> {
    // A single legacy inset has a compact cache key. Bypass the cache for
    // transforms or overlapping layers, whose output depends on more state.
    let mut visible = overlays.iter().filter(|o| o.at <= t && t < o.finish());
    if visible
        .next()
        .is_some_and(|o| o.fx != crate::motion::Fx::pip())
        || visible.next().is_some()
        || active(parts, t).is_some_and(|(p, _)| p.fx != Default::default())
    {
        return None;
    }
    let mut stamp = |path: &'a Path| *stamps.entry(path).or_insert_with(|| proxy::stamp(path));
    let (source, time) = match at(parts, t) {
        Some((p, local)) => (Some(stamp(p)?), local),
        None => (
            match path {
                Some(p) => Some(stamp(p)?),
                None => None,
            },
            t,
        ),
    };
    let micros = |s: f64| (s * 1_000_000.).round() as u64;
    let inset = match overlay_at(overlays, t) {
        Some((p, local)) => Some((stamp(p)?, micros(local))),
        None => None,
    };
    Some(ThumbKey {
        source,
        time: micros(time),
        inset,
    })
}
static THUMBS: Mutex<VecDeque<(ThumbKey, Picture)>> = Mutex::new(VecDeque::new());
fn cached_thumb(key: ThumbKey) -> Option<Picture> {
    let mut entries = THUMBS.lock().ok()?;
    let i = entries.iter().position(|(k, _)| *k == key)?;
    let (_, image) = entries.remove(i)?;
    entries.push_front((key, image.clone()));
    Some(image)
}
pub fn start(
    path: Option<PathBuf>,
    parts: Vec<Segment>,
    overlays: Vec<Overlay>,
    graphics: Vec<crate::motion::Graphic>,
) -> (Sender<f64>, Receiver<Event>) {
    let (tx, rx) = async_channel::bounded(1);
    let (out, events) = async_channel::bounded(2);
    std::thread::spawn(move || {
        let path = parts.first().map(|p| p.path.clone()).or(path);
        let mut decoder = match Decoder::open(path.clone()) {
            Ok(d) => d,
            Err(e) => {
                let _ = out.send_blocking(Event::Error(e));
                return;
            }
        };
        let (raw, w, h) = decoder
            .reader
            .as_ref()
            .map(|v| (v.duration, v.width, v.height))
            .unwrap_or((18., 960, 540));
        let d = if parts.is_empty() {
            raw
        } else {
            duration(&parts)
        };
        if out.send_blocking(Event::Ready(d, w, h)).is_err() {
            return;
        }
        if let Some(source) = path.clone() {
            let sources = if parts.is_empty() {
                vec![Segment {
                    fx: Default::default(),
                    path: source.clone(),
                    start: 0.,
                    end: d,
                }]
            } else {
                parts.clone()
            };
            let wave = out.clone();
            let requests = rx.clone();
            std::thread::spawn(move || {
                let stale = || requests.is_closed() || wave.is_closed();
                if let Some(peaks) = timeline_peaks(&sources, &source, raw, d, stale)
                    && !stale()
                    && peaks.iter().any(|&value| value > 0.)
                {
                    let _ = wave.send_blocking(Event::Wave(peaks));
                }
            });
        }
        let thumbs = out.clone();
        let requests = rx.clone();
        let sources = parts.clone();
        let thumb_overlays = overlays.clone();
        std::thread::spawn(move || {
            if requests.is_closed() {
                return;
            }
            let mut reader = None;
            let mut stamps = HashMap::new();
            for i in 0..10 {
                if requests.is_closed() || thumbs.is_closed() {
                    return;
                }
                let t = (i as f64 + 0.5) * d / 10.;
                let key = thumb_key(path.as_deref(), &sources, &thumb_overlays, t, &mut stamps);
                let frame = if let Some(cached) = key.and_then(cached_thumb) {
                    cached
                } else {
                    if reader.is_none() {
                        reader = Decoder::open(path.clone()).ok();
                    }
                    let Some(decoder) = reader.as_mut() else {
                        return;
                    };
                    let Ok(img) = decoder.frame(&sources, &thumb_overlays, t, 160) else {
                        return;
                    };
                    let frame = picture(img);
                    if let Some(key) = key
                        && let Ok(mut cache) = THUMBS.lock()
                    {
                        cache.push_front((key, frame.clone()));
                        cache.truncate(160);
                    }
                    frame
                };
                if thumbs.send_blocking(Event::Thumb(frame)).is_err() {
                    return;
                }
            }
        });
        // force_send replaces pending requests. Keep the few most recent
        // frames for back-and-forth scrubbing around a cut.
        let mut recent: VecDeque<(f64, Picture, usize)> = VecDeque::new();
        let mut bytes = 0usize;
        let mut last_draw = None;
        let mut art = crate::motion::Art::default();
        while let Ok(t) = rx.recv_blocking() {
            if rx.is_closed() || out.is_closed() {
                return;
            }
            if recent.front().is_some_and(|(time, ..)| *time == t) {
                continue;
            }
            let (frame, size) = if let Some(i) = recent.iter().position(|(time, ..)| *time == t) {
                let (_, frame, size) = recent.remove(i).unwrap();
                bytes -= size;
                (frame, size)
            } else {
                match decoder
                    .frame(&parts, &overlays, t, 1440)
                    .and_then(|mut frame| {
                        art.paint(&mut frame, &graphics, t)?;
                        Ok(frame)
                    }) {
                    Ok(data) => {
                        let size = data.as_raw().len();
                        (picture(data), size)
                    }
                    Err(e) => {
                        let _ = out.send_blocking(Event::Error(e));
                        return;
                    }
                }
            };
            // Skip superseded frames, but still show progress on slow codecs.
            if !rx.is_empty()
                && last_draw.is_some_and(|at: Instant| at.elapsed() < Duration::from_millis(60))
            {
                continue;
            }
            if out.send_blocking(Event::Frame(frame.clone())).is_err() {
                return;
            }
            recent.push_front((t, frame, size));
            bytes += size;
            // Lower-resolution proxies can retain more scrub positions on
            // the same memory budget than the full-resolution decoder.
            while bytes > 24 * 1024 * 1024 || recent.len() > 20 {
                if let Some((_, _, size)) = recent.pop_back() {
                    bytes -= size
                } else {
                    break;
                }
            }
            last_draw = Some(Instant::now());
        }
    });
    (tx, events)
}

struct Wave {
    path: PathBuf,
    modified: SystemTime,
    size: u64,
    duration: f64,
    peaks: Vec<f32>,
}

// Cache source data rather than a particular edit so trims and reordering
// only remap peaks. Never hold the lock while reading a file.
fn source_peaks(
    path: &Path,
    known_duration: Option<f64>,
    stale: &impl Fn() -> bool,
) -> Option<Arc<Wave>> {
    static CACHE: Mutex<VecDeque<Arc<Wave>>> = Mutex::new(VecDeque::new());
    const BINS: usize = 4096;
    let meta = path.metadata().ok()?;
    let modified = meta.modified().ok()?;
    let size = meta.len();
    {
        let mut cache = CACHE.lock().ok()?;
        if let Some(index) = cache
            .iter()
            .position(|v| v.path == path && v.modified == modified && v.size == size)
        {
            let item = cache.remove(index)?;
            cache.push_front(item.clone());
            return Some(item);
        }
    }
    let mut length = known_duration.unwrap_or(0.);
    let peaks = if length > 0. && length <= 15. {
        engine::waveform(path.to_owned(), BINS).unwrap_or_default()
    } else {
        // For long files check cancellation between decoder buffers. Consume
        // each source exactly once, taking duration from its audio reader.
        let mut peaks = vec![0f32; BINS];
        let result = video::pcm(
            path,
            &AtomicBool::new(false),
            |bytes, channels, rate, time, duration| {
                anyhow::ensure!(!stale(), "Clip changed");
                length = duration;
                let frames = bytes.len() / (2 * channels);
                let frames_per_bin = duration * rate as f64 / BINS as f64;
                let start = time * rate as f64;
                let mut i = 0;
                while i < frames {
                    let bin = (((start + i as f64) / frames_per_bin) as usize).min(BINS - 1);
                    let next = (((bin + 1) as f64 * frames_per_bin - start).ceil() as usize)
                        .clamp(i + 1, frames);
                    let pcm = &bytes[i * 2 * channels..next * 2 * channels];
                    let peak = pcm
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| i16::from_le_bytes(*b).unsigned_abs())
                        .max()
                        .unwrap_or_default();
                    peaks[bin] = peaks[bin].max(peak as f32 / 32768.);
                    i = next;
                }
                Ok(())
            },
        );
        if result.is_err() {
            peaks.clear();
        }
        peaks
    };
    if stale() {
        return None;
    }
    let wave = Arc::new(Wave {
        path: path.to_owned(),
        modified,
        size,
        duration: length,
        peaks,
    });
    let mut cache = CACHE.lock().ok()?;
    cache.push_front(wave.clone());
    cache.truncate(32);
    Some(wave)
}

fn timeline_peaks(
    parts: &[Segment],
    first: &Path,
    raw: f64,
    total: f64,
    stale: impl Fn() -> bool,
) -> Option<Vec<f32>> {
    if total <= 0. || !total.is_finite() {
        return None;
    }
    let mut peaks = vec![0f32; 360];
    let mut cursor = 0.;
    let mut sources = std::collections::HashMap::new();
    for s in parts {
        if stale() {
            return None;
        }
        let wave = sources
            .entry(&s.path)
            .or_insert_with(|| source_peaks(&s.path, (s.path == first).then_some(raw), &stale));
        let end = cursor + s.duration();
        if let Some(wave) = wave
            && !wave.peaks.is_empty()
            && wave.duration > 0.
        {
            let ratio = wave.peaks.len() as f64 / wave.duration;
            let step = total / peaks.len() as f64;
            for (i, value) in peaks.iter_mut().enumerate() {
                let from = (step * i as f64).max(cursor);
                let to = (step * (i + 1) as f64).min(end);
                if from >= to {
                    continue;
                }
                let a = ((s.start + (from - cursor) * s.fx.rate()) * ratio) as usize;
                let b = (((s.start + (to - cursor) * s.fx.rate()) * ratio).ceil() as usize)
                    .min(wave.peaks.len());
                if let Some(samples) = wave.peaks.get(a..b) {
                    *value = (*value).max(
                        samples.iter().copied().fold(0., f32::max)
                            * s.fx.gain((from + to) * 0.5 - cursor, s.duration()) as f32,
                    );
                }
            }
        }
        cursor = end;
    }
    Some(peaks)
}

#[cfg(test)]
mod tests {
    use super::{Decoder, Overlay, overlay_at, overlay_rect};
    use std::path::Path;

    #[test]
    fn thumbnail_keys_follow_the_source_clock_and_inset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.mp4");
        std::fs::write(&path, b"fixture").unwrap();
        let trim = [super::Segment {
            fx: Default::default(),
            path: path.clone(),
            start: 2.,
            end: 5.,
        }];
        let inset = [Overlay {
            fx: crate::motion::Fx::pip(),
            path: path.clone(),
            at: 0.5,
            start: 0.,
            end: 2.,
        }];
        let mut stamps = std::collections::HashMap::new();
        let whole = super::thumb_key(Some(&path), &[], &[], 3., &mut stamps);
        let moved = super::thumb_key(Some(&path), &trim, &[], 1., &mut stamps);
        let with_inset = super::thumb_key(Some(&path), &trim, &inset, 1., &mut stamps);
        assert!(whole.is_some() && whole == moved && with_inset != whole);
        std::fs::write(&path, b"fixture updated").unwrap();
        stamps.clear();
        assert!(super::thumb_key(Some(&path), &[], &[], 3., &mut stamps) != whole);
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4"]
    fn reopened_timeline_reuses_thumbnails() {
        let path = std::path::PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let load = || {
            let (request, events) = super::start(Some(path.clone()), vec![], vec![], vec![]);
            request.send_blocking(0.).unwrap();
            let mut thumbnails = Vec::new();
            let mut first_frame = false;
            while thumbnails.len() < 10 || !first_frame {
                match events.recv_blocking().unwrap() {
                    super::Event::Thumb(image) => thumbnails.push(image),
                    super::Event::Frame(_) => first_frame = true,
                    super::Event::Error(e) => panic!("{e}"),
                    _ => {}
                }
            }
            thumbnails
        };
        let a = load();
        let b = load();
        assert!(
            a.iter()
                .zip(b)
                .all(|(left, right)| std::sync::Arc::ptr_eq(left, &right))
        );
    }

    #[test]
    fn inset_maps_trimmed_source_and_exclusive_end() {
        let items = [
            Overlay {
                fx: crate::motion::Fx::pip(),
                path: "one.mp4".into(),
                at: 1.,
                start: 9.,
                end: 11.,
            },
            Overlay {
                fx: crate::motion::Fx::pip(),
                path: "two.mp4".into(),
                at: 3.,
                start: 8.,
                end: 9.,
            },
        ];
        assert!(overlay_at(&items, 0.).is_none());
        assert_eq!(overlay_at(&items, 2.5), Some((Path::new("one.mp4"), 10.5)));
        assert_eq!(overlay_at(&items, 3.), Some((Path::new("two.mp4"), 8.)));
        assert!(overlay_at(&items, 4.).is_none());
        assert_eq!(overlay_rect(1000, 500), (640, 20, 320, 160));
        for n in 1..=256 {
            let (x, y, w, h) = overlay_rect(n, n);
            assert!(w > 0 && h > 0 && x + w <= n && y + h <= n);
        }
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4 at least 3 seconds long"]
    fn inset_changes_only_top_right_across_preview_sizes() {
        let items = [Overlay {
            fx: crate::motion::Fx::pip(),
            path: std::env::var_os("LEMON_TEST_VIDEO").unwrap().into(),
            at: 1.,
            start: 0.,
            end: 2.,
        }];
        let mut decoder = Decoder::open(None).unwrap();
        for limit in [160, 768, 1440] {
            let base = decoder.frame(&[], &[], 1.5, limit).unwrap();
            let frame = decoder.frame(&[], &items, 1.5, limit).unwrap();
            let (x, y, w, h) = overlay_rect(base.width(), base.height());
            assert_ne!(frame, base);
            for (i, j, pixel) in frame.enumerate_pixels() {
                if !(x..x + w).contains(&i) || !(y..y + h).contains(&j) {
                    assert_eq!(pixel, base.get_pixel(i, j));
                }
            }
        }
    }
}
