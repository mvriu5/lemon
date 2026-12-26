//! Agent instructions reference project indices only. Never deserialize file
//! paths, shell commands or executable markup from a model response.
use super::*;
use crate::motion::{Fx, Graphic, Keyframe};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Direction {
    pub kind: String,
    pub index: usize,
    pub at: f64,
    pub duration: f64,
    text: String,
    animation: String,
    color: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    scale: Option<f64>,
    rotation: Option<f64>,
    opacity: Option<f64>,
    mask: Option<String>,
    volume: Option<f64>,
    brightness: Option<f64>,
    contrast: Option<f64>,
    saturation: Option<f64>,
    fade_in: Option<f64>,
    fade_out: Option<f64>,
    keyframes: Option<Vec<Keyframe>>,
}
impl Direction {
    pub fn parse(input: &str) -> Option<Self> {
        let value: Self = serde_json::from_str(input).ok()?;
        value.valid().then_some(value)
    }
    pub fn asset(&self) -> bool {
        matches!(self.kind.as_str(), "image" | "music")
    }
    fn valid(&self) -> bool {
        let unit = |n: Option<f64>| n.is_none_or(|v| (0.0..=1.0).contains(&v));
        let positive = |n: Option<f64>| n.is_none_or(|v| (0.0..=2.0).contains(&v));
        let fade = |n: Option<f64>| n.is_none_or(|v| (0.0..=3600.0).contains(&v));
        let kind = match self.kind.as_str() {
            "text" => !self.text.trim().is_empty() && self.text.chars().count() <= 300,
            "shape" => true,
            "clip" | "overlay" | "image" | "music" => self.index > 0,
            _ => false,
        };
        kind && (self.kind == "clip"
            || (self.at >= 0. && self.duration >= 0.04 && self.duration.is_finite()))
            && [self.x, self.y, self.opacity, self.volume]
                .into_iter()
                .all(unit)
            && positive(self.contrast)
            && positive(self.saturation)
            && self.brightness.is_none_or(|v| v.abs() <= 1.)
            && self.rotation.is_none_or(|v| v.abs() <= 360.)
            && self.scale.is_none_or(|v| (0.02..=4.).contains(&v))
            && fade(self.fade_in)
            && fade(self.fade_out)
            && matches!(
                self.animation.as_str(),
                "" | "none" | "fade" | "slide" | "bounce"
            )
            && self
                .mask
                .as_deref()
                .is_none_or(|s| matches!(s, "none" | "circle" | "rounded"))
            && self
                .color
                .as_deref()
                .is_none_or(|s| s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()))
            && self.keyframes.as_ref().is_none_or(|keys| {
                keys.len() <= 14
                    && keys.windows(2).all(|w| w[0].at < w[1].at)
                    && keys
                        .iter()
                        .all(|k| k.at >= 0. && (0.05..=8.).contains(&k.zoom))
            })
    }
    pub fn label(&self) -> String {
        if self.kind == "clip" {
            let mut props = vec![];
            macro_rules! show { ($($field:ident),*)=>{$(if let Some(value)=&self.$field {props.push(format!("{} {value}",stringify!($field)))})*}; }
            show!(
                scale, x, y, rotation, mask, opacity, volume, fade_in, fade_out, brightness,
                contrast, saturation
            );
            if let Some(k) = &self.keyframes {
                props.push(format!("{} zoom keys", k.len()))
            }
            format!("Clip {} · {}", self.index, props.join(", "))
        } else {
            let detail = if self.index > 0 {
                format!("#{}", self.index)
            } else {
                self.text.clone()
            };
            format!(
                "{} {} · {:.2}–{:.2}s {}",
                self.kind,
                detail,
                self.at,
                self.at + self.duration,
                self.animation
            )
        }
    }
    fn patch(&self, fx: &mut Fx, d: f64) -> Result<(), String> {
        if let Some(keys) = &self.keyframes {
            if keys.iter().any(|k| k.at > d + 0.001) {
                return Err("Zoom key outside clip.".into());
            }
            fx.keyframes = keys.clone();
        }
        macro_rules! prop { ($($key:ident),*)=>{$(if let Some(value)=&self.$key {fx.$key=value.clone()})*}; }
        prop!(
            x, y, scale, rotation, mask, opacity, volume, brightness, contrast, saturation,
            fade_in, fade_out
        );
        if self.fade_in.is_some() {
            fx.lead = 0.
        }
        if self.fade_out.is_some() {
            fx.tail = 0.
        }
        Ok(())
    }
    pub fn apply(
        &self,
        c: &mut Chat,
        d: f64,
        plan: &review::Plan,
        catalog: &[library::Clip],
    ) -> Result<(), String> {
        if !self.valid() || (self.kind != "clip" && self.at + self.duration > d + 0.001) {
            return Err("Check layer timing and settings.".into());
        }
        let edit = &mut c.edit;
        if self.kind == "clip" {
            let p = edit
                .parts
                .get_mut(self.index - 1)
                .ok_or("Select an existing timeline clip.")?;
            let len = p.duration();
            return self.patch(&mut p.fx, len);
        }
        let asset = || {
            plan.assets
                .iter()
                .find(|(i, _)| *i == self.index)
                .map(|(_, p)| p.clone())
                .ok_or("File is unavailable.")
        };
        match self.kind.as_str() {
            "overlay" | "music" => {
                let music = self.kind == "music";
                let (path, mut fx) = if music {
                    let path = asset()?;
                    if video::audio_duration(&path)? + 0.001 < self.duration {
                        return Err("Music is too short.".into());
                    }
                    (path, Fx::default())
                } else {
                    let clip = plan
                        .sources
                        .iter()
                        .find(|(i, _)| *i == self.index)
                        .and_then(|(_, p)| catalog.iter().find(|v| &v.path == p))
                        .ok_or("Video is unavailable.")?;
                    if clip.duration + 0.001 < self.duration {
                        return Err("Overlay is too short.".into());
                    }
                    (clip.path.clone(), Fx::pip())
                };
                self.patch(&mut fx, self.duration)?;
                let layer = editor::Overlay {
                    path,
                    at: self.at,
                    start: 0.,
                    end: self.duration,
                    fx,
                };
                if music {
                    edit.music.push(layer)
                } else {
                    edit.overlays.push(layer)
                }
            }
            _ => {
                let mut g = Graphic {
                    at: self.at,
                    duration: self.duration,
                    animation: self.animation.clone(),
                    ..Default::default()
                };
                if self.kind == "image" {
                    let p = asset()?;
                    let (w, h) =
                        image::image_dimensions(&p).map_err(|_| "Select a PNG or JPEG file.")?;
                    if w as u64 * h as u64 > 40_000_000 {
                        return Err("Image too large.".into());
                    }
                    g.image = Some(p);
                } else if self.kind == "text" {
                    g.text = self.text.clone();
                }
                if let Some(s) = &self.color {
                    g.color = u32::from_str_radix(s, 16).map_err(|_| "Invalid color.")?;
                }
                self.patch(&mut g.fx, self.duration)?;
                edit.graphics.push(g)
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn rejects_untrusted_paths_and_bad_motion() {
        for raw in [
            r#"{"kind":"image","duration":1,"index":1,"path":"file"}"#,
            r#"{"kind":"clip","index":1,"scale":-2}"#,
            r#"{"kind":"clip","index":1,"keyframes":[{"at":2,"zoom":1},{"at":1,"zoom":2}]}"#,
        ] {
            assert!(Direction::parse(raw).is_none());
        }
    }
    #[::core::prelude::v1::test]
    fn text_layer_is_bounded_by_cut() {
        let d = Direction::parse(
            r#"{"kind":"text","duration":2,"text":"Hello","animation":"slide","x":0.25}"#,
        )
        .unwrap();
        let mut c = Chat::default();
        let p = review::Plan::new(0, 0, vec![], &[]);
        assert!(d.apply(&mut c, 1., &p, &[]).is_err());
        d.apply(&mut c, 2., &p, &[]).unwrap();
        assert_eq!(c.edit.graphics[0].fx.x, 0.25);
    }
}
