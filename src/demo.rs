//! "Above the pass" — an original 18-second parallax shot. Pixels are BGRA for GPUI.
use image::RgbaImage;
use std::cell::RefCell;

type Color = [f32; 3];
fn mix(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0., 1.);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn rand(mut x: u32) -> f32 {
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846ca68b);
    (x ^ (x >> 16)) as f32 / u32::MAX as f32
}

fn noise(x: f32) -> f32 {
    let i = x.floor();
    let a = rand(i as i32 as u32);
    let b = rand((i as i32 + 1) as u32);
    a + (b - a) * (x - i)
}

fn crags(mut x: f32) -> f32 {
    let mut y = 0.;
    let mut scale = 0.085;
    for _ in 0..8 {
        y += scale * (noise(x) - 0.5);
        x = x * 2.09 + 3.1;
        scale *= 0.63;
    }
    y
}

fn sky(x: f32, y: f32) -> Color {
    let d = ((x - 0.742) * 1.778).hypot(y - 0.338);
    let top = mix([204., 85., 69.], [255., 154., 84.], y * 3.3);
    let mut color = mix(top, [255., 223., 159.], (y - 0.28) * 3.15);
    let cloud = noise(y * 97. + x * 1.4) * 0.65 + noise(y * 224. + x * 4.) * 0.35;
    color = mix(color, [255., 212., 156.], (cloud - 0.54) * 0.45);
    color = mix(color, [255., 220., 127.], 0.78 / (1. + d * d * 23.));
    color = mix(color, [255., 245., 177.], 0.35 / (1. + d * d * 145.));
    mix(color, [255., 251., 214.], (0.116 - d) * 400.)
}

// Each layer stores only opaque spans. Playback pans them using row copies.
struct Strip {
    x: usize,
    y: usize,
    bytes: Vec<u8>,
}
struct Layer {
    travel: usize,
    strips: Vec<Strip>,
}

fn ridge(layer: usize, x: f32) -> f32 {
    let shapes = [
        [
            0.46, 0.39, 0.43, 0.37, 0.47, 0.49, 0.52, 0.48, 0.54, 0.46, 0.43,
        ],
        [
            0.35, 0.44, 0.51, 0.57, 0.51, 0.59, 0.58, 0.55, 0.49, 0.38, 0.47,
        ],
        [
            0.55, 0.48, 0.37, 0.50, 0.57, 0.64, 0.70, 0.66, 0.56, 0.52, 0.43,
        ],
        [
            0.58, 0.62, 0.71, 0.77, 0.75, 0.69, 0.64, 0.55, 0.52, 0.43, 0.32,
        ],
        [
            0.42, 0.51, 0.59, 0.65, 0.76, 0.80, 0.85, 0.88, 0.83, 0.69, 0.66,
        ],
        [
            0.69, 0.77, 0.86, 0.94, 1.02, 0.97, 0.91, 0.83, 0.77, 0.65, 0.55,
        ],
        [
            0.59, 0.73, 0.81, 0.86, 0.96, 1.04, 1.1, 1.12, 1.15, 1.15, 1.18,
        ],
    ];
    let knots = shapes[layer];
    let n = (x * 10.).clamp(0., 10.);
    let i = (n as usize).min(9);
    let shape = knots[i] + (knots[i + 1] - knots[i]) * (n - i as f32);
    let jagged = crags(x * 16. + layer as f32 * 27.);
    shape + jagged * (if layer < 3 { 1.27 } else { 0.69 })
}

fn pine_forest(layer: usize, width: usize, height: usize, edge: &[f32]) -> Vec<bool> {
    let mut mask = vec![false; edge.len() * height];
    if layer < 4 {
        return mask;
    }
    let count = [430, 220, 106][layer - 4];
    for k in 0..count {
        let seed = k as u32 * 107 + layer as u32;
        let x = ((k as f32 + rand(seed)) * edge.len() as f32 / count as f32) as usize;
        let h = ((0.27 + rand(seed + 1) * 0.73) * width as f32 * 5.7 / count as f32).max(3.);
        let top = (edge[x] * height as f32 - h * 0.88) as usize;
        for y in top..(top + h as usize).min(height) {
            let t = (y - top) as f32 / h;
            let branches = (t * 10.).fract() * 0.45 + 0.55;
            let radius = h * t * 0.25 * branches;
            let left = x.saturating_sub((radius * (0.7 + rand(seed + y as u32) * 0.6)) as usize);
            let right = (x + (radius * (0.7 + rand(seed + 98 + y as u32) * 0.6)) as usize + 1)
                .min(edge.len());
            mask[y * edge.len() + left..y * edge.len() + right].fill(true);
        }
    }
    mask
}

fn build(width: usize, height: usize) -> Vec<Layer> {
    let colors = [
        [222., 144., 111.],
        [178., 115., 106.],
        [114., 100., 102.],
        [65., 84., 90.],
        [30., 68., 75.],
        [12., 46., 55.],
        [7., 29., 37.],
    ];
    let mut out = Vec::new();
    for (index, speed) in [0., 0.016, 0.027, 0.044, 0.067, 0.106, 0.16, 0.24]
        .into_iter()
        .enumerate()
    {
        let travel = (width as f32 * speed) as usize;
        let layer = index.saturating_sub(1);
        let mut strips = Vec::new();
        let len = width + travel;
        let u = |x: usize| (x as f32 - travel as f32 * 0.35) / width as f32;
        let edge: Vec<_> = (0..len)
            .map(|x| if index == 0 { 0. } else { ridge(layer, u(x)) })
            .collect();
        let trees = pine_forest(layer, width, height, &edge);
        for y in 0..height {
            let v = y as f32 / height as f32;
            let mut x = 0;
            while x < len {
                if v < edge[x] && !trees[y * len + x] {
                    x += 1;
                    continue;
                }
                let start = x;
                let mut bytes = Vec::new();
                while x < len && (v >= edge[x] || trees[y * len + x]) {
                    let color = if index == 0 {
                        sky(u(x), v)
                    } else {
                        let depth = (v - edge[x]).max(0.);
                        let foot = x.saturating_sub((depth * width as f32 * 0.22) as usize);
                        let slope = edge[(foot + 1).min(len - 1)] - edge[foot.saturating_sub(1)];
                        let light = (slope * width as f32 * 0.13 + 0.12).clamp(0., 1.);
                        let fog = (depth * 0.5 + (v - 0.45).max(0.) * 1.1).min(0.34);
                        let haze = mix(
                            [185., 169., 152.],
                            [255., 194., 134.],
                            1. - (u(x) - 0.74).abs() * 2.,
                        );
                        let amount = if layer < 3 {
                            fog + light * 0.22 / (1. + depth * 22.)
                        } else {
                            fog * (6 - layer) as f32 * 0.21
                        };
                        mix(colors[layer], haze, amount)
                    };
                    let seed = (y * len + x) as u32;
                    let grain = (rand(seed) + rand(seed ^ 0xdf9803) - 1.)
                        * if layer >= 4 { 8. } else { 14. };
                    bytes.extend_from_slice(&[
                        (color[2] + grain) as u8,
                        (color[1] + grain) as u8,
                        (color[0] + grain) as u8,
                        255,
                    ]);
                    x += 1;
                }
                strips.push(Strip { x: start, y, bytes });
            }
        }
        out.push(Layer { travel, strips });
    }
    out
}

thread_local! {
    static SCENE: RefCell<(usize,Vec<Layer>)> = const {RefCell::new((0,Vec::new()))};
}

pub fn frame(t: f64, width: u32) -> RgbaImage {
    let w = width.max(1) as usize;
    let h = (w * 9 / 16).max(1);
    let t = (t as f32).clamp(0., 18.);
    let mut pixels = vec![0u8; w * h * 4];
    SCENE.with_borrow_mut(|(cached, layers)| {
        if *cached != w {
            *layers = build(w, h);
            *cached = w;
        }
        for layer in layers {
            let shift = (layer.travel as f32 * t / 18.).round() as usize;
            for strip in &layer.strips {
                let left = strip.x.max(shift);
                let right = (strip.x + strip.bytes.len() / 4).min(shift + w);
                if left >= right {
                    continue;
                }
                let offset = (strip.y * w + left - shift) * 4;
                pixels[offset..offset + (right - left) * 4]
                    .copy_from_slice(&strip.bytes[(left - strip.x) * 4..(right - strip.x) * 4]);
            }
        }
    });
    for (i, (x, y, scale)) in [
        (0.22, 0.26, 1.),
        (0.173, 0.23, 0.73),
        (0.132, 0.194, 0.48),
        (0.11, 0.265, 0.56),
        (0.07, 0.24, 0.42),
        (0.185, 0.296, 0.55),
    ]
    .into_iter()
    .enumerate()
    {
        let phase = t * 3.8 + i as f32 * 2.;
        let cx = (x + 0.039 * t) * w as f32;
        let cy = (y + 0.024 * (phase * 0.17).sin()) * h as f32;
        let r = (scale * 0.016 * w as f32).max(1.);
        for dx in -(r as i32)..=r as i32 {
            let s = (dx as f32 / r).abs();
            let wing = s * (1.65 - s * 1.34) + phase.sin() * 0.31 * s;
            let fy = cy - r * wing;
            let weight = (r * 0.14 * (1. - s) + 0.43).min(3.);
            for dy in -3..=3 {
                let py = fy.floor() as isize + dy;
                let px = (cx + dx as f32) as isize;
                if py < 0 || py >= h as isize || px < 0 || px >= w as isize {
                    continue;
                }
                let a = (weight - (py as f32 - fy).abs()).clamp(0., 1.);
                let off = (py as usize * w + px as usize) * 4;
                for c in &mut pixels[off..off + 3] {
                    *c = (*c as f32 * (1. - a) + 39. * a) as u8
                }
            }
        }
    }
    RgbaImage::from_raw(w as u32, h as u32, pixels).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubbing_preserves_timing_and_opaque_frames() {
        let start = frame(0., 320);
        assert_eq!(start.dimensions(), (320, 180));
        assert!(start.pixels().all(|p| p[3] == 255));
        assert!(start != frame(9., 320));
        let _thumbnail = frame(18., 128);
        assert!(start == frame(0., 320));
    }
}
