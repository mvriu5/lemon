//! Local, source-time media analysis. The video decoder, PCM reader and speech
//! recognizer run sequentially on a job thread, never on GPUI’s render thread.
//! Only compact per-sample scores, timestamps and text survive decoding.
use crate::{
    transcript::{self, Cue},
    video,
};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[path = "analysis/audio.rs"]
mod audio;
#[path = "analysis/visual.rs"]
mod visual;

#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Report {
    pub scenes: Vec<f64>,
    pub speech: Vec<Cue>,
    pub silences: Vec<(f64, f64)>,
    pub highlights: Vec<(f64, f64)>,
    pub tags: Vec<String>,
    pub warning: Option<String>,
}

/// Reference metadata stays visual. Never transcribe reference audio.
pub fn reference_summary(path: &std::path::Path, cancel: &AtomicBool) -> Result<String, String> {
    let mut reader = video::open(path.to_owned())?;
    let samples = visual::sampled(&mut reader, cancel, &|_| {}, 48)?;
    let mut report = Report::default();
    visual::describe(&samples, &mut report);
    Ok(format!(
        "Estimated {} shots over {:.1}s from {} samples (fast cuts may be missed). {}",
        report.scenes.len(),
        reader.duration,
        samples.len(),
        report.tags.join(", ")
    ))
}

impl Report {
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        // Match all keywords in any order, including across cue boundaries.
        query.split_whitespace().all(|word| {
            let term = word.trim_start_matches('#');
            let alias = match term {
                "hochformat" => "portrait",
                "querformat" => "landscape",
                "quadratisch" => "square",
                "sprache" | "gesprochen" | "dialog" => "speech",
                "stumm" | "lautlos" => "silent",
                "pausen" | "pause" | "stille" => "pauses",
                "bewegung" => "motion",
                "ruhig" => "steady",
                "dunkel" => "dark",
                "hell" => "bright",
                "szenen" | "schnitte" => "scenes",
                "farbig" | "bunt" => "colorful",
                "schwarzweiß" => "monochrome",
                _ => term,
            };
            self.tags
                .iter()
                .any(|tag| tag.to_lowercase().contains(alias))
                || self
                    .speech
                    .iter()
                    .any(|cue| cue.text.to_lowercase().contains(term))
        })
    }

    /// A bounded summary for the project context. Transcripts stay local unless
    /// the user explicitly attaches speech text to a prompt.
    pub fn summary(&self) -> String {
        let ranges = |items: &[(f64, f64)]| {
            items
                .iter()
                .take(6)
                .map(|(a, b)| format!("{a:.2}–{b:.2}s"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut parts = self.tags.clone();
        if !self.scenes.is_empty() {
            let starts = self
                .scenes
                .iter()
                .take(10)
                .map(|t| format!("{t:.2}s"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("Scene starts ({}) {}", self.scenes.len(), starts))
        }
        if !self.highlights.is_empty() {
            parts.push(format!("Highlights {}", ranges(&self.highlights)))
        }
        if !self.silences.is_empty() {
            parts.push(format!(
                "Quiet ranges ({}) {}",
                self.silences.len(),
                ranges(&self.silences)
            ))
        }
        if !self.speech.is_empty() {
            parts.push(format!("{} transcript cues", self.speech.len()))
        }
        parts.join(" · ")
    }
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Cancelled.".into())
    } else {
        Ok(())
    }
}

fn analysis_profile() -> DefaultHasher {
    let mut hash = DefaultHasher::new();
    "source-analysis-v1".hash(&mut hash);
    for key in ["LEMON_WHISPER_CLI", "LEMON_WHISPER_MODEL"] {
        let setting = env::var_os(key);
        setting.hash(&mut hash);
        if let Some(path) = setting
            && let Ok(meta) = fs::metadata(path)
        {
            meta.len().hash(&mut hash);
            meta.modified().ok().hash(&mut hash);
        }
    }
    hash
}

// Imported copies are immutable inside Lemon. A second directory entry for
// the report skips rereading multi-GB source files on every project open.
// Keep full content checks for files linked outside the managed library.
fn managed_alias(root: &Path, path: &Path) -> Option<PathBuf> {
    if !path.starts_with(root.parent()?.parent()?.join("media")) {
        return None;
    }
    let mut hash = analysis_profile();
    crate::proxy::stamp(path)?.hash(&mut hash);
    Some(root.join(format!("import-{:016x}.json", hash.finish())))
}
fn link_report(cache: &Path, alias: Option<&Path>) {
    if let Some(alias) = alias {
        // Filesystems without hard links still use the content cache.
        let _ = fs::hard_link(cache, alias);
    }
}

// Read the whole compressed source once, chunked. A copied or renamed video
// reuses its analysis; editing the middle of a same-size file invalidates it.
// The hash is only a local cache key, not an integrity or security check.
fn cache_key(path: &Path, cancel: &AtomicBool, progress: &impl Fn(f32)) -> Result<String, String> {
    let mut hash = analysis_profile();
    let mut source = fs::File::open(path).map_err(|e| e.to_string())?;
    let size = source.metadata().map_err(|e| e.to_string())?.len();
    size.hash(&mut hash);
    let mut buf = vec![0; 512 * 1024];
    let mut remaining = size;
    let mut last = 0.;
    while remaining > 0 {
        check(cancel)?;
        let n = remaining.min(buf.len() as u64) as usize;
        source
            .read_exact(&mut buf[..n])
            .map_err(|e| e.to_string())?;
        hash.write(&buf[..n]);
        remaining -= n as u64;
        let fraction = 0.05 * (1. - remaining as f32 / size as f32);
        if fraction - last >= 0.005 {
            progress(fraction);
            last = fraction
        }
    }
    Ok(format!("{:016x}-{size}.json", hash.finish()))
}

const MAX_CACHE_BYTES: u64 = 32 * 1024 * 1024;
fn cached(path: &Path) -> Option<Report> {
    let file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > MAX_CACHE_BYTES {
        return None;
    }
    let report: Report = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
    (report.scenes.first() == Some(&0.) && !report.tags.is_empty()).then_some(report)
}
fn persist(path: &Path, report: &Report) -> std::io::Result<()> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    let mut writer = std::io::BufWriter::new(&mut f);
    serde_json::to_writer(&mut writer, report)?;
    writer.flush()?;
    drop(writer);
    if f.as_file().metadata()?.len() <= MAX_CACHE_BYTES {
        f.persist(path)?;
    }
    Ok(())
}

pub fn analyze(
    path: &Path,
    cancel: Arc<AtomicBool>,
    progress: impl Fn(f32),
) -> Result<Report, String> {
    let root = crate::file()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("cache")
        .join("analysis");
    analyze_in(path, root, cancel, progress)
}

fn analyze_in(
    path: &Path,
    root: PathBuf,
    cancel: Arc<AtomicBool>,
    progress: impl Fn(f32),
) -> Result<Report, String> {
    check(&cancel)?;
    progress(0.);
    let initial = fs::metadata(path).map_err(|e| e.to_string())?;
    let alias = managed_alias(&root, path);
    if let Some(report) = alias.as_deref().and_then(cached) {
        check(&cancel)?;
        progress(1.);
        return Ok(report);
    }
    let cache = root.join(cache_key(path, &cancel, &progress)?);
    check(&cancel)?;
    if let Some(report) = cached(&cache) {
        link_report(&cache, alias.as_deref());
        progress(1.);
        return Ok(report);
    }
    let mut report = Report::default();
    let mut reader = video::open_preview(path)?;
    let d = reader.duration;
    let (w, h) = (reader.width, reader.height);
    report.tags.push(
        match w.cmp(&h) {
            std::cmp::Ordering::Greater => "Landscape",
            std::cmp::Ordering::Less => "Portrait",
            _ => "Square",
        }
        .into(),
    );
    if w.max(h) >= 3840 {
        report.tags.push("4K".into())
    } else if w.max(h) >= 1280 {
        report.tags.push("HD".into())
    }
    progress(0.05);
    let samples = visual::scan(&mut reader, &cancel, &progress)?;
    drop(reader);
    visual::describe(&samples, &mut report);
    check(&cancel)?;
    progress(0.65);
    let mut warnings = vec![];
    let mut cacheable = true;
    let envelope = match audio::read(path, d, &cancel, &progress) {
        Ok(levels) => Some(levels),
        Err(error) => {
            check(&cancel)?;
            if error.contains("No audio track") {
                report.tags.push("Silent".into());
                report.tags.push("No audio track".into());
            } else {
                warnings.push(format!("Audio unavailable. {error}"));
                cacheable = false;
            }
            None
        }
    };
    progress(0.8);
    check(&cancel)?;
    if let Some(levels) = &envelope {
        if levels.audible() {
            report.tags.push("Audio".into());
            match transcript::transcribe(path, cancel.clone()) {
                Ok(mut cues) => {
                    for cue in &mut cues {
                        cue.start = cue.start.clamp(0., d);
                        cue.end = cue.end.clamp(0., d);
                    }
                    cues.retain(|c| c.end > c.start && !c.text.trim().is_empty());
                    if !cues.is_empty() {
                        report.tags.push("Speech".into())
                    }
                    report.speech = cues;
                }
                Err(error) => {
                    check(&cancel)?;
                    // A missing recognizer must not poison the next analysis.
                    cacheable = false;
                    warnings.push(error)
                }
            }
            report.silences = levels.pauses(&report.speech);
            if !report.silences.is_empty() {
                report.tags.push("Pauses".into())
            }
        } else {
            report.tags.push("Silent".into())
        }
    }
    progress(0.98);
    check(&cancel)?;
    report.highlights = visual::highlights(&samples, d, &report, envelope.as_ref());
    let current = fs::metadata(path).map_err(|e| e.to_string())?;
    if initial.len() != current.len() || initial.modified().ok() != current.modified().ok() {
        return Err("Source changed during analysis. Analyze this video again.".into());
    }
    check(&cancel)?;
    if cacheable {
        if persist(&cache, &report).is_err() {
            warnings.push("Couldn't save the local analysis cache.".into())
        } else {
            link_report(&cache, alias.as_deref())
        }
    }
    if !warnings.is_empty() {
        report.warning = Some(warnings.join(" "))
    }
    progress(1.);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn keyword_search_across_tags_and_transcript() {
        let report = Report {
            tags: vec!["Speech".into(), "Portrait".into()],
            speech: vec![
                Cue {
                    start: 0.,
                    end: 1.,
                    text: "Ein schöner".into(),
                },
                Cue {
                    start: 1.,
                    end: 2.,
                    text: "Frühling".into(),
                },
            ],
            ..Default::default()
        };
        assert!(report.matches("#hochformat Frühling SCHÖNER"));
        assert!(!report.matches("landscape"));
        assert!(!report.summary().contains("Frühling"));
    }

    #[test]
    fn persistent_cache_depends_on_content_and_recovers_from_invalid_json() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("original");
        let b = dir.path().join("copy");
        let mut data = vec![1; 1_200_000];
        fs::write(&a, &data).unwrap();
        fs::copy(&a, &b).unwrap();
        let key = |path| cache_key(path, &AtomicBool::new(false), &|_| {}).unwrap();
        let original = key(&a);
        assert_eq!(original, key(&b));
        data[600_000] = 2;
        fs::write(&b, &data).unwrap();
        assert_ne!(original, key(&b));
        let file = dir.path().join(original);
        fs::write(&file, b"{").unwrap();
        assert!(cached(&file).is_none());
        let report = Report {
            scenes: vec![0.],
            tags: vec!["Portrait".into()],
            ..Default::default()
        };
        persist(&file, &report).unwrap();
        assert_eq!(cached(&file), Some(report));
    }

    #[test]
    fn managed_report_can_reopen_without_reading_source_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("cache/analysis");
        let media = dir.path().join("media");
        fs::create_dir_all(&media).unwrap();
        let path = media.join("take.mp4");
        fs::write(&path, b"fixture").unwrap();
        let cached_report = Report {
            scenes: vec![0.],
            tags: vec!["HD".into()],
            ..Default::default()
        };
        let alias = managed_alias(&root, &path).unwrap();
        let cache = root.join("fixture.json");
        persist(&cache, &cached_report).unwrap();
        link_report(&cache, Some(&alias));
        if !alias.exists() {
            persist(&alias, &cached_report).unwrap()
        }
        let result = analyze_in(&path, root.clone(), Default::default(), |p| {
            assert!(p == 0. || p == 1.)
        })
        .unwrap();
        assert_eq!(result, cached_report);
        fs::write(&path, b"changed video").unwrap();
        assert_ne!(alias, managed_alias(&root, &path).unwrap());
        assert!(managed_alias(&root, &dir.path().join("linked.mp4")).is_none());
    }

    #[test]
    fn cancelled_job_skips_file_access() {
        let cancel = Arc::new(AtomicBool::new(true));
        assert_eq!(
            analyze(Path::new("missing"), cancel, |_| panic!()).unwrap_err(),
            "Cancelled."
        );
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to target/flower.mp4"]
    fn detects_hard_cuts_on_render_and_reuses_report() {
        let path = PathBuf::from(env::var_os("LEMON_TEST_VIDEO").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("white.png");
        image::RgbaImage::from_pixel(320, 180, image::Rgba([255; 4]))
            .save(&image)
            .unwrap();
        let mp4 = dir.path().join("fixture.mp4");
        crate::engine::export_layers(
            vec![crate::engine::Segment {
                fx: Default::default(),
                path,
                start: 0.,
                end: 3.,
            }],
            mp4.clone(),
            vec![(image, 1.1, 2.2)],
        )
        .unwrap();
        let scan = |hit| {
            let last = Cell::new(0.);
            let report = analyze_in(&mp4, dir.path().join("cache"), Default::default(), |p| {
                assert!(p >= last.get() && p <= 1.);
                if hit {
                    assert!(p <= 0.05 || p == 1.)
                }
                last.set(p);
            })
            .unwrap();
            assert_eq!(last.get(), 1.);
            report
        };
        let report = scan(false);
        assert!(
            report.scenes.iter().any(|&s| (s - 1.1).abs() < 0.2),
            "{report:?}"
        );
        assert!(
            report.scenes.iter().any(|&s| (s - 2.2).abs() < 0.2),
            "{report:?}"
        );
        assert!(!report.highlights.is_empty());
        assert!(report.matches("silent"));
        assert_eq!(scan(true).summary(), report.summary());
    }
}
