//! Native playback, audio analysis and timeline rendering. Blocking operations
//! run on worker threads, each with its own Windows Runtime apartment.
#[path = "engine/demo.rs"]
mod demo;
pub use demo::render_demo;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::{Rect, TimeSpan},
    Media::{
        Core::MediaSource,
        Editing::{
            MediaClip, MediaComposition, MediaOverlay, MediaOverlayLayer, MediaTrimmingPreference,
        },
        MediaProperties::{MediaEncodingProfile, VideoEncodingQuality},
        Playback::{MediaPlaybackState, MediaPlayer},
        Transcoding::TranscodeFailureReason,
    },
    Storage::StorageFile,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};
use windows_future::{AsyncOperationProgressHandler, AsyncStatus};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Segment {
    #[serde(default)]
    pub fx: crate::motion::Fx,
    pub path: PathBuf,
    pub start: f64,
    pub end: f64,
}

impl Segment {
    pub fn duration(&self) -> f64 {
        (self.end - self.start) / self.fx.rate()
    }
}

struct Apartment;
impl Apartment {
    fn enter() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

fn file(path: &Path) -> Result<StorageFile> {
    let abs = std::path::absolute(path)?;
    StorageFile::GetFileFromPathAsync(&HSTRING::from(abs.as_os_str()))?
        .get()
        .with_context(|| format!("Cannot open {}", path.display()))
}

fn ticks(seconds: f64) -> i64 {
    (seconds * 10_000_000.).round() as i64
}
fn span(ticks: i64) -> TimeSpan {
    TimeSpan { Duration: ticks }
}

/// A single audio transport follows the editor's playhead. Loading a file or
/// seeking on the Windows media pipeline never blocks the GPUI render thread.
pub struct Audio {
    tx: mpsc::Sender<Transport>,
    source: Mutex<Option<Arc<Path>>>,
    extras: Mutex<Vec<Audio>>,
}

struct Transport {
    path: Option<Arc<Path>>,
    time: f64,
    running: bool,
    volume: f32,
    sent: Instant,
    rate: f64,
}

impl Audio {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = playback(rx);
        });
        Self {
            tx,
            source: Mutex::default(),
            extras: Mutex::default(),
        }
    }

    pub fn sync(&self, path: Option<&Path>, source_seconds: f64, playing: bool, volume: f32) {
        self.voice(path, source_seconds, playing, volume, 1.);
        self.extras
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
    pub fn sync_edit(
        &self,
        edit: &crate::editor::Edit,
        fallback: Option<&Path>,
        time: f64,
        playing: bool,
    ) {
        if let Some((part, t)) = crate::media::active(&edit.parts, time) {
            self.voice(
                Some(&part.path),
                part.start + t * part.fx.rate(),
                playing,
                part.fx.gain(t, part.duration()) as f32,
                part.fx.rate(),
            );
        } else {
            self.voice(fallback, time, playing, 1., 1.);
        }
        let mut voices = self.extras.lock().unwrap_or_else(|e| e.into_inner());
        let mut count = 0;
        for item in edit
            .music
            .iter()
            .chain(&edit.overlays)
            .filter(|o| o.at <= time && time < o.finish() && o.fx.volume > 0.)
        {
            if count >= voices.len() {
                voices.push(Audio::new())
            }
            let local = time - item.at;
            voices[count].voice(
                Some(&item.path),
                item.start + local * item.fx.rate(),
                playing,
                item.fx.gain(local, item.duration()) as f32,
                item.fx.rate(),
            );
            count += 1;
        }
        voices.truncate(count);
    }
    fn voice(
        &self,
        path: Option<&Path>,
        source_seconds: f64,
        playing: bool,
        volume: f32,
        rate: f64,
    ) {
        // Avoid allocating a new Windows path for every playhead tick.
        let mut source = self.source.lock().unwrap_or_else(|err| err.into_inner());
        if source.as_deref() != path {
            *source = path.map(Arc::from);
        }
        let _ = self.tx.send(Transport {
            path: source.clone(),
            time: source_seconds.max(0.),
            running: playing && volume > 0.,
            volume: volume.clamp(0., 1.),
            sent: Instant::now(),
            rate,
        });
    }
}

fn playback(rx: mpsc::Receiver<Transport>) -> Result<()> {
    let _apt = Apartment::enter()?;
    let player = MediaPlayer::new()?;
    let result = pump(&player, rx);
    let _ = player.Pause();
    player.Close()?;
    result
}

fn pump(player: &MediaPlayer, rx: mpsc::Receiver<Transport>) -> Result<()> {
    player.SetAutoPlay(false)?;
    let session = player.PlaybackSession()?;
    let mut current = None;
    let mut unavailable = None;
    let mut running = false;
    let mut retry = None;
    let mut last_seek = None;
    let mut last_target: Option<(f64, Instant)> = None;
    let mut volume = None;
    let mut rate = None;
    loop {
        let mut command: Transport = if let Some(previous) = retry.take() {
            match rx.recv_timeout(Duration::from_millis(12)) {
                Ok(next) => next,
                Err(mpsc::RecvTimeoutError::Timeout) => previous,
                Err(_) => break,
            }
        } else {
            let Ok(next) = rx.recv() else { break };
            next
        };
        while let Ok(latest) = rx.try_recv() {
            command = latest;
        }
        if let Some((path, failed)) = &unavailable {
            if command.path.as_ref() == Some(path)
                && Instant::now().duration_since(*failed) < Duration::from_secs(3)
            {
                continue;
            }
            unavailable = None;
        }
        if current != command.path {
            let _ = player.Pause();
            let _ = player.SetSource(None);
            current = None;
            running = false;
            last_seek = None;
            rate = None;
            let Some(path) = &command.path else { continue };
            // Back off when a removable drive or source file disappears.
            unavailable = Some((path.clone(), Instant::now()));
            let Ok(storage) = file(path) else { continue };
            let Ok(source) = MediaSource::CreateFromStorageFile(&storage) else {
                continue;
            };
            if player.SetSource(&source).is_err() {
                continue;
            }
            current = Some(path.clone());
            unavailable = None;
        }
        if current.is_none() {
            continue;
        }
        if !command.running {
            if running {
                let _ = player.Pause();
            }
            running = false;
            continue;
        }
        let state = session.PlaybackState();
        if !matches!(
            state,
            Ok(MediaPlaybackState::Paused | MediaPlaybackState::Playing)
        ) {
            if command.sent.elapsed() < Duration::from_secs(3) {
                retry = Some(command);
            }
            continue;
        }
        let now = Instant::now();
        if rate != Some(command.rate) && session.SetPlaybackRate(command.rate).is_ok() {
            rate = Some(command.rate)
        }
        let target = command.time + now.duration_since(command.sent).as_secs_f64() * command.rate;
        let Ok(position) = session.Position() else {
            continue;
        };
        let observed = position.Duration as f64 / 10_000_000.;
        // Give an asynchronous seek time to settle before correcting drift,
        // unless the timeline jumped to another cut in this same file.
        let jumped = last_target.is_some_and(|(old, at)| {
            (target - old - now.duration_since(at).as_secs_f64() * command.rate).abs() > 0.075
        });
        last_target = Some((target, now));
        let settled = last_seek.is_none_or(|t: Instant| t.elapsed() > Duration::from_millis(250));
        if !running || jumped || ((target - observed).abs() > 0.1 && settled) {
            let _ = session.SetPosition(span(ticks(target)));
            last_seek = Some(now);
        }
        if volume != Some(command.volume) && player.SetVolume(command.volume as f64).is_ok() {
            volume = Some(command.volume);
        }
        if !running || matches!(state, Ok(MediaPlaybackState::Paused)) {
            running = player.Play().is_ok();
        }
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn export(segments: Vec<Segment>, output: PathBuf) -> Result<(), String> {
    export_tracks(segments, output, vec![], vec![])
}

/// Each overlay is a full-frame transparent PNG plus start/end seconds on the final timeline.
#[cfg_attr(not(test), allow(dead_code))]
pub fn export_layers(
    segments: Vec<Segment>,
    output: PathBuf,
    layers: Vec<(PathBuf, f64, f64)>,
) -> Result<(), String> {
    export_tracks(segments, output, layers, vec![])
}

/// The second track uses timeline offsets and source ranges in seconds.
#[cfg_attr(not(test), allow(dead_code))]
pub fn export_tracks(
    segments: Vec<Segment>,
    output: PathBuf,
    layers: Vec<(PathBuf, f64, f64)>,
    track: Vec<(f64, Segment)>,
) -> Result<(), String> {
    export_tracks_job(
        segments,
        output,
        layers,
        track,
        &AtomicBool::new(false),
        &|_| {},
    )
}

pub(crate) fn export_tracks_job(
    segments: Vec<Segment>,
    output: PathBuf,
    layers: Vec<(PathBuf, f64, f64)>,
    track: Vec<(f64, Segment)>,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<(), String> {
    render(segments, output, layers, track, cancel, progress).map_err(|e| format!("{e:#}"))
}

pub(crate) fn verify(path: &Path, w: u32, h: u32, duration: f64, audio: bool) -> Result<()> {
    let mut video = crate::video::open(path.to_owned())
        .map_err(anyhow::Error::msg)
        .context("Cannot reopen output")?;
    ensure!(
        (video.width, video.height) == (w, h),
        "Output dimensions differ from the requested size"
    );
    ensure!(
        (video.duration - duration).abs() <= 0.5,
        "Output duration mismatch, expected {duration:.2}s, got {:.2}s",
        video.duration
    );
    video
        .frame_preview(0., 64)
        .map_err(anyhow::Error::msg)
        .context("Cannot decode output")?;
    ensure!(
        !audio || crate::video::audio_duration(path).is_ok(),
        "Output audio track is missing"
    );
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
    Ok(())
}

fn add_video_track(
    timeline: &MediaComposition,
    frame: Rect,
    total: i64,
    mut track: Vec<(f64, Segment)>,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<()> {
    let bounds = Rect {
        X: frame.Width * 0.64,
        Y: frame.Height * 0.04,
        Width: frame.Width * 0.32,
        Height: frame.Height * 0.32,
    };
    track.sort_by(|a, b| a.0.total_cmp(&b.0));
    let layer = MediaOverlayLayer::new()?;
    let mut previous_end = 0;
    let count = track.len();
    for (i, (at, part)) in track.into_iter().enumerate() {
        progress(0.08 + 0.04 * i as f32 / count as f32);
        check_cancel(cancel)?;
        ensure!(
            at.is_finite()
                && part.start.is_finite()
                && part.end.is_finite()
                && part.start >= 0.
                && part.end > part.start,
            "Invalid second-track range"
        );
        // Round timeline endpoints separately to keep adjacent clips aligned
        // even after a long sequence of fractional cuts.
        let delay = ticks(at).max(0);
        let finish = ticks(at + (part.end - part.start)).min(total);
        if delay >= finish {
            continue;
        }
        ensure!(delay + 1 >= previous_end, "Second-track clips overlap");
        let delay = delay.max(previous_end);
        if delay >= finish {
            continue;
        }
        // Trim clips crossing either boundary of the exported timeline.
        let clip = MediaClip::CreateFromFileAsync(&file(&part.path)?)?
            .get()
            .with_context(|| format!("Could not decode overlay {}", part.path.display()))?;
        let length = clip.OriginalDuration()?.Duration;
        let start = ticks(part.start + (-at).max(0.));
        let end = length.min(start.saturating_add(finish - delay));
        ensure!(
            end > start,
            "Overlay starts beyond the end of {}",
            part.path.display()
        );
        clip.SetTrimTimeFromStart(span(start))?;
        clip.SetTrimTimeFromEnd(span(length - end))?;
        let overlay = MediaOverlay::CreateWithPositionAndOpacity(&clip, bounds, 1.)?;
        overlay.SetAudioEnabled(false)?;
        overlay.SetDelay(span(delay))?;
        layer.Overlays()?.Append(&overlay)?;
        previous_end = delay + (end - start);
    }
    if previous_end > 0 {
        timeline.OverlayLayers()?.Append(&layer)?;
    }
    Ok(())
}

fn render(
    segments: Vec<Segment>,
    output: PathBuf,
    layers: Vec<(PathBuf, f64, f64)>,
    track: Vec<(f64, Segment)>,
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<()> {
    check_cancel(cancel)?;
    ensure!(!segments.is_empty(), "Add a video to the timeline first.");
    let output = std::path::absolute(output)?;
    ensure!(
        !output.try_exists()?,
        "Choose a new filename to keep the existing file."
    );
    let _apt = Apartment::enter()?;
    let timeline = MediaComposition::new()?;
    let clips = timeline.Clips()?;
    let count = segments.len();
    let expected_duration = crate::media::duration(&segments);
    let expect_audio = segments
        .iter()
        .any(|s| crate::video::audio_duration(&s.path).is_ok());
    for (i, part) in segments.into_iter().enumerate() {
        progress(0.08 * i as f32 / count as f32);
        check_cancel(cancel)?;
        ensure!(
            part.start.is_finite()
                && part.end.is_finite()
                && part.start >= 0.
                && part.end > part.start,
            "Invalid clip range"
        );
        let clip = MediaClip::CreateFromFileAsync(&file(&part.path)?)?
            .get()
            .with_context(|| format!("Could not decode {}", part.path.display()))?;
        let length = clip.OriginalDuration()?.Duration;
        let start = ticks(part.start);
        let end = ticks(part.end).min(length);
        ensure!(
            end > start,
            "Cut starts beyond the end of {}",
            part.path.display()
        );
        clip.SetTrimTimeFromStart(span(start))?;
        clip.SetTrimTimeFromEnd(span(length - end))?;
        clips.Append(&clip)?;
    }
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?;
    let source = clips.GetAt(0)?.GetVideoEncodingProperties()?;
    let video = profile.Video()?;
    let (w, h) = (source.Width()? & !1, source.Height()? & !1);
    video.SetWidth(w)?;
    video.SetHeight(h)?;
    video.SetBitrate((w.saturating_mul(h).saturating_mul(6)).clamp(2_000_000, 55_000_000))?;
    let fps = source.FrameRate()?;
    if fps.Numerator()? > 0 && fps.Denominator()? > 0 {
        let rate = video.FrameRate()?;
        rate.SetNumerator(fps.Numerator()?)?;
        rate.SetDenominator(fps.Denominator()?)?;
    }
    let frame = Rect {
        X: 0.,
        Y: 0.,
        Width: w as f32,
        Height: h as f32,
    };
    let total = timeline.Duration()?.Duration;
    if !track.is_empty() {
        add_video_track(&timeline, frame, total, track, cancel, progress)?;
    }
    let mut current_layer: Option<MediaOverlayLayer> = None;
    let mut previous_end = 0;
    let count = layers.len();
    for (i, (path, start, end)) in layers.into_iter().enumerate() {
        progress(0.12 + 0.06 * i as f32 / count as f32);
        check_cancel(cancel)?;
        ensure!(
            start.is_finite() && end.is_finite() && start < end,
            "Invalid overlay range"
        );
        let from = ticks(start).max(0);
        let to = ticks(end).min(total);
        if from >= to {
            continue;
        }
        let image = MediaClip::CreateFromImageFileAsync(&file(&path)?, span(to - from))?.get()?;
        let overlay = MediaOverlay::CreateWithPositionAndOpacity(&image, frame, 1.)?;
        overlay.SetDelay(span(from))?;
        // Consecutive captions can share a single compositor surface. Start
        // a new layer only where the incoming overlay overlaps the last one.
        if from < previous_end || current_layer.is_none() {
            let layer = MediaOverlayLayer::new()?;
            timeline.OverlayLayers()?.Append(&layer)?;
            current_layer = Some(layer);
        }
        current_layer
            .as_ref()
            .unwrap()
            .Overlays()?
            .Append(&overlay)?;
        previous_end = to;
    }
    // Render alongside the destination. On failure the partial file is
    // removed. Another process creating the destination cannot be clobbered.
    check_cancel(cancel)?;
    let temp = tempfile::Builder::new()
        .suffix(".mp4")
        .tempfile_in(output.parent().context("Invalid destination")?)?
        .into_temp_path();
    let task = timeline.RenderToFileWithProfileAsync(
        &file(&temp)?,
        MediaTrimmingPreference::Precise,
        &profile,
    )?;
    // WinRT reports percent on a worker thread. Coalesce callbacks and only
    // invoke the caller's progress function from this job's own thread.
    let amount = Arc::new(AtomicU32::new(0));
    let value = amount.clone();
    let handler =
        AsyncOperationProgressHandler::<TranscodeFailureReason, f64>::new(move |_, percent| {
            value.fetch_max((*percent * 100.) as u32, Ordering::Relaxed);
            Ok(())
        });
    // If a short operation has already completed, querying its result still
    // works even when it no longer accepts a progress handler.
    let _ = task.SetProgress(&handler);
    progress(0.18);
    while task.Status()? == AsyncStatus::Started {
        if cancel.load(Ordering::Acquire) {
            let _ = task.Cancel();
            // Keep the temporary path and source layers alive until the
            // native encoder has stopped using them.
            let _ = task.get();
            anyhow::bail!("Cancelled")
        }
        let percent = amount.load(Ordering::Relaxed).min(10000);
        progress(0.18 + 0.80 * percent as f32 / 10000.);
        std::thread::sleep(Duration::from_millis(50));
    }
    let result = task.GetResults().context("MP4 export failed")?;
    drop(task);
    check_cancel(cancel)?;
    ensure!(
        result == TranscodeFailureReason::None,
        "MP4 encoder failure ({})",
        result.0
    );
    ensure!(
        temp.metadata()?.len() > 0,
        "The encoder returned an empty file"
    );
    verify(&temp, w, h, expected_duration, expect_audio)?;
    progress(0.99);
    check_cancel(cancel)?;
    temp.persist_noclobber(output)?;
    progress(1.);
    Ok(())
}

/// Peak amplitude per timeline interval, in the range 0..=1.
pub fn waveform(path: PathBuf, bins: usize) -> Result<Vec<f32>, String> {
    if bins == 0 {
        return Ok(Vec::new());
    }
    let mut peaks = vec![0f32; bins];
    crate::video::pcm(
        &path,
        &AtomicBool::new(false),
        |bytes, channels, rate, time, length| {
            for (i, frame) in bytes.chunks_exact(channels * 2).enumerate() {
                let t = time + i as f64 / rate as f64;
                let bin = ((t * bins as f64 / length) as usize).min(bins - 1);
                for c in frame.as_chunks::<2>().0 {
                    let magnitude = i16::from_le_bytes([c[0], c[1]]).unsigned_abs();
                    peaks[bin] = peaks[bin].max(magnitude as f32 / 32768.);
                }
            }
            Ok(())
        },
    )
    .map_err(|e| format!("{e:#}"))?;
    Ok(peaks)
}

pub fn extract_wav(path: &Path, dest: &Path, cancel: &AtomicBool) -> Result<(), String> {
    write_audio(path, dest, cancel).map_err(|e| format!("{e:#}"))
}

fn write_audio(path: &Path, dest: &Path, cancel: &AtomicBool) -> Result<()> {
    use std::io::{BufWriter, Seek, Write};
    let mut temp = tempfile::NamedTempFile::new_in(dest.parent().context("Invalid WAV path")?)?;
    let mut writer = BufWriter::new(temp.as_file_mut());
    writer.write_all(&[0; 44])?;
    let mut length = 0u64;
    // Integrate each input frame over its exact overlap with the target
    // sample period. Carry the fractional sample between decoder buffers.
    let (mut weight, mut sum) = (0u32, 0i64);
    crate::video::pcm(path, cancel, |bytes, channels, rate, time, _| {
        let start = (time * 16000.).round() as u64;
        if start > length + 320 {
            ensure!(start < (u32::MAX - 36) as u64 / 2, "WAV file is too long");
            writer.seek(std::io::SeekFrom::Start(44 + start * 2))?;
            length = start;
            (weight, sum) = (0, 0);
        }
        for frame in bytes.chunks_exact(2 * channels) {
            let mono = frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as i64)
                .sum::<i64>()
                / channels as i64;
            let mut remaining = 16000;
            while remaining > 0 {
                let step = remaining.min(rate - weight);
                sum += mono * step as i64;
                weight += step;
                remaining -= step;
                if weight == rate {
                    writer.write_all(&((sum / rate as i64) as i16).to_le_bytes())?;
                    length += 1;
                    (weight, sum) = (0, 0);
                }
            }
        }
        ensure!(length < (u32::MAX - 36) as u64 / 2, "WAV file is too long");
        Ok(())
    })?;
    ensure!(length > 0, "Audio track is empty");
    let bytes = (2 * length) as u32;
    writer.rewind()?;
    writer.write_all(b"RIFF")?;
    writer.write_all(&(36 + bytes).to_le_bytes())?;
    writer.write_all(b"WAVEfmt ")?;
    writer.write_all(&16u32.to_le_bytes())?;
    for value in [1u16, 1] {
        writer.write_all(&value.to_le_bytes())?;
    }
    writer.write_all(&16000u32.to_le_bytes())?;
    writer.write_all(&32000u32.to_le_bytes())?;
    writer.write_all(&2u16.to_le_bytes())?;
    writer.write_all(&16u16.to_le_bytes())?;
    writer.write_all(b"data")?;
    writer.write_all(&bytes.to_le_bytes())?;
    writer.flush()?;
    drop(writer);
    temp.persist_noclobber(dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4 with audio; plays muted"]
    fn audio_transport_follows_seek_and_pause() {
        let _apt = Apartment::enter().unwrap();
        let player = MediaPlayer::new().unwrap();
        player.SetIsMuted(true).unwrap();
        let session = player.PlaybackSession().unwrap();
        let path = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let _worker_apt = Apartment::enter().unwrap();
            pump(&player, rx).unwrap();
        });
        let audio = Audio {
            extras: Mutex::default(),
            tx,
            source: Mutex::default(),
        };
        audio.sync(Some(&path), 0.3, true, 0.1);
        let wait_until = |seconds: f64| {
            let deadline = Instant::now() + Duration::from_secs(4);
            while session.Position().unwrap().Duration < ticks(seconds) {
                assert!(
                    Instant::now() < deadline,
                    "stalled at {:?} ({:?})",
                    session.Position(),
                    session.PlaybackState()
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_until(0.7);
        audio.sync(Some(&path), 2., true, 0.1);
        wait_until(2.1);
        audio.sync(Some(&path), 2.1, false, 0.1);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(session.PlaybackState().unwrap(), MediaPlaybackState::Paused);
        drop(audio);
        worker.join().unwrap();
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local video with audio"]
    fn analyze_audio() {
        let path = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("speech.wav");
        assert!(extract_wav(&path, &wav, &AtomicBool::new(true)).is_err());
        assert!(!wav.exists());
        extract_wav(&path, &wav, &AtomicBool::new(false)).unwrap();
        let result = std::fs::read(&wav).unwrap();
        assert_eq!(&result[..4], b"RIFF");
        assert_eq!(&result[22..24], &1u16.to_le_bytes());
        assert_eq!(&result[24..28], &16000u32.to_le_bytes());
        let peaks = waveform(path, 128).unwrap();
        eprintln!(
            "wav {} samples; peak {:?}",
            (result.len() - 44) / 2,
            peaks.iter().copied().fold(0f32, f32::max)
        );
        assert!(peaks.iter().all(|&p| (0.0..=1.).contains(&p)));
    }

    #[test]
    #[ignore = "Set LEMON_TEST_WAV to a non-silent 16-bit PCM speech fixture"]
    fn waveform_tracks_spoken_audio() {
        let path = PathBuf::from(std::env::var_os("LEMON_TEST_WAV").unwrap());
        let peaks = waveform(path, 128).unwrap();
        assert!(peaks.iter().any(|p| *p > 0.01));
        assert!(peaks.iter().all(|p| (0.0..=1.0).contains(p)));
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to target/flower.mp4"]
    fn second_track_uses_source_ranges_and_sits_below_graphics() {
        let path = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let work = tempfile::tempdir().unwrap();
        let background = work.path().join("base.mp4");
        render_demo(&background).unwrap();
        let out = work.path().join("result.mp4");
        let graphic = work.path().join("title.png");
        let mut title = image::RgbaImage::new(960, 540);
        for (x, y, pixel) in title.enumerate_pixels_mut() {
            if (720..780).contains(&x) && (70..120).contains(&y) {
                *pixel = image::Rgba([0, 255, 0, 255]);
            }
        }
        title.save(&graphic).unwrap();
        let part = |start, end| Segment {
            fx: Default::default(),
            path: path.clone(),
            start,
            end,
        };
        export_tracks(
            vec![Segment {
                fx: Default::default(),
                path: background,
                start: 0.,
                end: 2.5,
            }],
            out.clone(),
            vec![(graphic, 0.5, 0.9)],
            vec![(0.3, part(1., 1.7)), (1.4, part(2., 2.8))],
        )
        .unwrap();
        let mut video = crate::video::open(out).unwrap();
        let mut original = crate::video::open(path).unwrap();
        assert!((video.duration - 2.5).abs() < 0.1);
        for (time, source) in [
            (0.1, None),
            (0.7, Some(1.4)),
            (1.2, None),
            (1.7, Some(2.3)),
            (2.35, None),
        ] {
            let actual = video.frame_bgra(time).unwrap();
            let base = crate::demo::frame(time, 960);
            let pip = source.map(|s| original.frame_preview(s, 307).unwrap());
            let mut difference = 0.;
            let mut count = 0;
            for y in (8..230).step_by(5) {
                for x in (560..950).step_by(5) {
                    if (712..790).contains(&x) && (62..130).contains(&y) {
                        continue;
                    }
                    let inside = (619..916).contains(&x) && (27..189).contains(&y);
                    let outside = !(608..928).contains(&x) || !(16..201).contains(&y);
                    if !inside && !outside {
                        continue;
                    }
                    let expected = if let Some(frame) = &pip
                        && inside
                    {
                        frame.get_pixel(x - 614, y - 22)
                    } else {
                        base.get_pixel(x, y)
                    };
                    let pixel = actual.get_pixel(x, y);
                    for c in 0..3 {
                        difference += expected[c].abs_diff(pixel[c]) as f64;
                        count += 1;
                    }
                }
            }
            let error = difference / count as f64;
            eprintln!("PiP sample {time}s mean color difference {error}");
            // WinRT's RGB/YUV conversion shifts luminance on a second encode.
            // Check the sampled region as well as the exact inside/outside edges.
            assert!(error < 27., "Unexpected output at {time}s");
            let sky = |x, y| actual.get_pixel(x, y)[1] > 135;
            assert!(sky(602, 95) && sky(933, 95) && sky(650, 10) && sky(650, 210));
            assert_eq!(sky(650, 95), source.is_none());
            if time == 0.7 {
                assert!(actual.get_pixel(750, 95)[1] > 230);
            }
        }
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4 at least 3 seconds long"]
    fn timeline_with_overlay() {
        let path = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("test.mp4");
        let title = work.path().join("overlay.png");
        let mut overlay = image::RgbaImage::new(960, 540);
        for (_, y, pixel) in overlay.enumerate_pixels_mut() {
            if y < 200 {
                *pixel = image::Rgba([255, 0, 0, 255]);
            }
        }
        overlay.save(&title).unwrap();
        let caption = work.path().join("caption.png");
        let mut green = image::RgbaImage::new(960, 540);
        for (x, y, pixel) in green.enumerate_pixels_mut() {
            if x > 200 && y < 100 {
                *pixel = image::Rgba([0, 255, 0, 255]);
            }
        }
        green.save(&caption).unwrap();
        let parts = vec![
            Segment {
                fx: Default::default(),
                path: path.clone(),
                start: 0.3,
                end: 1.4,
            },
            Segment {
                fx: Default::default(),
                path,
                start: 2.,
                end: 3.,
            },
        ];
        export_layers(
            parts.clone(),
            out.clone(),
            vec![
                (title, 0.2, 0.9),
                (caption.clone(), 0.2, 0.7),
                (caption, 1.1, 1.8),
            ],
        )
        .unwrap();
        assert!(export(parts, out.clone()).is_err());
        let mut clip = crate::video::open(out).unwrap();
        assert!((clip.duration - 2.1).abs() < 0.15, "{}", clip.duration);
        let mid = clip.frame_bgra(0.5).unwrap();
        let top = mid.get_pixel(50, 50);
        let bottom = mid.get_pixel(50, 400);
        let overlap = mid.get_pixel(300, 50);
        assert!(overlap[1] > 200, "{overlap:?}");
        assert!(top[2] > 200 && top[1] < 40 && top[0] < 40);
        assert!(bottom[0] > 10 || bottom[1] > 10 || bottom[2] > 10);
        let late = clip.frame_bgra(1.5).unwrap();
        assert_ne!(late.get_pixel(50, 50), top);
        assert!(late.get_pixel(300, 50)[1] > 200);
    }
}
