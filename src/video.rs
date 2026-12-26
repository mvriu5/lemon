//! Local video preview and PCM extraction. A worker owns each Media Foundation reader.
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};
use windows::{
    Win32::{
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device, ID3D11Multithread,
            },
        },
        Media::MediaFoundation::*,
        System::Com::{
            COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
            StructuredStorage::{PROPVARIANT, PropVariantToInt64},
        },
    },
    core::{GUID, Interface, PCWSTR},
};

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const TICKS: i64 = 10_000_000;

pub(crate) struct Runtime;

impl Runtime {
    pub(crate) fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(error.into());
            }
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub struct Video {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    reader: IMFSourceReader,
    last: Option<(i64, i64, IMFSample)>,
    frame_ticks: i64,
    pub fps: (u32, u32),
    stride: i32,
    storage_height: u32,
    rotation: u32,
    hardware: Option<(PathBuf, Arc<ID3D11Device>)>,
    // Drop after every COM object.
    _runtime: Runtime,
}

pub fn open(path: PathBuf) -> Result<Video, String> {
    Video::new(&path, false).map_err(|error| format!("{error:#}"))
}

/// The source reader may still choose a software transform on unsupported
/// codecs. Some drivers fail at negotiation, others on the first actual read.
pub(crate) fn open_preview(path: &Path) -> Result<Video, String> {
    Video::new(path, true).or_else(|_| open(path.to_owned()))
}

// Reuse a protected D3D11 device across concurrent preview and thumbnail workers.
// The weak reference lets Windows reclaim it when the last decoder closes.
fn hardware_device() -> Result<Arc<ID3D11Device>> {
    static DEVICE: Mutex<Weak<ID3D11Device>> = Mutex::new(Weak::new());
    let mut slot = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(device) = slot.upgrade()
        && unsafe { device.GetDeviceRemovedReason() }.is_ok()
    {
        return Ok(device);
    }
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device = Arc::new(device.context("Missing D3D11 video device")?);
    let guard: ID3D11Multithread = device.cast()?;
    unsafe {
        let _ = guard.SetMultithreadProtected(true);
    }
    *slot = Arc::downgrade(&device);
    Ok(device)
}

impl Video {
    fn new(path: &Path, accelerated: bool) -> Result<Self> {
        ensure!(path.is_file(), "Video file not found");
        let url: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let runtime = Runtime::start()?;
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 4)?;
            let attrs = attrs.context("Video processing unavailable")?;
            let hardware = if accelerated {
                let device = hardware_device()?;
                let mut manager = None;
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                let manager = manager.context("Missing DXGI manager")?;
                manager.ResetDevice(device.as_ref(), token)?;
                attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
                attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
                Some((path.to_owned(), device))
            } else {
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
                None
            };
            let reader = MFCreateSourceReaderFromURL(PCWSTR(url.as_ptr()), &attrs)
                .context("Windows could not open this video")?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader
                .SetStreamSelection(STREAM, true)
                .context("Missing video track")?;
            let duration = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            let duration = PropVariantToInt64(&duration)? as f64 / TICKS as f64;
            ensure!(duration > 0., "Empty video");
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader
                .SetCurrentMediaType(STREAM, None, &output)
                .context("Windows could not decode this codec")?;
            let format = reader.GetCurrentMediaType(STREAM)?;
            let size = format.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (width, height) = ((size >> 32) as u32, size as u32);
            ensure!(
                (1..=16384).contains(&width) && (1..=16384).contains(&height),
                "Invalid frame size"
            );
            let stride = format
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|n| n as i32)
                .unwrap_or(-(width as i32 * 4));
            let rotation = format.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
            let rate = format.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let frame_ticks = if rate >> 32 == 0 || rate as u32 == 0 {
                TICKS / 30
            } else {
                TICKS * rate as u32 as i64 / (rate >> 32) as i64
            };
            let storage_height = height;
            let (width, height) = if matches!(rotation, 90 | 270) {
                (height, width)
            } else {
                (width, height)
            };
            Ok(Self {
                duration,
                width,
                height,
                reader,
                last: None,
                frame_ticks,
                fps: if rate >> 32 == 0 || rate as u32 == 0 {
                    (30, 1)
                } else {
                    ((rate >> 32) as u32, rate as u32)
                },
                stride,
                storage_height,
                rotation,
                hardware,
                _runtime: runtime,
            })
        }
    }

    /// Returns opaque BGRA bytes in GPUI's preferred image container.
    pub fn frame_bgra(&mut self, seconds: f64) -> Result<RgbaImage, String> {
        self.decode(seconds, u32::MAX).map_err(|e| format!("{e:#}"))
    }

    /// Limit the longest side without allocating an intermediate full-size raster.
    pub fn frame_preview(&mut self, seconds: f64, limit: u32) -> Result<RgbaImage, String> {
        if limit >= self.width.max(self.height) {
            return self.frame_bgra(seconds);
        }
        self.decode(seconds, limit.max(1))
            .map_err(|e| format!("{e:#}"))
    }

    fn decode(&mut self, seconds: f64, limit: u32) -> Result<RgbaImage> {
        let result = self.read(seconds, limit);
        if result.is_err()
            && let Some((path, _)) = &self.hardware
        {
            *self = Self::new(path, false)?;
            return self.read(seconds, limit);
        }
        result
    }

    fn read(&mut self, seconds: f64, limit: u32) -> Result<RgbaImage> {
        let target = ((seconds * TICKS as f64) as i64).clamp(
            0,
            ((self.duration * TICKS as f64) as i64 - self.frame_ticks.max(1)).max(0),
        );
        let previous = self.last.as_ref().map_or(0, |frame| frame.0);
        // Reuse the current decoder for normal playback. A seek can land on
        // an earlier keyframe, so decode forward until the target is covered.
        if target < previous || target - previous > TICKS {
            unsafe {
                self.reader
                    .SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(target))?;
            }
            self.last = None;
        }
        while self.last.as_ref().is_none_or(|frame| frame.1 <= target) {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            unsafe {
                self.reader.ReadSample(
                    STREAM,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )?;
            }
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                bail!("Video decoder failed");
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                // H.264 decoders can report a padded surface on the first
                // sample (e.g. 960x544 for a visible 960x540 frame).
                let format = unsafe { self.reader.GetCurrentMediaType(STREAM)? };
                let size = unsafe { format.GetUINT64(&MF_MT_FRAME_SIZE)? };
                let (storage_width, storage_height) = ((size >> 32) as u32, size as u32);
                let (w, h) = self.raw_dimensions();
                ensure!(
                    (w..=w.next_multiple_of(128)).contains(&storage_width)
                        && (h..=h.next_multiple_of(128)).contains(&storage_height)
                        && unsafe { format.GetGUID(&MF_MT_SUBTYPE)? } == MFVideoFormat_RGB32,
                    "Video format changed during playback"
                );
                self.storage_height = storage_height;
                self.stride = unsafe { format.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                    .map(|stride| stride as i32)
                    .unwrap_or(-(storage_width as i32 * 4));
            }
            if let Some(sample) = sample {
                let span = unsafe { sample.GetSampleDuration() }
                    .ok()
                    .filter(|&d| d > 0)
                    .unwrap_or(self.frame_ticks);
                self.last = Some((time, time.saturating_add(span), sample));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        let sample = &self.last.as_ref().context("No video frames")?.2;
        let (w, h) = self.raw_dimensions();
        let longest = w.max(h);
        let (tw, th) = if longest > limit {
            ((w * limit / longest).max(1), (h * limit / longest).max(1))
        } else {
            (w, h)
        };
        let mut image = RgbaImage::new(tw, th);
        // Reuse the same column map for every scanline, including thumbnails.
        let columns: Vec<usize> = if tw == w {
            vec![]
        } else {
            (0..tw).map(|x| (x * w / tw) as usize).collect()
        };
        // Ask the D3D surface for its real signed row pitch. RGB32 surfaces
        // may be top-down with a padded pitch despite a bottom-up default.
        let surface = if self.hardware.is_some() {
            unsafe { sample.GetBufferByIndex(0)? }
                .cast::<IMF2DBuffer2>()
                .ok()
        } else {
            None
        };
        let mut cpu = None;
        let mut data = std::ptr::null_mut();
        let mut len = 0;
        unsafe {
            let mut stride = self.stride;
            let first = if let Some(surface) = &surface {
                let mut top = std::ptr::null_mut();
                surface.Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &mut top,
                    &mut stride,
                    &mut data,
                    &mut len,
                )?;
                (top as usize).wrapping_sub(data as usize)
            } else {
                let buffer = sample.ConvertToContiguousBuffer()?;
                buffer.Lock(&mut data, None, Some(&mut len))?;
                cpu = Some(buffer);
                if stride < 0 {
                    (self.storage_height as usize - 1) * stride.unsigned_abs() as usize
                } else {
                    0
                }
            };
            let unlock = || {
                if let Some(s) = &surface {
                    s.Unlock2D()
                } else {
                    cpu.as_ref().unwrap().Unlock()
                }
            };
            let stride = stride as i64;
            let last = (first as i64).saturating_add((h as i64 - 1) * stride);
            let pitch = stride.unsigned_abs() as usize;
            let row_bytes = w as usize * 4;
            if data.is_null()
                || first > len as usize
                || last < 0
                || pitch < row_bytes
                || first.max(last as usize).saturating_add(row_bytes) > len as usize
            {
                unlock()?;
                bail!("Incomplete video frame");
            }
            // Every row is inside the locked allocation for this signed pitch.
            for (y, dst) in image.as_mut().chunks_exact_mut(tw as usize * 4).enumerate() {
                let sy = y * h as usize / th as usize;
                let start = (first as i64 + sy as i64 * stride) as usize;
                let src = std::slice::from_raw_parts(data.add(start), row_bytes);
                opaque_row(src, dst, &columns);
            }
            unlock()?;
        }
        Ok(match self.rotation {
            90 => image::imageops::rotate90(&image),
            180 => image::imageops::rotate180(&image),
            270 => image::imageops::rotate270(&image),
            _ => image,
        })
    }

    fn raw_dimensions(&self) -> (u32, u32) {
        if matches!(self.rotation, 90 | 270) {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

// BGRX -> BGRA, in the same pass as copying or downsampling. Fixed-size
// chunks avoid assumptions about decoder buffer alignment and row padding.
fn opaque_row(src: &[u8], dst: &mut [u8], columns: &[usize]) {
    if columns.is_empty() {
        let (blocks, tail) = src.as_chunks::<16>();
        let (out, rest) = dst.as_chunks_mut::<16>();
        for (input, pixel) in blocks.iter().zip(out) {
            let alpha = 0xff000000_ff000000_ff000000_ff000000u128;
            *pixel = (u128::from_le_bytes(*input) | alpha).to_le_bytes();
        }
        for (input, pixel) in tail
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rest.as_chunks_mut::<4>().0)
        {
            *pixel = [input[0], input[1], input[2], 255];
        }
    } else {
        let input = src.as_chunks::<4>().0;
        for (pixel, &column) in dst.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
            let [b, g, r, _] = input[column];
            *pixel = [b, g, r, 255];
        }
    }
}

pub fn audio_duration(path: &Path) -> Result<f64, String> {
    fn read(path: &Path) -> Result<f64> {
        let _runtime = Runtime::start()?;
        let url: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let reader = MFCreateSourceReaderFromURL(PCWSTR(url.as_ptr()), None)?;
            reader
                .GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0)
                .context("No audio track")?;
            let p = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
            let seconds = PropVariantToInt64(&p)? as f64 / TICKS as f64;
            ensure!(seconds > 0., "Empty audio track");
            Ok(seconds)
        }
    }
    // The desktop UI can already own an STA. Only retry COM apartment conflicts.
    let value = match read(path) {
        Err(e)
            if e.downcast_ref::<windows::core::Error>()
                .is_some_and(|e| e.code() == windows::Win32::Foundation::RPC_E_CHANGED_MODE) =>
        {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| read(path))
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Audio probe stopped")))
            })
        }
        value => value,
    };
    value.map_err(|e| format!("{e:#}"))
}

/// Decode in small chunks, so analysis and transcription never need the
/// entire soundtrack in memory. Times are seconds on the original clip.
pub(crate) fn pcm(
    path: &std::path::Path,
    cancel: &std::sync::atomic::AtomicBool,
    mut consume: impl FnMut(&[u8], usize, u32, f64, f64) -> Result<()>,
) -> Result<()> {
    const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    let _runtime = Runtime::start()?;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let reader = unsafe { MFCreateSourceReaderFromURL(PCWSTR(path.as_ptr()), None)? };
    let (channels, rate, length) = unsafe {
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader
            .SetStreamSelection(AUDIO, true)
            .context("No audio track")?;
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        format.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        format.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        reader
            .SetCurrentMediaType(AUDIO, None, &format)
            .context("Cannot decode audio")?;
        let pcm = reader.GetCurrentMediaType(AUDIO)?;
        ensure!(
            pcm.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)? == 16,
            "Expected 16-bit PCM"
        );
        let length = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        (
            pcm.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize,
            pcm.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
            PropVariantToInt64(&length)? as f64 / TICKS as f64,
        )
    };
    ensure!(
        (1..=64).contains(&channels) && (1000..=768000).contains(&rate) && length > 0.,
        "Invalid audio track"
    );
    loop {
        ensure!(
            !cancel.load(std::sync::atomic::Ordering::Relaxed),
            "Cancelled"
        );
        let (mut flags, mut time, mut sample) = (0, 0, None);
        unsafe {
            reader.ReadSample(
                AUDIO,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
        }
        ensure!(
            flags
                & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0) as u32
                == 0,
            "Audio format changed during playback"
        );
        if let Some(sample) = sample {
            let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
            let mut data = std::ptr::null_mut();
            let mut len = 0;
            unsafe {
                buffer.Lock(&mut data, None, Some(&mut len))?;
                // The source reader keeps data valid for the duration of the lock.
                let result = if !data.is_null() && len > 0 {
                    consume(
                        std::slice::from_raw_parts(data, len as usize),
                        channels,
                        rate,
                        time as f64 / TICKS as f64,
                        length,
                    )
                } else {
                    Ok(())
                };
                buffer.Unlock()?;
                result?;
            }
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local MP4"]
    fn preview_negotiates_decoder_and_preserves_orientation() {
        let path = PathBuf::from(std::env::var_os("LEMON_TEST_VIDEO").unwrap());
        let mut source = open(path.clone()).unwrap();
        let mut preview = open_preview(&path).unwrap();
        for t in [0., 2., 0.5] {
            let a = source.frame_preview(t, 240).unwrap();
            let b = preview.frame_preview(t, 240).unwrap();
            assert_eq!(a.dimensions(), b.dimensions());
            let diff = a
                .as_raw()
                .iter()
                .zip(b.as_raw())
                .map(|(p, q)| p.abs_diff(*q) as u64)
                .sum::<u64>() as f64
                / a.as_raw().len() as f64;
            eprintln!(
                "D3D11 reader active = {}, pixel MAE = {diff}",
                preview.hardware.is_some()
            );
            assert!(diff < 18.0, "preview colors or orientation differ");
        }
    }

    #[test]
    #[ignore = "Set LEMON_TEST_VIDEO to a local video with moving content"]
    fn decode_and_seek() {
        let path = std::env::var_os("LEMON_TEST_VIDEO").unwrap().into();
        let mut video = open(path).unwrap();
        let start = video.frame_bgra(0.).unwrap();
        assert_eq!(start.dimensions(), (video.width, video.height));
        assert!(start.pixels().all(|pixel| pixel[3] == 255));
        let thumb = video.frame_preview(0., 159).unwrap();
        assert_eq!(thumb.width().max(thumb.height()), 159);
        assert!(thumb.pixels().all(|pixel| pixel[3] == 255));
        let middle = video.frame_bgra(video.duration / 2.).unwrap();
        assert!(middle != start);
        video.frame_bgra(video.duration).unwrap();
        assert!(video.frame_bgra(0.).unwrap() == start);
    }
}
