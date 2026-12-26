//! Running ffmpeg: arguments as a list, its messages read so it can't hang, stopped when the download is.
use crate::{Error, Result};
use qt_common::{dirs, re};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

pub const MISSING: &str = "ffmpeg isn't installed. Get it in Settings → Tools and click retry";

pub fn program() -> Result<PathBuf> {
    dirs::find_tool("ffmpeg").ok_or(Error::Ffmpeg(MISSING.into()))
}

fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c
}

/// Runs it to the end. `progress` gets the seconds of media written and the bytes so far.
pub async fn run(args: &[String], mut progress: impl FnMut(f64, i64)) -> Result<()> {
    let mut c = command(&program()?);
    c.args(["-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats"]).args(args);
    let mut child = c.spawn().map_err(|_| Error::Ffmpeg(MISSING.into()))?;
    let (Some(out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(Error::Ffmpeg("ffmpeg doesn't start".into()));
    };
    let read = async {
        let (mut lines, mut secs, mut size) = (BufReader::new(out).lines(), 0.0, 0);
        while let Ok(Some(l)) = lines.next_line().await {
            match l.split_once('=') {
                Some(("out_time_us", v)) => secs = v.parse::<f64>().map_or(secs, |v| v / 1e6),
                Some(("total_size", v)) => size = v.parse().unwrap_or(size),
                Some(("progress", _)) => progress(secs, size),
                _ => {}
            }
        }
    };
    let problems = async {
        let mut t = Vec::new();
        let _ = err.read_to_end(&mut t).await;
        String::from_utf8_lossy(&t).into_owned()
    };
    let ((), text) = tokio::join!(read, problems);
    if child.wait().await?.success() {
        return Ok(());
    }
    let last = text.lines().rev().take(3).collect::<Vec<_>>().join(" ");
    Err(if last.contains("No space left") {
        Error::Full
    } else if let Some(c) = re!(r"(?:HTTP error|Server returned) (\d{3})").captures(&last) {
        qt_net::Error::Http(c[1].parse().unwrap_or(0)).into()
    } else {
        // Its text can hold addresses and names: only the kind is logged.
        log::warn!(
            "ffmpeg failed: {}",
            re!(r"(?i)invalid data|could not find|not supported|unable|conversion failed|invalid argument")
                .find(&last)
                .map_or("other", |m| m.as_str())
        );
        Error::Ffmpeg("ffmpeg couldn't finish this file".into())
    })
}

/// What a finished file holds, from ffmpeg's own description of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub duration_sec: f64,
    /// Codec, width, height.
    pub video: Option<(String, i32, i32)>,
    pub audio: Vec<String>,
}

/// "7.1.2" when ffmpeg is there and starts.
pub async fn version() -> Option<String> {
    let mut c = tokio::process::Command::new(program().ok()?);
    c.arg("-version").stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let out = tokio::time::timeout(std::time::Duration::from_secs(5), c.output()).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.lines().next()?.split("version ").nth(1)?.split([' ', '-']).next()?.to_string())
}

pub async fn info(file: &Path) -> Option<Info> {
    info_of(&[], &file.to_string_lossy()).await
}

/// `args` are the ones ffmpeg needs to open `from` (a playlist, a part of a stream).
pub(crate) async fn info_of(args: &[String], from: &str) -> Option<Info> {
    let mut c = command(&program().ok()?);
    // Without an output ffmpeg describes its input and stops with an error; that is what is wanted here.
    let out = c.arg("-hide_banner").args(args).arg("-i").arg(from).output().await.ok()?;
    Some(read_info(&String::from_utf8_lossy(&out.stderr)))
}

fn read_info(t: &str) -> Info {
    let duration = re!(r"Duration: (\d+):(\d+):(\d+(?:\.\d+)?)").captures(t).map(|c| {
        let n = |i: usize| c[i].parse::<f64>().unwrap_or(0.0);
        n(1) * 3600.0 + n(2) * 60.0 + n(3)
    });
    let video = re!(r"Stream #.*Video: (\w+)(.*)").captures_iter(t).find(|c| !c[2].contains("attached pic")).map(|c| {
        let s = re!(r"\b(\d{2,5})x(\d{2,5})\b").captures(&c[2]);
        let n = |i: usize| s.as_ref().and_then(|s| s[i].parse().ok()).unwrap_or(0);
        (c[1].to_string(), n(1), n(2))
    });
    Info {
        duration_sec: duration.unwrap_or(0.0),
        video,
        audio: re!(r"Stream #.*Audio: (\w+)").captures_iter(t).map(|c| c[1].to_string()).collect(),
    }
}

/// ffmpeg wants three-letter language names in MP4 files.
pub fn iso3(lang: &str) -> &'static str {
    match lang.split(['-', '_']).next().unwrap_or_default().to_lowercase().as_str() {
        "ar" => "ara",
        "as" => "asm",
        "az" => "aze",
        "bg" => "bul",
        "bn" => "ben",
        "ca" => "cat",
        "cs" => "ces",
        "da" => "dan",
        "de" => "deu",
        "el" => "ell",
        "en" => "eng",
        "es" => "spa",
        "et" => "est",
        "eu" => "eus",
        "fa" => "fas",
        "fi" => "fin",
        "fil" | "tl" => "fil",
        "fr" => "fra",
        "gl" => "glg",
        "gu" => "guj",
        "he" | "iw" => "heb",
        "hi" => "hin",
        "hr" => "hrv",
        "hu" => "hun",
        "hy" => "hye",
        "id" | "in" => "ind",
        "is" => "isl",
        "it" => "ita",
        "ja" => "jpn",
        "ka" => "kat",
        "kk" => "kaz",
        "km" => "khm",
        "kn" => "kan",
        "ko" => "kor",
        "lo" => "lao",
        "lt" => "lit",
        "lv" => "lav",
        "mk" => "mkd",
        "ml" => "mal",
        "mn" => "mon",
        "mr" => "mar",
        "ms" => "msa",
        "my" => "mya",
        "ne" => "nep",
        "nl" => "nld",
        "no" | "nb" => "nor",
        "or" => "ori",
        "pa" => "pan",
        "pl" => "pol",
        "pt" => "por",
        "ro" => "ron",
        "ru" => "rus",
        "si" => "sin",
        "sk" => "slk",
        "sl" => "slv",
        "sq" => "sqi",
        "sr" => "srp",
        "sv" => "swe",
        "sw" => "swa",
        "ta" => "tam",
        "te" => "tel",
        "th" => "tha",
        "tr" => "tur",
        "uk" => "ukr",
        "ur" => "urd",
        "uz" => "uzb",
        "vi" => "vie",
        "zh" => "zho",
        "zu" => "zul",
        _ => "und",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_files_description_is_read() {
        let t = "  Duration: 00:04:18.24, start: 0.000000\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1920x1080 [SAR 1:1 DAR 16:9], 212 kb/s\n  Stream #0:1(eng): Audio: aac (LC), 44100 Hz\n  Stream #0:2: Video: mjpeg, yuvj420p, 320x180 (attached pic)";
        let i = read_info(t);
        assert_eq!(
            (i.duration_sec, i.video, i.audio),
            (258.24, Some(("h264".into(), 1920, 1080)), vec!["aac".to_string()])
        );
        assert_eq!((iso3("pt-BR"), iso3("xx")), ("por", "und"));
    }
}
