//! Rasterize reusable transparent title, subtitle, and color layers for the
//! Windows composition engine. Source media stays on disk throughout export.
use crate::{
    editor::Edit,
    engine::{self, Segment},
    transcript::Cue,
};
use fontdue::{
    Font,
    layout::{CoordinateSystem, HorizontalAlign, Layout, LayoutSettings, TextStyle},
};
use image::{Rgba, RgbaImage};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

type Layer = (PathBuf, f64, f64);

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".to_owned());
    }
    Ok(())
}

struct Preparation<'a> {
    cancel: &'a AtomicBool,
    progress: &'a dyn Fn(f32),
}

/// Packed straight alpha, matching GPUI's rgba().
pub fn tint(look: usize) -> u32 {
    match look {
        1 => 0xffac4730,
        2 => 0x528aff32,
        3 => 0x1a162545,
        _ => 0,
    }
}

pub(crate) fn font(index: usize) -> Result<Font, String> {
    let dir =
        PathBuf::from(std::env::var_os("SystemRoot").ok_or("Windows font directory unavailable.")?)
            .join("Fonts");
    let file = match index {
        1 => "georgia.ttf",
        2 => "consolab.ttf",
        _ => "segoeuib.ttf",
    };
    for candidate in [file, "segoeuib.ttf", "arialbd.ttf"] {
        if let Ok(data) = std::fs::read(dir.join(candidate))
            && let Ok(font) = Font::from_bytes(data, Default::default())
        {
            return Ok(font);
        }
    }
    Err("Could not load a Windows font for export.".into())
}

/// Straight-alpha source over a transparent PNG or the caption backing.
fn over(pixel: &mut Rgba<u8>, color: u8, alpha: u8) {
    let a = alpha as u32;
    let b = pixel[3] as u32 * (255 - a) / 255;
    let total = a + b;
    if total == 0 {
        return;
    }
    for v in &mut pixel.0[..3] {
        *v = ((a * color as u32 + b * (*v as u32)) / total) as u8;
    }
    pixel[3] = total as u8;
}

fn backing(canvas: &mut RgbaImage, left: i32, top: i32, right: i32, bottom: i32, r: i32) {
    let r = r.min((right - left) / 2).min((bottom - top) / 2).max(0);
    for y in top.max(0)..bottom.min(canvas.height() as i32) {
        for x in left.max(0)..right.min(canvas.width() as i32) {
            let dx = (left + r - x).max(x - right + r).max(0);
            let dy = (top + r - y).max(y - bottom + r).max(0);
            if dx * dx + dy * dy <= r * r {
                canvas.put_pixel(x as u32, y as u32, Rgba([17, 19, 25, 200]));
            }
        }
    }
}

pub(crate) fn text_image(
    size: (u32, u32),
    font: &Font,
    text: &str,
    caption: bool,
    progress: f32,
    cancel: &AtomicBool,
) -> Result<RgbaImage, String> {
    if text.len() > 16_384 {
        return Err("Split the long text into shorter captions.".into());
    }
    let (w, h) = (size.0 as f32, size.1 as f32);
    let mut scale = if caption {
        (h * 0.046).min(w * 0.065)
    } else {
        (h * 0.08).min(w * 0.10)
    };
    let mut layout = Layout::new(CoordinateSystem::PositiveYDown);
    loop {
        check(cancel)?;
        layout.reset(&LayoutSettings {
            x: w * 0.07,
            max_width: Some(w * 0.86),
            horizontal_align: HorizontalAlign::Center,
            line_height: 0.98,
            ..Default::default()
        });
        layout.append(&[font], &TextStyle::new(text, scale, 0));
        if layout.height() <= h * if caption { 0.38 } else { 0.6 } {
            break;
        }
        scale *= 0.88;
        if scale < 5. {
            return Err("Text does not fit the frame. Use shorter captions.".into());
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0f32, 0f32);
    for g in layout
        .glyphs()
        .iter()
        .filter(|g| g.width > 0 && g.height > 0)
    {
        x0 = x0.min(g.x);
        y0 = y0.min(g.y);
        x1 = x1.max(g.x + g.width as f32);
        y1 = y1.max(g.y + g.height as f32);
    }
    let mut image = RgbaImage::new(size.0, size.1);
    if x1 <= x0 || y1 <= y0 {
        return Ok(image);
    }
    let shift_x = ((w - x0 - x1) * 0.5).round() as i32;
    let shift_y = if caption {
        h * 0.91 - y1 - scale * 0.25
    } else {
        (h - y0 - y1) * 0.5 + h * 0.045 * (1. - progress).powi(2)
    }
    .round() as i32;
    if caption {
        backing(
            &mut image,
            (x0 - scale * 0.45) as i32 + shift_x,
            (y0 - scale * 0.25) as i32 + shift_y,
            (x1 + scale * 0.45) as i32 + shift_x,
            (y1 + scale * 0.25) as i32 + shift_y,
            (scale * 0.2) as i32,
        );
    }
    for g in layout
        .glyphs()
        .iter()
        .filter(|g| g.width > 0 && g.height > 0)
    {
        check(cancel)?;
        let (_, mask) = font.rasterize_config(g.key);
        let origin = (g.x as i32 + shift_x, g.y as i32 + shift_y);
        let offset = (scale * 0.04).round().max(1.) as i32;
        for (i, coverage) in mask.into_iter().enumerate() {
            if coverage == 0 {
                continue;
            }
            let x = origin.0 + (i % g.width) as i32;
            let y = origin.1 + (i / g.width) as i32;
            let alpha = (coverage as f32 * progress) as u8;
            if !caption
                && let Some(p) =
                    image.get_pixel_mut_checked((x + offset) as u32, (y + offset) as u32)
            {
                over(p, 0, alpha / 2);
            }
            if let Some(p) = image.get_pixel_mut_checked(x as u32, y as u32) {
                over(p, 255, alpha);
            }
        }
    }
    Ok(image)
}

fn save(path: PathBuf, image: RgbaImage) -> Result<PathBuf, String> {
    image
        .save(&path)
        .map_err(|e| format!("Could not write the overlay. {e}"))?;
    Ok(path)
}

fn color(dir: &Path, rgba: u32) -> Result<PathBuf, String> {
    let path = dir.join(format!("fill-{rgba:08x}.png"));
    if path.is_file() {
        return Ok(path);
    }
    save(
        path,
        RgbaImage::from_pixel(16, 16, Rgba(rgba.to_be_bytes())),
    )
}

fn transitions(
    parts: &[Segment],
    kind: usize,
    dir: &Path,
    layers: &mut Vec<Layer>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if !matches!(kind, 1 | 2) {
        return Ok(());
    }
    let rgb = if kind == 1 { 0 } else { 0xffffff00 };
    let mut at = 0.;
    for pair in parts.windows(2) {
        check(cancel)?;
        let left = pair[0].duration();
        let right = pair[1].duration();
        at += left;
        let half = 0.20f64.min(left * 0.5).min(right * 0.5);
        if half < 0.02 {
            continue;
        }
        let alphas: &[u32] = if half < 0.1 {
            &[100, 255, 100]
        } else {
            &[32, 106, 193, 255, 193, 106, 32]
        };
        let step = half * 2. / alphas.len() as f64;
        for (i, alpha) in alphas.iter().enumerate() {
            layers.push((
                color(dir, rgb | alpha)?,
                at - half + step * i as f64,
                at - half + step * (i + 1) as f64,
            ));
        }
    }
    Ok(())
}

fn captions(
    cues: &[Cue],
    total: f64,
    dir: &Path,
    size: (u32, u32),
    font: &Font,
    layers: &mut Vec<Layer>,
    job: &Preparation<'_>,
) -> Result<(), String> {
    // Flatten simultaneous cues into one readable caption block. Adjacent
    // non-overlapping intervals can share one Windows compositor layer.
    let mut events = Vec::new();
    for (index, cue) in cues.iter().enumerate() {
        check(job.cancel)?;
        let start = cue.start.max(0.);
        let end = cue.end.min(total);
        if !cue.start.is_finite()
            || !cue.end.is_finite()
            || start >= end
            || cue.text.trim().is_empty()
        {
            continue;
        }
        events.push((start, index, true));
        events.push((end, index, false));
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut active = BTreeMap::new();
    let mut images = HashMap::<String, PathBuf>::new();
    for (idx, pair) in events.windows(2).enumerate() {
        (job.progress)(0.06 + 0.13 * idx as f32 / events.len() as f32);
        check(job.cancel)?;
        let (start, index, show) = pair[0];
        if show {
            active.insert(index, cues[index].text.trim());
        } else {
            active.remove(&index);
        }
        let end = pair[1].0;
        if active.is_empty() || end - start < 0.001 {
            continue;
        }
        let text = active.values().copied().collect::<Vec<_>>().join("\n");
        let path = if let Some(p) = images.get(&text) {
            p.clone()
        } else {
            let p = save(
                dir.join(format!("cue-{idx}.png")),
                text_image(size, font, &text, true, 1., job.cancel)?,
            )?;
            images.insert(text, p.clone());
            p
        };
        layers.push((path, start, end));
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn render(parts: Vec<Segment>, edit: Edit, dest: PathBuf) -> Result<(), String> {
    render_job(parts, edit, dest, Arc::new(AtomicBool::new(false)), |_| {})
}

/// The first fifth covers local PNG preparation and the rest covers
/// composition and native encoding. 100% means the file is committed.
pub fn render_job(
    parts: Vec<Segment>,
    edit: Edit,
    dest: PathBuf,
    cancel: Arc<AtomicBool>,
    progress: impl Fn(f32) + Send + Sync + 'static,
) -> Result<(), String> {
    check(&cancel)?;
    let last = Cell::new(-1.);
    let emit = |p: f32| {
        let p = p.clamp(0., 1.);
        if p - last.get() >= 0.005 || (p == 1. && last.get() < 1.) {
            last.set(p);
            progress(p);
        }
    };
    let job = Preparation {
        cancel: &cancel,
        progress: &emit,
    };
    emit(0.);
    let first = parts.first().ok_or("Add a video to the timeline first.")?;
    if dest.exists() {
        return Err("Choose a new filename to keep the existing file.".into());
    }
    let total = crate::media::duration(&parts);
    if !total.is_finite() || total <= 0. {
        return Err("Invalid timeline duration.".into());
    }
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut layers = vec![];
    check(&cancel)?;
    let grade = tint(edit.style.look);
    if grade != 0 {
        layers.push((color(dir.path(), grade)?, 0., total));
    }
    let title = edit.title.trim();
    if !title.is_empty() || !edit.cues.is_empty() {
        let video = crate::video::open(first.path.clone())?;
        let (w, h) = (video.width, video.height);
        drop(video);
        // Bound decoded PNG memory for UHD exports and long transcripts.
        let limit = if edit.cues.len() > 100 { 960. } else { 1920. };
        let ratio = (limit / w.max(h) as f64).min(1.);
        let size = (
            ((w as f64 * ratio).round() as u32).max(2),
            ((h as f64 * ratio).round() as u32).max(2),
        );
        check(&cancel)?;
        let face = font(edit.style.font)?;
        if !title.is_empty() {
            let end = total.min(3.);
            let rise = 0.34f64.min(end * 0.5);
            let steps = (rise * 20.).round() as usize;
            let mut from = 0.;
            for n in 0..=steps {
                emit(0.01 + 0.05 * n as f32 / (steps + 1) as f32);
                check(&cancel)?;
                let progress = (n + 1) as f32 / (steps + 1) as f32;
                let to = if n == steps {
                    end
                } else {
                    rise * (n + 1) as f64 / steps as f64
                };
                let path = save(
                    dir.path().join(format!("title-{n}.png")),
                    text_image(size, &face, title, false, progress, &cancel)?,
                )?;
                layers.push((path, from, to));
                from = to;
            }
        }
        captions(
            &edit.cues,
            total,
            dir.path(),
            size,
            &face,
            &mut layers,
            &job,
        )?;
    }
    emit(0.19);
    check(&cancel)?;
    transitions(
        &parts,
        edit.style.transition,
        dir.path(),
        &mut layers,
        &cancel,
    )?;
    if !edit.graphics.is_empty()
        || !edit.music.is_empty()
        || !edit.overlays.is_empty()
        || parts.iter().any(|s| s.fx != Default::default())
    {
        return crate::motion::render(&parts, &edit, &dest, &layers, &cancel, &|p| {
            emit(0.2 + p * 0.8)
        })
        .map_err(|e| format!("{e:#}"));
    }
    engine::export_tracks_job(parts, dest, layers, vec![], &cancel, &|p| {
        emit(0.2 + p * 0.8)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    static RUNNING: AtomicBool = AtomicBool::new(false);
    #[test]
    fn pre_cancel_does_not_touch_files() {
        assert_eq!(
            render_job(
                vec![],
                Edit::default(),
                "ignored.mp4".into(),
                Arc::new(AtomicBool::new(true)),
                |_| panic!("unexpected progress")
            ),
            Err("Cancelled".to_owned())
        );
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4 at least 3 seconds long"]
    fn cancellation_and_progress_cover_caption_preparation_and_native_render() {
        let source = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let work = tempfile::tempdir().unwrap();
        let parts = vec![
            Segment {
                fx: Default::default(),
                path: source,
                start: 0.,
                end: 3.
            };
            2
        ];
        for (name, threshold) in [
            ("captions", 0.08),
            ("native", 0.34),
            ("commit", 0.99),
            ("complete", 2.),
        ] {
            let output = work.path().join(format!("{name}.mp4"));
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let events = Arc::new(std::sync::Mutex::new(Vec::new()));
            let capture = events.clone();
            let mut edit = Edit::default();
            if name == "captions" {
                for i in 0..8 {
                    edit.cues.push(Cue {
                        start: i as f64 * 0.5,
                        end: i as f64 * 0.5 + 0.4,
                        text: format!("Caption {i}"),
                    });
                }
            }
            let result = render_job(parts.clone(), edit, output.clone(), cancel, move |p| {
                capture.lock().unwrap().push(p);
                if p >= threshold {
                    stop.store(true, Ordering::Release)
                }
            });
            let values = events.lock().unwrap();
            eprintln!("{name}: {values:?}");
            assert!(values.windows(2).all(|w| w[0] < w[1]));
            assert!(values.iter().all(|v| (0.0..=1.0).contains(v)));
            assert_eq!(values.first(), Some(&0.));
            if threshold <= 1. {
                assert_eq!(result, Err("Cancelled".to_owned()));
                assert_ne!(values.last(), Some(&1.));
                assert!(!output.exists());
                assert_eq!(std::fs::read_dir(work.path()).unwrap().count(), 0);
            } else {
                result.unwrap();
                assert_eq!(values.last(), Some(&1.));
                assert!(crate::video::open(output).is_ok());
            }
        }
    }
    #[test]
    fn readable_caption_and_alpha() {
        let face = font(0).unwrap();
        let image = text_image((640, 360), &face, "Grüße\nLemon", true, 1., &RUNNING).unwrap();
        assert!(image.pixels().any(|p| p[3] == 255 && p[0] == 255));
        assert!(image.pixels().any(|p| p.0 == [17, 19, 25, 200]));
        assert!(
            image
                .enumerate_pixels()
                .all(|(_, y, p)| p[3] == 0 || y > 220 && y < 335)
        );
        let title = text_image((640, 360), &face, "Lemon", false, 1., &RUNNING).unwrap();
        assert!(
            title
                .enumerate_pixels()
                .any(|(_, y, p)| p[0] == 255 && y > 160 && y < 200)
        );
    }

    #[test]
    fn simultaneous_captions_share_one_layer() {
        let dir = tempfile::tempdir().unwrap();
        let face = font(1).unwrap();
        let cues = [
            Cue {
                start: 0.,
                end: 3.,
                text: "First".into(),
            },
            Cue {
                start: 1.,
                end: 2.,
                text: "Second".into(),
            },
        ];
        let mut layers = Vec::new();
        captions(
            &cues,
            3.,
            dir.path(),
            (640, 360),
            &face,
            &mut layers,
            &Preparation {
                cancel: &RUNNING,
                progress: &|_| {},
            },
        )
        .unwrap();
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0].0, layers[2].0);
        assert_ne!(layers[1].0, layers[2].0);
        assert!(layers.windows(2).all(|w| w[0].2 == w[1].1));
    }

    #[test]
    fn short_segments_limit_transition_duration() {
        let tmp = tempfile::tempdir().unwrap();
        let mut layers = Vec::new();
        let part = Segment {
            fx: Default::default(),
            path: "test".into(),
            start: 0.,
            end: 0.1,
        };
        transitions(
            &[part.clone(), part.clone(), part],
            1,
            tmp.path(),
            &mut layers,
            &RUNNING,
        )
        .unwrap();
        assert_eq!(layers.len(), 6);
        assert!(layers.windows(2).all(|w| w[0].2 <= w[1].1 + 0.00001));
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4 at least 3 seconds long"]
    fn parallel_exports_have_independent_timelines() {
        let source = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let jobs = [1., 2.].map(|end| {
            let path = source.clone();
            let output = temp.path().join(format!("duration-{end}.mp4"));
            std::thread::spawn(move || {
                render(
                    vec![Segment {
                        fx: Default::default(),
                        path,
                        start: 0.,
                        end,
                    }],
                    Edit::default(),
                    output.clone(),
                )
                .unwrap();
                let mut clip = crate::video::open(output).unwrap();
                assert!(
                    (clip.duration - end).abs() < 0.15,
                    "requested {end}, encoded {}",
                    clip.duration
                );
                clip.frame_bgra(0.5).unwrap();
            })
        });
        for job in jobs {
            job.join().unwrap()
        }
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4 at least 3 seconds long"]
    fn styled_export() {
        let source = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("result.mp4");
        let mut edit = Edit {
            title: "LEMON".into(),
            ..Default::default()
        };
        edit.cues.push(Cue {
            start: 0.,
            end: 2.,
            text: "Caption".into(),
        });
        edit.style.look = 1;
        edit.style.transition = 1;
        render(
            vec![
                Segment {
                    fx: Default::default(),
                    path: source.clone(),
                    start: 0.,
                    end: 1.,
                },
                Segment {
                    fx: Default::default(),
                    path: source,
                    start: 1.,
                    end: 2.,
                },
            ],
            edit,
            out.clone(),
        )
        .unwrap();
        let mut clip = crate::video::open(out).unwrap();
        let first = clip.frame_bgra(0.6).unwrap();
        let center = clip.frame_bgra(1.).unwrap();
        let after = clip.frame_bgra(1.4).unwrap();
        let has_text = |f: &RgbaImage, y: f32| {
            f.enumerate_pixels().any(|(x, row, p)| {
                (x as f32 / f.width() as f32 - 0.5).abs() < 0.2
                    && (row as f32 / f.height() as f32 - y).abs() < 0.045
                    && p[0] > 218
                    && p[1] > 218
                    && p[2] > 218
            })
        };
        assert!(has_text(&first, 0.5) && has_text(&after, 0.5));
        assert!(has_text(&first, 0.875));
        let black = center
            .pixels()
            .filter(|p| p[0] < 45 && p[1] < 45 && p[2] < 45)
            .count();
        assert!(black as f64 > 0.94 * center.len() as f64 / 4.);
    }
}
