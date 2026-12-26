//! Per-source, silent H.264 proxies. Source paths always remain on the edit
//! and in the library. Only preview readers resolve those paths to proxies.
use crate::video;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};
use windows::{
    Media::{
        MediaProperties::{AudioEncodingProperties, MediaEncodingProfile, VideoEncodingQuality},
        Transcoding::MediaTranscoder,
    },
    Storage::StorageFile,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};
use windows_future::{AsyncActionProgressHandler, AsyncStatus};

const LONG_SIDE: u32 = 854;
const PROFILE: u32 = 1;

// This is deliberately cheap on startup even for multi-GB originals.
pub(crate) fn stamp(path: &Path) -> Option<u64> {
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return None;
    }
    let mut hash = DefaultHasher::new();
    std::path::absolute(path).ok()?.hash(&mut hash);
    metadata.len().hash(&mut hash);
    metadata.modified().ok()?.hash(&mut hash);
    metadata.created().ok().hash(&mut hash);
    PROFILE.hash(&mut hash);
    Some(hash.finish())
}

fn folder() -> PathBuf {
    crate::file().with_file_name("cache").join("proxies")
}

#[derive(Serialize, Deserialize)]
struct Metadata {
    source: u64,
    width: u32,
    height: u32,
    duration: f64,
    bytes: u64,
}

fn lookup(root: &Path, key: u64) -> Option<(PathBuf, Metadata)> {
    let manifest = root.join(format!("{key:016x}.json"));
    if manifest.metadata().ok()?.len() > 4096 {
        return None;
    }
    let meta: Metadata = serde_json::from_slice(&fs::read(&manifest).ok()?).ok()?;
    let proxy = manifest.with_extension("mp4");
    if meta.source != key
        || !(1..=16384).contains(&meta.width)
        || !(1..=16384).contains(&meta.height)
        || meta.duration <= 0.
        || meta.bytes == 0
        || proxy.metadata().ok()?.len() != meta.bytes
    {
        return None;
    }
    Some((proxy, meta))
}

pub fn cached(path: &Path) -> Option<PathBuf> {
    lookup(&folder(), stamp(path)?).map(|(p, _)| p)
}

/// Report source dimensions and duration to the UI, even when the decoder
/// is reading a lower-resolution or slightly rounded proxy clock.
pub(crate) struct Preview {
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    reader: video::Video,
    fallback: Option<PathBuf>,
}

impl Preview {
    pub fn frame_preview(&mut self, seconds: f64, limit: u32) -> Result<image::RgbaImage, String> {
        let result = self.reader.frame_preview(seconds, limit);
        if result.is_err()
            && let Some(path) = self.fallback.take()
        {
            self.reader = video::open_preview(&path)?;
            return self.reader.frame_preview(seconds, limit);
        }
        result
    }

    pub fn source(path: &Path) -> Result<Self, String> {
        let reader = video::open_preview(path)?;
        Ok(Self {
            width: reader.width,
            height: reader.height,
            duration: reader.duration,
            reader,
            fallback: None,
        })
    }
}

fn open_at(path: &Path, root: &Path) -> Result<Preview, String> {
    if let Some((proxy, meta)) = stamp(path).and_then(|key| lookup(root, key))
        && let Ok(reader) = video::open_preview(&proxy)
        && (reader.duration - meta.duration).abs() < 0.25
    {
        return Ok(Preview {
            duration: meta.duration,
            width: meta.width,
            height: meta.height,
            reader,
            fallback: Some(path.to_owned()),
        });
    }
    Preview::source(path)
}

pub(crate) fn open(path: &Path) -> Result<Preview, String> {
    open_at(path, &folder())
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

fn storage(path: &Path) -> Result<StorageFile> {
    let full = std::path::absolute(path)?;
    Ok(StorageFile::GetFileFromPathAsync(&HSTRING::from(full.as_os_str()))?.get()?)
}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
    Ok(())
}
fn dimensions(width: u32, height: u32) -> (u32, u32) {
    let scale = (LONG_SIDE as f64 / width.max(height) as f64).min(1.);
    let even = |n: u32| ((n as f64 * scale / 2.).round() as u32 * 2).max(2);
    (even(width), even(height))
}

fn encode(
    source: &StorageFile,
    meta: &Metadata,
    root: &Path,
    accelerated: bool,
    cancel: &AtomicBool,
    progress: &impl Fn(f32),
) -> Result<tempfile::TempPath> {
    let dest = tempfile::Builder::new()
        .suffix(".mp4")
        .tempfile_in(root)?
        .into_temp_path();
    let transcoder = MediaTranscoder::new()?;
    transcoder.SetHardwareAccelerationEnabled(accelerated)?;
    transcoder.SetAlwaysReencode(true)?;
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD720p)?;
    // Original audio drives playback, transcription and waveform generation.
    profile.SetAudio(None::<&AudioEncodingProperties>)?;
    let video = profile.Video()?;
    let (w, h) = dimensions(meta.width, meta.height);
    video.SetWidth(w)?;
    video.SetHeight(h)?;
    video.SetBitrate((w * h * 6).clamp(450_000, 3_500_000))?;
    let pending = transcoder.PrepareFileTranscodeAsync(source, &storage(&dest)?, &profile)?;
    while pending.Status()? == AsyncStatus::Started {
        if cancel.load(Ordering::Acquire) {
            let _ = pending.Cancel();
            let _ = pending.get();
            bail!("Cancelled")
        }
        std::thread::sleep(Duration::from_millis(35));
    }
    let prepared = pending.get()?;
    ensure!(
        prepared.CanTranscode()?,
        "Cannot create preview (encoder error {})",
        prepared.FailureReason()?.0
    );
    check(cancel)?;
    let action = prepared.TranscodeAsync()?;
    let amount = Arc::new(AtomicU32::new(0));
    let value = amount.clone();
    action.SetProgress(&AsyncActionProgressHandler::<f64>::new(
        move |_, percent| {
            value.store((*percent * 100.) as u32, Ordering::Relaxed);
            Ok(())
        },
    ))?;
    while action.Status()? == AsyncStatus::Started {
        if cancel.load(Ordering::Acquire) {
            let _ = action.Cancel();
            let _ = action.get();
            bail!("Cancelled")
        }
        progress(0.04 + 0.9 * (amount.load(Ordering::Relaxed).min(10000) as f32 / 10000.));
        std::thread::sleep(Duration::from_millis(70));
    }
    action.GetResults()?;
    check(cancel)?;
    verify(&dest, meta)?;
    Ok(dest)
}

fn verify(path: &Path, meta: &Metadata) -> Result<()> {
    let mut reader = video::open(path.to_owned()).map_err(anyhow::Error::msg)?;
    ensure!(
        (reader.duration - meta.duration).abs() < 0.25,
        "Preview duration does not match original"
    );
    ensure!(
        (reader.width, reader.height) == dimensions(meta.width, meta.height),
        "Preview resolution does not match target"
    );
    reader.frame_preview(0., 128).map_err(anyhow::Error::msg)?;
    Ok(())
}

static ACTIVE: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Default::default);
struct Claim(u64);
impl Drop for Claim {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

fn build(path: &Path, root: &Path, cancel: &AtomicBool, progress: impl Fn(f32)) -> Result<PathBuf> {
    check(cancel)?;
    let key = stamp(path).context("Missing source video")?;
    // Concurrent jobs for different source files can encode in parallel.
    let _claim = loop {
        if ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).insert(key) {
            break Claim(key);
        }
        check(cancel)?;
        std::thread::sleep(Duration::from_millis(70));
    };
    check(cancel)?;
    if let Some((proxy, meta)) = lookup(root, key)
        && verify(&proxy, &meta).is_ok()
    {
        progress(1.);
        return Ok(proxy);
    }
    let source = video::open(path.to_owned()).map_err(anyhow::Error::msg)?;
    let mut meta = Metadata {
        source: key,
        width: source.width,
        height: source.height,
        duration: source.duration,
        bytes: 0,
    };
    drop(source);
    fs::create_dir_all(root)?;
    progress(0.02);
    check(cancel)?;
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let _apt = Apartment;
    let source = storage(path)?;
    let last = std::cell::Cell::new(0.02);
    let emit = |p: f32| {
        if p - last.get() >= 0.005 {
            last.set(p);
            progress(p)
        }
    };
    let staged = match encode(&source, &meta, root, true, cancel, &emit) {
        Ok(temp) => temp,
        Err(hw) => {
            check(cancel)?;
            encode(&source, &meta, root, false, cancel, &emit)
                .with_context(|| format!("Preview encoding failed (accelerated attempt: {hw})"))?
        }
    };
    progress(0.96);
    check(cancel)?;
    ensure!(
        stamp(path) == Some(key),
        "Original changed while creating preview"
    );
    meta.bytes = staged.metadata()?.len();
    let mut manifest = tempfile::NamedTempFile::new_in(root)?;
    manifest.write_all(&serde_json::to_vec(&meta)?)?;
    manifest.flush()?;
    let output = root.join(format!("{key:016x}.mp4"));
    // Publish only a verified MP4, then atomically commit the metadata last.
    staged.persist(&output)?;
    manifest.persist(output.with_extension("json"))?;
    progress(1.);
    Ok(output)
}
pub fn generate(
    path: &Path,
    cancel: Arc<AtomicBool>,
    progress: impl Fn(f32),
) -> Result<PathBuf, String> {
    build(path, &folder(), &cancel, progress).map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_and_early_cancel() {
        assert_eq!(dimensions(1920, 1080), (854, 480));
        assert_eq!(dimensions(1080, 1920), (480, 854));
        assert_eq!(dimensions(320, 240), (320, 240));
        assert!(
            generate(
                Path::new("missing"),
                Arc::new(AtomicBool::new(true)),
                |_| {}
            )
            .unwrap_err()
            .contains("Cancelled")
        );
    }
    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4"]
    fn cancellation_does_not_publish_partial_results() {
        let root = tempfile::tempdir().unwrap();
        let src = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let cancel = AtomicBool::new(false);
        let result = build(&src, root.path(), &cancel, |value| {
            if value >= 0.04 {
                cancel.store(true, Ordering::Release)
            }
        });
        assert!(result.unwrap_err().to_string().contains("Cancelled"));
        assert!(lookup(root.path(), stamp(&src).unwrap()).is_none());
    }
    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4"]
    fn proxy_is_decodable_reused_and_invalidated() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source.mp4");
        fs::copy(std::env::var_os("LEMON_TEST_VIDEO").unwrap(), &src).unwrap();
        let key = stamp(&src).unwrap();
        let cancel = AtomicBool::new(false);
        let progress = std::cell::Cell::new(0.);
        let proxy = build(&src, root.path(), &cancel, |p| {
            assert!(p >= progress.get() && p <= 1.);
            progress.set(p)
        })
        .unwrap();
        assert_eq!(progress.get(), 1.);
        assert_eq!(
            build(&src, root.path(), &cancel, |p| assert_eq!(p, 1.)).unwrap(),
            proxy
        );
        let mut reader = open_at(&src, root.path()).unwrap();
        assert!(reader.fallback.is_some());
        let original = video::open(src.clone()).unwrap();
        assert_eq!(
            (reader.width, reader.height, reader.duration),
            (original.width, original.height, original.duration)
        );
        assert_eq!(
            reader.frame_preview(1., 1440).unwrap().dimensions(),
            dimensions(original.width, original.height)
        );
        drop(reader);
        drop(original);
        fs::write(proxy, b"corrupt").unwrap();
        assert!(lookup(root.path(), key).is_none());
        assert!(open_at(&src, root.path()).unwrap().fallback.is_none());
        fs::write(&src, b"new source").unwrap();
        assert_ne!(stamp(&src), Some(key));
    }
}
