//! Subtitle interchange and offline speech recognition. Only a temporary audio
//! track reaches the recognizer. It never receives the original video path.
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

fn time(input: &str) -> Option<f64> {
    let mut fields = input.rsplit(':');
    let (s, ms) = fields.next()?.split_once([',', '.'])?;
    if ms.len() != 3 || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let s = s.parse::<u32>().ok()?;
    let m = fields.next()?.parse::<u32>().ok()?;
    let h = fields.next().unwrap_or("0").parse::<u32>().ok()?;
    if fields.next().is_some() || s >= 60 || m >= 60 {
        return None;
    }
    Some(h as f64 * 3600. + m as f64 * 60. + s as f64 + ms.parse::<u32>().ok()? as f64 / 1000.)
}

fn parse(data: &str) -> Result<Vec<Cue>, String> {
    let normalized = data
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut result = vec![];
    for block in normalized.split("\n\n") {
        let mut lines = block.trim().lines();
        let Some(first) = lines.next() else { continue };
        if first == "WEBVTT" || first.starts_with("NOTE") || matches!(first, "STYLE" | "REGION") {
            continue;
        }
        let timing = if first.contains("-->") {
            first
        } else {
            lines.next().unwrap_or("")
        };
        let Some((a, b)) = timing.split_once("-->") else {
            continue;
        };
        let Some(start) = time(a.trim()) else {
            continue;
        };
        let Some(end) = b.split_whitespace().next().and_then(time) else {
            continue;
        };
        let text = lines.map(str::trim).collect::<Vec<_>>().join("\n");
        if start < end && !text.trim().is_empty() {
            result.push(Cue { start, end, text });
        }
    }
    result.sort_by(|a, b| a.start.total_cmp(&b.start));
    if result.is_empty() {
        Err("No timed captions found. Select a UTF-8 SRT or WebVTT file.".into())
    } else {
        Ok(result)
    }
}

pub fn load(path: &Path) -> Result<Vec<Cue>, String> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut data = String::new();
    file.take(LIMIT + 1)
        .read_to_string(&mut data)
        .map_err(|_| "Could not read UTF-8 subtitles.")?;
    if data.len() as u64 > LIMIT {
        return Err("Subtitle file exceeds 16 MB.".into());
    }
    parse(&data)
}

fn stamp(seconds: f64) -> String {
    let ms = (seconds * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

pub fn srt(cues: &[Cue]) -> String {
    let mut result = String::new();
    let mut n = 0;
    for cue in cues {
        if !cue.start.is_finite()
            || !cue.end.is_finite()
            || cue.start < 0.
            || cue.end <= cue.start
            || cue.text.trim().is_empty()
        {
            continue;
        }
        n += 1;
        let text = cue
            .text
            .trim()
            .lines()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\r\n");
        result.push_str(&format!(
            "{n}\r\n{} --> {}\r\n{text}\r\n\r\n",
            stamp(cue.start),
            stamp(cue.end)
        ));
    }
    result
}

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("Cancelled.".into())
    } else {
        Ok(())
    }
}

pub fn transcribe(path: &Path, cancel: Arc<AtomicBool>) -> Result<Vec<Cue>, String> {
    check(&cancel)?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let wav = dir.path().join("audio.wav");
    crate::engine::extract_wav(path, &wav, &cancel)?;
    check(&cancel)?;
    let result = match (
        env::var_os("LEMON_WHISPER_CLI"),
        env::var_os("LEMON_WHISPER_MODEL"),
    ) {
        (Some(cli), Some(model)) => whisper(cli.into(), model.into(), &wav, &cancel)?,
        (None, None) => recognize(&wav, &cancel)
            .map_err(|e| format!("Windows speech recognition failed. {e}"))?,
        _ => {
            return Err(
                "Set both LEMON_WHISPER_CLI and LEMON_WHISPER_MODEL to absolute file paths.".into(),
            );
        }
    };
    check(&cancel)?;
    if result.is_empty() {
        return Err(
            "No speech detected. Check the Windows speech language or import an SRT file.".into(),
        );
    }
    Ok(result)
}

fn whisper(
    cli: PathBuf,
    model: PathBuf,
    wav: &Path,
    cancel: &AtomicBool,
) -> Result<Vec<Cue>, String> {
    if ![&cli, &model]
        .iter()
        .all(|p| p.is_absolute() && p.is_file())
    {
        return Err("Check the absolute paths for whisper-cli and the Whisper model.".into());
    }
    let mut cmd = Command::new(cli);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .current_dir(wav.parent().unwrap())
        .arg("-m")
        .arg(model)
        .args(["-l", "auto", "-osrt", "-of", "captions", "-f", "audio.wav"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not launch whisper-cli. {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(4 * 3600);
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => {
                return Err("whisper-cli failed. Check the language model and executable.".into());
            }
            Ok(None) if !cancel.load(Ordering::Relaxed) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                check(cancel)?;
                return Err("whisper-cli timed out.".into());
            }
        }
    }
    load(&wav.with_file_name("captions.srt"))
}

fn recognize(path: &Path, cancel: &AtomicBool) -> anyhow::Result<Vec<Cue>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{Media::Speech::*, System::Com::*},
        core::{Interface, PCWSTR, PWSTR},
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let filename: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let seconds = fs::metadata(path)?.len() / 32000;
    let deadline = Instant::now() + Duration::from_secs(60 + seconds * 2);
    let mut cues = Vec::new();
    // In-process SAPI is bound to this WAV before activating any grammar.
    // All COM references live on this thread, inside the apartment guard.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _com = Apartment;
        let file: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_INPROC_SERVER)?;
        file.BindToFile(PCWSTR(filename.as_ptr()), SPFM_OPEN_READONLY, None, None, 0)?;
        let engine: ISpRecognizer =
            CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_INPROC_SERVER)?;
        engine.SetInput(&file, false)?;
        let context = engine.CreateRecoContext()?;
        context.SetNotifyWin32Event()?;
        let mask = (1u64 << SPEI_RESERVED1.0)
            | (1u64 << SPEI_RESERVED2.0)
            | (1u64 << SPEI_RECOGNITION.0)
            | (1u64 << SPEI_END_SR_STREAM.0);
        context.SetInterest(mask, mask)?;
        let grammar = context.CreateGrammar(1)?;
        grammar.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
        grammar.SetDictationState(SPRS_ACTIVE)?;
        engine.SetRecoState(SPRST_ACTIVE)?;
        loop {
            anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Cancelled.");
            anyhow::ensure!(Instant::now() < deadline, "Timed out.");
            let mut ev = SPEVENT::default();
            let mut count = 0;
            context.GetEvents(1, &mut ev, &mut count)?;
            if count == 0 {
                context.WaitForNotifyEvent(100)?;
                continue;
            }
            let kind = ev._bitfield & 0xffff;
            if kind == SPEI_END_SR_STREAM.0 {
                break;
            }
            if kind != SPEI_RECOGNITION.0
                || ev._bitfield >> 16 != SPET_LPARAM_IS_OBJECT.0
                || ev.lParam.0 == 0
            {
                continue;
            }
            // SAPI transfers one ISpRecoResult reference to the receiver.
            let result = ISpRecoResult::from_raw(ev.lParam.0 as *mut _);
            let mut times = SPRECORESULTTIMES::default();
            result.GetResultTimes(&mut times)?;
            let mut words = PWSTR::null();
            result.GetText(0, u32::MAX, true, &mut words, None)?;
            if words.is_null() {
                continue;
            }
            let text = words.to_string();
            CoTaskMemFree(Some(words.0.cast()));
            let text = text?.trim().to_string();
            let start = times.ullStart as f64 / 10_000_000.;
            let end = start + times.ullLength as f64 / 10_000_000.;
            if end > start && !text.is_empty() {
                cues.push(Cue { start, end, text });
            }
        }
    }
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timed_subtitles() {
        let data = "\u{feff}WEBVTT\r\n\r\nfirst\r\n00:02.500 --> 00:03.200 align:start\r\nHallo\r\nWelt\r\n\r\n00:00.020 --> 00:01.250\r\nStart\r\n";
        let cues = parse(data).unwrap();
        assert_eq!(cues[0].start, 0.02);
        assert_eq!(cues[1].text, "Hallo\nWelt");
        assert_eq!(parse(&srt(&cues)).unwrap(), cues);
        assert!(parse("1\n00:00:05,000 --> 00:00:01,000\nWrong").is_err());
        assert_eq!(stamp(3599.9998), "01:00:00,000");
    }

    #[test]
    fn cancellation_precedes_file_access() {
        assert_eq!(
            transcribe(Path::new("absent"), Arc::new(AtomicBool::new(true))).unwrap_err(),
            "Cancelled."
        );
    }

    #[test]
    #[ignore = "uses a local test WAV and the installed Windows recognizer"]
    fn local_wav() {
        let wav = PathBuf::from(env::var_os("LEMON_TEST_WAV").unwrap());
        let cues = recognize(&wav, &AtomicBool::new(false)).unwrap();
        assert!(cues.iter().any(|c| !c.text.is_empty() && c.end > c.start));
    }
}
