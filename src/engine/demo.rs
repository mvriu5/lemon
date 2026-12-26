//! Encode the procedural sample to a temporary H.264 source for the timeline.
use anyhow::{Context, Result, ensure};
use std::{os::windows::ffi::OsStrExt, path::Path};
use windows::{
    Win32::Media::MediaFoundation::*,
    core::{GUID, PCWSTR},
};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const FPS: i64 = 24;

pub fn render_demo(output: &Path) -> Result<(), String> {
    encode(output).map_err(|e| format!("{e:#}"))
}

fn media_type(subtype: GUID) -> Result<IMFMediaType> {
    unsafe {
        let format = MFCreateMediaType()?;
        format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        format.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
        format.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        format.SetUINT64(&MF_MT_FRAME_SIZE, (WIDTH as u64) << 32 | HEIGHT as u64)?;
        format.SetUINT64(&MF_MT_FRAME_RATE, (FPS as u64) << 32 | 1)?;
        format.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
        Ok(format)
    }
}

fn encode(output: &Path) -> Result<()> {
    let output = std::path::absolute(output)?;
    ensure!(!output.try_exists()?, "Demo file already exists");
    let _runtime = crate::video::Runtime::start()?;
    let temp = tempfile::Builder::new()
        .suffix(".mp4")
        .tempfile_in(output.parent().context("Invalid demo path")?)?
        .into_temp_path();
    let path: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let writer = MFCreateSinkWriterFromURL(PCWSTR(path.as_ptr()), None, None)?;
        let output_type = media_type(MFVideoFormat_H264)?;
        output_type.SetUINT32(&MF_MT_AVG_BITRATE, 4_000_000)?;
        let stream = writer.AddStream(&output_type)?;
        let input = media_type(MFVideoFormat_RGB32)?;
        input.SetUINT32(&MF_MT_DEFAULT_STRIDE, WIDTH * 4)?;
        writer.SetInputMediaType(stream, &input, None)?;
        writer.BeginWriting()?;
        let timestamp = |i: i64| i * 10_000_000 / FPS;
        for index in 0..18 * FPS {
            let pixels = crate::demo::frame(index as f64 / FPS as f64, WIDTH);
            ensure!(
                pixels.dimensions() == (WIDTH, HEIGHT),
                "Unexpected demo image size"
            );
            let bytes = WIDTH * HEIGHT * 4;
            let buffer = MFCreateMemoryBuffer(bytes)?;
            let mut addr = std::ptr::null_mut();
            buffer.Lock(&mut addr, None, None)?;
            // Copy the complete, tightly packed BGRA raster while locked.
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), addr, bytes as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(timestamp(index))?;
            sample.SetSampleDuration(timestamp(index + 1) - timestamp(index))?;
            writer.WriteSample(stream, &sample)?;
        }
        writer.Finalize()?;
    }
    temp.persist_noclobber(output)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Uses Windows H.264 encoder and decoder"]
    fn export_demo() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("demo.mp4");
        render_demo(&path).unwrap();
        let mut video = crate::video::open(path.clone()).unwrap();
        assert_eq!((video.width, video.height), (WIDTH, HEIGHT));
        assert!((video.duration - 18.).abs() < 0.05);
        let frame = video.frame_bgra(0.).unwrap();
        let expected = crate::demo::frame(0., WIDTH);
        let delta = frame
            .iter()
            .zip(expected.iter())
            .map(|(a, b)| a.abs_diff(*b) as u64)
            .sum::<u64>() as f64
            / frame.len() as f64;
        assert!(delta < 8., "Decoded demo differs by {delta:.1} on average");
        let out = temp.path().join("trimmed.mp4");
        super::super::export(
            vec![super::super::Segment {
                fx: Default::default(),
                path,
                start: 3.,
                end: 5.,
            }],
            out.clone(),
        )
        .unwrap();
        let trimmed = crate::video::open(out).unwrap();
        assert!((trimmed.duration - 2.).abs() < 0.1);
    }
}
