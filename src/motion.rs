mod encode;
pub(crate) use encode::render;
// Normalized layer geometry and software compositing shared by preview and MP4.
use crate::editor::{Edit, Overlay};
use image::{Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, sync::atomic::AtomicBool};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Keyframe {
    pub at: f64,
    pub zoom: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Fx {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub volume: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub speed: f64,
    pub brightness: f64,
    pub contrast: f64,
    pub saturation: f64,
    pub keyframes: Vec<Keyframe>,
    pub mask: String,
    // Preserve the part of an existing fade that survives a trim.
    pub lead: f64,
    pub tail: f64,
}
impl Default for Fx {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            scale: 1.,
            rotation: 0.,
            opacity: 1.,
            volume: 1.,
            fade_in: 0.,
            fade_out: 0.,
            speed: 1.,
            brightness: 0.,
            contrast: 1.,
            saturation: 1.,
            keyframes: vec![],
            mask: String::new(),
            lead: 0.,
            tail: 0.,
        }
    }
}
impl Fx {
    pub fn pip() -> Self {
        Self {
            x: 0.8,
            y: 0.2,
            scale: 0.32,
            volume: 0.,
            ..Self::default()
        }
    }
    pub fn rate(&self) -> f64 {
        self.speed.clamp(0.5, 2.)
    }
    pub fn zoom(&self, t: f64) -> f64 {
        let mut before = None;
        let mut after = None;
        for k in &self.keyframes {
            if k.at <= t && before.is_none_or(|p: &Keyframe| p.at <= k.at) {
                before = Some(k)
            }
            if k.at > t && after.is_none_or(|p: &Keyframe| p.at > k.at) {
                after = Some(k)
            }
        }
        let (a, v) = before.map(|p| (p.at, p.zoom)).unwrap_or((0., 1.));
        after
            .map_or(v, |p| {
                v + (p.zoom - v) * ((t - a) / (p.at - a)).clamp(0., 1.)
            })
            .clamp(0.05, 16.)
    }
    pub fn envelope(&self, t: f64, d: f64) -> f64 {
        let fraction = |a: f64, b: f64| if b > 0. { (a / b).clamp(0., 1.) } else { 1. };
        fraction(t + self.lead, self.fade_in).min(fraction(d - t + self.tail, self.fade_out))
    }
    pub fn gain(&self, t: f64, d: f64) -> f64 {
        self.volume.clamp(0., 1.) * self.envelope(t, d)
    }
    pub fn sliced(&self, a: f64, b: f64, d: f64) -> Self {
        let mut fx = self.clone();
        if a <= 0.000001 && b >= d - 0.000001 {
            return fx;
        }
        if self.fade_in > 0. {
            fx.lead += a;
        }
        if self.fade_out > 0. {
            fx.tail += (d - b).max(0.);
        }
        if !self.keyframes.is_empty() {
            fx.keyframes = vec![Keyframe {
                at: 0.,
                zoom: self.zoom(a),
            }];
            fx.keyframes.extend(
                self.keyframes
                    .iter()
                    .filter(|p| p.at > a && p.at < b)
                    .map(|p| Keyframe {
                        at: p.at - a,
                        zoom: p.zoom,
                    }),
            );
            fx.keyframes.push(Keyframe {
                at: b - a,
                zoom: self.zoom(b),
            });
        }
        fx
    }
    fn plain(&self) -> bool {
        self.x == 0.5
            && self.y == 0.5
            && self.scale == 1.
            && self.rotation == 0.
            && self.opacity == 1.
            && self.brightness == 0.
            && self.contrast == 1.
            && self.saturation == 1.
            && self.fade_in == 0.
            && self.fade_out == 0.
            && self.keyframes.is_empty()
            && self.mask.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Graphic {
    pub at: f64,
    pub duration: f64,
    pub text: String,
    pub image: Option<PathBuf>,
    pub color: u32,
    pub font: usize,
    pub animation: String,
    pub fx: Fx,
    pub elapsed: f64,
}
impl Default for Graphic {
    fn default() -> Self {
        Self {
            at: 0.,
            duration: 3.,
            text: String::new(),
            image: None,
            color: 0xffffff,
            font: 0,
            animation: "none".into(),
            fx: Fx {
                scale: 0.3,
                ..Default::default()
            },
            elapsed: 0.,
        }
    }
}
impl Edit {
    pub(crate) fn slice_layers(&mut self, source: &Self, ranges: &[(f64, f64)]) {
        self.overlays.clear();
        self.music.clear();
        self.graphics.clear();
        let mut offset = 0.;
        for &(from, to) in ranges {
            for (layers, target) in [
                (&source.overlays, &mut self.overlays),
                (&source.music, &mut self.music),
            ] {
                for o in layers {
                    let a = from.max(o.at) - o.at;
                    let b = to.min(o.finish()) - o.at;
                    if b - a > 0.001 {
                        target.push(Overlay {
                            path: o.path.clone(),
                            at: offset + o.at + a - from,
                            start: o.start + a * o.fx.rate(),
                            end: o.start + b * o.fx.rate(),
                            fx: o.fx.sliced(a, b, o.duration()),
                        });
                    }
                }
            }
            for g in &source.graphics {
                let a = from.max(g.at) - g.at;
                let b = to.min(g.at + g.duration) - g.at;
                if b - a > 0.001 {
                    self.graphics.push(Graphic {
                        at: offset + g.at + a - from,
                        duration: b - a,
                        elapsed: g.elapsed + a,
                        fx: g.fx.sliced(a, b, g.duration),
                        ..g.clone()
                    });
                }
            }
            offset += to - from;
        }
    }
}

pub fn primary(frame: RgbaImage, fx: &Fx, t: f64, d: f64) -> RgbaImage {
    if fx.plain() {
        return frame;
    }
    let mut output = RgbaImage::from_pixel(frame.width(), frame.height(), Rgba([0, 0, 0, 255]));
    composite(&mut output, &frame, fx, t, d, false);
    output
}

// Inverse mapping keeps transformed edges closed even at fractional scales.
// Both source and destination use BGRA. The destination always stays opaque.
pub fn composite(dst: &mut RgbaImage, src: &RgbaImage, fx: &Fx, t: f64, d: f64, fit: bool) {
    let alpha = (fx.opacity * fx.envelope(t, d)).clamp(0., 1.) as f32;
    if alpha <= 0. {
        return;
    }
    let (w, h) = (dst.width() as f32, dst.height() as f32);
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    let m = (fx.scale * fx.zoom(t)).clamp(0.001, 32.) as f32;
    let (tw, th) = if fit {
        let scale = (w / sw).min(h / sh) * m;
        (sw * scale, sh * scale)
    } else {
        (w * m, h * m)
    };
    let (s, c) = (fx.rotation as f32).to_radians().sin_cos();
    let (cx, cy) = (w * fx.x as f32, h * fx.y as f32);
    // Snap the origin and extent independently, matching existing PiP placement.
    let (cx, cy, tw, th) = if fx.rotation == 0. {
        let (rw, rh) = (tw.round().max(1.), th.round().max(1.));
        (
            (cx - tw * 0.5).round() + rw * 0.5,
            (cy - th * 0.5).round() + rh * 0.5,
            rw,
            rh,
        )
    } else {
        (cx, cy, tw, th)
    };
    let (bw, bh) = (
        (tw * c.abs() + th * s.abs()) * 0.5,
        (tw * s.abs() + th * c.abs()) * 0.5,
    );
    let (xmin, xmax) = (
        (cx - bw).round() as usize,
        (cx + bw).round().min(w) as usize,
    );
    let (ymin, ymax) = (
        (cy - bh).round() as usize,
        (cy + bh).round().min(h) as usize,
    );
    if xmin >= xmax || ymin >= ymax {
        return;
    }
    let source = src.as_raw().as_chunks::<4>().0;
    let target = dst.as_mut().as_chunks_mut::<4>().0;
    let color = fx.brightness != 0. || fx.contrast != 1. || fx.saturation != 1.;
    let (contrast, offset, saturation) = (
        fx.contrast as f32,
        (127.5 * (1. - fx.contrast) + fx.brightness * 255.) as f32,
        fx.saturation as f32,
    );
    let circle = fx.mask == "circle";
    let rounded = fx.mask == "rounded";
    for y in ymin..ymax {
        let dy = y as f32 + 0.5 - cy;
        let row = y * w as usize;
        for (i, p) in target[row + xmin..row + xmax].iter_mut().enumerate() {
            let dx = (i + xmin) as f32 + 0.5 - cx;
            let u = (c * dx + s * dy) / tw + 0.5;
            let v = (c * dy - s * dx) / th + 0.5;
            if !(0.0..1.).contains(&u) || !(0.0..1.).contains(&v) {
                continue;
            }
            if circle && (u - 0.5).powi(2) + (v - 0.5).powi(2) > 0.25 {
                continue;
            }
            if rounded
                && ((u - 0.5).abs() - 0.38).max(0.).powi(2)
                    + ((v - 0.5).abs() - 0.38).max(0.).powi(2)
                    > 0.0144
            {
                continue;
            }
            let q = source[((v * sh) as usize).min(sh as usize - 1) * sw as usize
                + ((u * sw) as usize).min(sw as usize - 1)];
            if q[3] == 0 {
                continue;
            }
            if !color && alpha == 1. && q[3] == 255 {
                *p = q;
                continue;
            }
            let a = q[3] as f32 * alpha / 255.;
            let luma = q[0] as f32 * 0.0722 + q[1] as f32 * 0.7152 + q[2] as f32 * 0.2126;
            for ch in 0..3 {
                let z = if color {
                    ((luma + (q[ch] as f32 - luma) * saturation) * contrast + offset)
                        .clamp(0., 255.)
                } else {
                    q[ch] as f32
                };
                p[ch] = (p[ch] as f32 * (1. - a) + z * a + 0.5) as u8;
            }
        }
    }
}

#[derive(Default)]
pub struct Art {
    images: HashMap<usize, RgbaImage>,
}
impl Art {
    fn raster(g: &Graphic) -> Result<RgbaImage, String> {
        let mut img = if let Some(path) = &g.image {
            let reader = image::ImageReader::open(path)
                .map_err(|e| e.to_string())?
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut reader = reader;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(128 * 1024 * 1024);
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            reader.limits(limits);
            reader
                .decode()
                .map_err(|e| format!("Graphic image: {e}"))?
                .thumbnail(2048, 2048)
                .to_rgba8()
        } else if !g.text.trim().is_empty() {
            let font = crate::graphics::font(g.font)?;
            let img = crate::graphics::text_image(
                (1920, 1080),
                &font,
                &g.text,
                false,
                1.,
                &AtomicBool::new(false),
            )?;
            let (mut x0, mut y0, mut x1, mut y1) = (1920, 1080, 0, 0);
            for (x, y, _) in img.enumerate_pixels().filter(|(_, _, p)| p[3] > 0) {
                x0 = x0.min(x);
                x1 = x1.max(x + 1);
                y0 = y0.min(y);
                y1 = y1.max(y + 1);
            }
            if x1 <= x0 || y1 <= y0 {
                return Err("No visible characters in text layer".into());
            }
            image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image()
        } else {
            RgbaImage::from_pixel(1, 1, Rgba([255; 4]))
        };
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
            if g.image.is_none() {
                for i in 0..3 {
                    p[i] = (p[i] as u32 * ((g.color >> (8 * i)) & 255) / 255) as u8
                }
            }
        }
        Ok(img)
    }
    pub fn paint(
        &mut self,
        frame: &mut RgbaImage,
        graphics: &[Graphic],
        t: f64,
    ) -> Result<(), String> {
        let visible = |g: &Graphic| g.at <= t && t < g.at + g.duration;
        self.images
            .retain(|i, _| graphics.get(*i).is_some_and(visible));
        for (i, g) in graphics.iter().enumerate().filter(|(_, g)| visible(g)) {
            let img = match self.images.entry(i) {
                std::collections::hash_map::Entry::Occupied(v) => v.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => v.insert(Self::raster(g)?),
            };
            let mut fx = g.fx.clone();
            let local = t - g.at;
            let progress = ((local + g.elapsed) / 0.45).clamp(0., 1.);
            match g.animation.as_str() {
                "fade" => fx.opacity *= progress,
                "slide" => {
                    fx.y += 0.2 * (1. - progress).powi(3);
                    fx.opacity *= progress;
                }
                "bounce" => {
                    fx.scale *=
                        1. + 2.70158 * (progress - 1.).powi(3) + 1.70158 * (progress - 1.).powi(2)
                }
                _ => {}
            }
            composite(
                frame,
                img,
                &fx,
                local,
                g.duration,
                g.image.is_some() || !g.text.trim().is_empty(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::Segment, graphics, media, video};

    #[test]
    fn backward_compatible_overlay_and_segment() {
        let o: Overlay = serde_json::from_str(r#"{"path":"x","at":0,"start":0,"end":4}"#).unwrap();
        let s: Segment = serde_json::from_str(r#"{"path":"x","start":0,"end":4}"#).unwrap();
        assert_eq!(s.fx, Fx::default());
        assert_eq!(o.fx, Fx::pip());
    }
    #[test]
    fn slice_preserves_animation_speed_and_audio() {
        let fx = Fx {
            speed: 2.,
            fade_in: 2.,
            fade_out: 2.,
            keyframes: vec![Keyframe { at: 2., zoom: 2. }, Keyframe { at: 4., zoom: 1. }],
            ..Default::default()
        };
        let parts = vec![Segment {
            fx: fx.clone(),
            start: 1.,
            end: 9.,
            path: "test".into(),
        }];
        let g = Graphic {
            fx: fx.clone(),
            duration: 4.,
            ..Default::default()
        };
        let o = Overlay {
            fx: fx.clone(),
            start: 1.,
            end: 9.,
            ..Default::default()
        };
        let edit = Edit {
            overlays: vec![o.clone()],
            music: vec![o],
            graphics: vec![g],
            ..Default::default()
        };
        let clipped = edit.ranged(&parts, &[(1., 3.)]);
        assert_eq!(media::duration(&clipped.parts), 2.);
        assert_eq!(media::at(&clipped.parts, 0.5).unwrap().1, 4.);
        assert_eq!(clipped.overlays[0].start, 3.);
        assert_eq!(clipped.music[0].end, 7.);
        assert_eq!(clipped.graphics[0].duration, 2.);
        for at in [0., 0.25, 1., 1.5, 2.] {
            let out = &clipped.parts[0].fx;
            assert_eq!(out.zoom(at), fx.zoom(at + 1.));
            assert_eq!(out.gain(at, 2.), fx.gain(at + 1., 4.));
        }
    }
    #[test]
    fn graphics_have_timing_masks_and_alpha() {
        let mut canvas = RgbaImage::from_pixel(100, 100, Rgba([0, 0, 0, 255]));
        let mut art = Art::default();
        let graphics = [Graphic {
            at: 1.,
            duration: 1.,
            color: 0xff0000,
            fx: Fx {
                opacity: 0.5,
                mask: "circle".into(),
                ..Default::default()
            },
            ..Default::default()
        }];
        for t in [0.5, 2., 1.5] {
            art.paint(&mut canvas, &graphics, t).unwrap();
            assert_eq!(canvas.get_pixel(0, 0)[2], 0);
            assert_eq!(canvas.get_pixel(50, 50)[2], if t == 1.5 { 128 } else { 0 });
        }
    }
    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO and LEMON_TEST_WAV"]
    fn encode_motion_with_soundtrack() {
        let path: PathBuf = std::env::var_os("LEMON_TEST_VIDEO").unwrap().into();
        let music: PathBuf = std::env::var_os("LEMON_TEST_WAV").unwrap().into();
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("advanced.mp4");
        let segments = vec![Segment {
            fx: Fx {
                speed: 2.,
                brightness: 0.05,
                rotation: 10.,
                ..Default::default()
            },
            start: 0.,
            end: 2.,
            path: path.clone(),
        }];
        let edit = Edit {
            graphics: vec![Graphic {
                color: 0xff0000,
                animation: "slide".into(),
                ..Default::default()
            }],
            music: vec![Overlay {
                path: music,
                end: 1.,
                fx: Fx {
                    fade_in: 0.1,
                    ..Default::default()
                },
                ..Default::default()
            }],
            overlays: vec![
                Overlay {
                    path: path.clone(),
                    end: 1.,
                    ..Default::default()
                },
                Overlay {
                    path,
                    end: 1.,
                    fx: Fx {
                        x: 0.2,
                        ..Fx::pip()
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        graphics::render(segments, edit, output.clone()).unwrap();
        assert!(video::audio_duration(&output).is_ok());
        let mut result = video::open(output).unwrap();
        assert!((result.duration - 1.).abs() < 0.15);
        let picture = result.frame_bgra(0.55).unwrap();
        let center = picture.get_pixel(picture.width() / 2, picture.height() / 2);
        assert!(
            center[2] > 200 && center[0] < 50 && center[1] < 50,
            "{:?}",
            center
        );
    }
}
