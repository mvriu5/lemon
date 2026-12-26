//! Advanced edits use the preview compositor on source frames. Stereo PCM is
//! staged once per source on disk, then mixed in frame-sized blocks for AAC.
use crate::{editor::Edit, engine::Segment, media, proxy, video};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows::{
    Win32::Media::MediaFoundation::*,
    core::{GUID, PCWSTR},
};

const HZ: u32 = 48_000;
const CLOCK: i64 = 10_000_000;
type Layer = (PathBuf, f64, f64);

struct Track<'a> {
    path: &'a Path,
    at: f64,
    start: f64,
    duration: f64,
    fx: &'a super::Fx,
}
struct Source {
    file: File,
    rate: u32,
    first: f64,
}
struct Mixer<'a> {
    tracks: Vec<Track<'a>>,
    sources: HashMap<&'a Path, Source>,
}
impl<'a> Mixer<'a> {
    fn stage(parts: &'a [Segment], edit: &'a Edit, cancel: &AtomicBool) -> Result<Self> {
        let mut tracks = vec![];
        let mut at = 0.;
        for p in parts {
            tracks.push(Track {
                path: &p.path,
                at,
                start: p.start,
                duration: p.duration(),
                fx: &p.fx,
            });
            at += p.duration();
        }
        for o in edit.music.iter().chain(&edit.overlays) {
            tracks.push(Track {
                path: &o.path,
                at: o.at,
                start: o.start,
                duration: o.duration(),
                fx: &o.fx,
            });
        }
        let mut sources = HashMap::new();
        for track in &tracks {
            if track.fx.volume == 0. || sources.contains_key(track.path) {
                continue;
            }
            if video::audio_duration(track.path).is_err() {
                ensure!(
                    !edit.music.iter().any(|o| o.path == track.path),
                    "Cannot open audio file {}",
                    track.path.display()
                );
                continue;
            }
            let mut file = tempfile::tempfile()?;
            let mut first = None;
            let mut rate = 0;
            let mut stereo = Vec::new();
            video::pcm(track.path, cancel, |data, channels, hz, time, _| {
                first.get_or_insert(time);
                rate = hz;
                if channels == 2 {
                    file.write_all(data)?
                } else {
                    stereo.clear();
                    for frame in data.chunks_exact(2 * channels) {
                        stereo.extend_from_slice(&frame[..2]);
                        stereo.extend_from_slice(if channels == 1 {
                            &frame[..2]
                        } else {
                            &frame[2..4]
                        });
                    }
                    file.write_all(&stereo)?;
                }
                Ok(())
            })?;
            ensure!(rate > 0, "No samples in {}", track.path.display());
            sources.insert(
                track.path,
                Source {
                    file,
                    rate,
                    first: first.unwrap_or(0.),
                },
            );
        }
        Ok(Self { tracks, sources })
    }
    fn block(&mut self, from: u64, to: u64) -> Result<Vec<u8>> {
        let mut mix = vec![[0f64; 2]; (to - from) as usize];
        for track in &self.tracks {
            let Some(src) = self.sources.get_mut(track.path) else {
                continue;
            };
            let local = from as f64 / HZ as f64 - track.at;
            if local >= track.duration || to as f64 / HZ as f64 <= track.at || track.fx.volume == 0.
            {
                continue;
            }
            let position =
                |t: f64| (track.start + t * track.fx.rate() - src.first) * src.rate as f64;
            let begin = position(local.max(0.)).floor().max(0.) as u64;
            let end = position((to as f64 / HZ as f64 - track.at).min(track.duration))
                .ceil()
                .max(0.) as u64;
            if end <= begin {
                continue;
            }
            ensure!(end - begin <= 2_000_000, "Audio block too large");
            src.file.seek(SeekFrom::Start(
                begin.checked_mul(4).context("Invalid audio timestamp")?,
            ))?;
            let mut bytes = Vec::new();
            (&mut src.file)
                .take((end - begin + 1) * 4)
                .read_to_end(&mut bytes)?;
            let samples = bytes.as_chunks::<4>().0;
            for (i, output) in mix.iter_mut().enumerate() {
                let t = local + i as f64 / HZ as f64;
                let pos = position(t) - begin as f64;
                if t < 0. || t >= track.duration || pos < 0. {
                    continue;
                }
                let Some(a) = samples.get(pos as usize) else {
                    continue;
                };
                let b = samples.get(pos as usize + 1).unwrap_or(a);
                let gain = track.fx.gain(t, track.duration);
                for (ch, v) in output.iter_mut().enumerate() {
                    let get = |p: &[u8; 4]| i16::from_le_bytes([p[2 * ch], p[2 * ch + 1]]) as f64;
                    *v += (get(a) + (get(b) - get(a)) * pos.fract()) * gain;
                }
            }
        }
        Ok(mix
            .into_iter()
            .flatten()
            .flat_map(|x| (x as i16).to_le_bytes())
            .collect())
    }
}
fn audio_type(codec: GUID) -> Result<IMFMediaType> {
    unsafe {
        let f = MFCreateMediaType()?;
        f.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        f.SetGUID(&MF_MT_SUBTYPE, &codec)?;
        f.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        f.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, HZ)?;
        f.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        if codec == MFAudioFormat_PCM {
            f.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            f.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, HZ * 4)?;
        } else {
            f.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24000)?;
            f.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            f.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
        }
        Ok(f)
    }
}
fn video_type(codec: GUID, w: u32, h: u32, fps: (u32, u32)) -> Result<IMFMediaType> {
    unsafe {
        let f = MFCreateMediaType()?;
        f.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        f.SetGUID(&MF_MT_SUBTYPE, &codec)?;
        f.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        f.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
        f.SetUINT64(&MF_MT_FRAME_RATE, (fps.0 as u64) << 32 | fps.1 as u64)?;
        f.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        if codec == MFVideoFormat_H264 {
            f.SetUINT32(&MF_MT_AVG_BITRATE, (w * h * 6).clamp(2_000_000, 55_000_000))?
        } else {
            f.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?
        }
        Ok(f)
    }
}
fn push(writer: &IMFSinkWriter, stream: u32, bytes: &[u8], start: i64, end: i64) -> Result<()> {
    let n = bytes.len().try_into()?;
    unsafe {
        let buffer = MFCreateMemoryBuffer(n)?;
        let mut ptr = std::ptr::null_mut();
        buffer.Lock(&mut ptr, None, None)?;
        // MFCreateMemoryBuffer allocated n bytes and the lock spans only the copy.
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(n)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(start)?;
        sample.SetSampleDuration(end - start)?;
        writer.WriteSample(stream, &sample)?;
    }
    Ok(())
}
pub(crate) fn render(
    parts: &[Segment],
    edit: &Edit,
    output: &Path,
    layers: &[Layer],
    cancel: &AtomicBool,
    progress: &dyn Fn(f32),
) -> Result<()> {
    let output = std::path::absolute(output)?;
    let duration = media::duration(parts);
    let _runtime = video::Runtime::start()?;
    let base = video::open(parts[0].path.clone()).map_err(anyhow::Error::msg)?;
    let (w, h, fps) = (base.width & !1, base.height & !1, base.fps);
    drop(base);
    let rate = fps.0 as f64 / fps.1 as f64;
    ensure!(
        w > 0 && h > 0 && (1.0..=240.).contains(&rate),
        "Invalid frame format"
    );
    let mut mixer = Mixer::stage(parts, edit, cancel)?;
    let mut decoder =
        media::Decoder::with_reader(None, proxy::Preview::source).map_err(anyhow::Error::msg)?;
    let temp = tempfile::Builder::new()
        .suffix(".mp4")
        .tempfile_in(output.parent().context("Invalid destination")?)?
        .into_temp_path();
    let url: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
    let (writer, video_stream, audio_stream) = unsafe {
        let writer = MFCreateSinkWriterFromURL(PCWSTR(url.as_ptr()), None, None)?;
        let stream = writer.AddStream(&video_type(MFVideoFormat_H264, w, h, fps)?)?;
        let audio = if !mixer.sources.is_empty() {
            Some(writer.AddStream(&audio_type(MFAudioFormat_AAC)?)?)
        } else {
            None
        };
        writer.SetInputMediaType(stream, &video_type(MFVideoFormat_RGB32, w, h, fps)?, None)?;
        if let Some(a) = audio {
            writer.SetInputMediaType(a, &audio_type(MFAudioFormat_PCM)?, None)?
        }
        writer.BeginWriting()?;
        (writer, stream, audio)
    };
    let mut art = super::Art::default();
    let mut cache: HashMap<usize, RgbaImage> = HashMap::new();
    let count = (duration * rate).ceil() as u64;
    let ticks = |t: f64| (t * CLOCK as f64).round() as i64;
    let samples = |t: f64| (t * HZ as f64).round() as u64;
    for index in 0..count {
        ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        let t = index as f64 / rate;
        let end = ((index + 1) as f64 / rate).min(duration);
        if ticks(end) <= ticks(t) {
            break;
        }
        let mut frame = decoder
            .frame(parts, &edit.overlays, t, w.max(h))
            .map_err(anyhow::Error::msg)?;
        if frame.dimensions() != (w, h) {
            frame = image::imageops::resize(&frame, w, h, image::imageops::FilterType::Triangle)
        }
        art.paint(&mut frame, &edit.graphics, t)
            .map_err(anyhow::Error::msg)?;
        cache.retain(|i, _| layers[*i].2 > t);
        for (i, (path, _, _)) in layers
            .iter()
            .enumerate()
            .filter(|(_, (_, start, end))| *start <= t && t < *end)
        {
            if let std::collections::hash_map::Entry::Vacant(e) = cache.entry(i) {
                let mut img = image::open(path)?.into_rgba8();
                for p in img.pixels_mut() {
                    p.0.swap(0, 2)
                }
                e.insert(img);
            }
            super::composite(&mut frame, &cache[&i], &Default::default(), 0., 1., false);
        }
        push(&writer, video_stream, frame.as_raw(), ticks(t), ticks(end))?;
        if let Some(a) = audio_stream
            && samples(end) > samples(t)
        {
            let pcm = mixer.block(samples(t), samples(end))?;
            push(&writer, a, &pcm, ticks(t), ticks(end))?;
        }
        progress(0.05 + 0.92 * index as f32 / count as f32);
    }
    unsafe { writer.Finalize()? }
    drop(writer);
    crate::engine::verify(&temp, w, h, duration, audio_stream.is_some())?;
    progress(0.99);
    ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
    temp.persist_noclobber(output)?;
    progress(1.);
    Ok(())
}
