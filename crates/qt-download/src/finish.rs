//! What happens to one download: fetch, put together with ffmpeg, captions, tags, and into the download folder.
use crate::engine::{Inner, forget_part, free_name, watched};
use crate::fetch::Counter;
use crate::{Error, Result, captions, ffmpeg, tags};
use qt_common::{branding, urls};
use qt_model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// One thing ffmpeg reads: options for it, then its place.
struct Input {
    args: Vec<String>,
    from: String,
}
impl Input {
    fn file(p: &Path) -> Self {
        Self { args: Vec::new(), from: p.to_string_lossy().into_owned() }
    }
    fn playlist(p: &Path) -> Self {
        Self {
            args: strings(&["-allowed_extensions", "ALL", "-protocol_whitelist", "file,crypto,data"]),
            ..Self::file(p)
        }
    }
    /// Bytes on the disk; 0 for a stream.
    fn size(&self) -> u64 {
        std::fs::metadata(&self.from).map_or(0, |m| m.len())
    }
    /// Only these seconds.
    fn cut(mut self, part: Option<(f64, f64)>) -> Self {
        if let Some((from, to)) = part {
            self.args.splice(0..0, ["-to".into(), format!("{to:.3}")]);
            // The first picture of a stream lies a little after its start; looking for the start would skip to the
            // key picture after it and lose up to a few seconds.
            if from > 0.15 {
                self.args.splice(0..0, ["-ss".into(), format!("{from:.3}")]);
            }
        }
        self
    }
}

fn strings(l: &[&str]) -> Vec<String> {
    l.iter().map(|s| s.to_string()).collect()
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub(crate) async fn run(i: &Arc<Inner>, t: &DownloadTask) -> Result<()> {
    let dest = PathBuf::from(&t.file_path);
    let out = i.part(t.id, &format!(".out.{}", ext_of(&dest)));
    let made = if t.content == ContentType::Image {
        let c = Arc::new(Counter::new(t.total_bytes));
        let part = i.part(t.id, ".part");
        watched(i, t.id, std::slice::from_ref(&c), i.fetcher.file(&t.url, &t.headers, &part, &c)).await?;
        Made { file: part, captions: Vec::new() }
    } else if !t.slide_images.is_empty() {
        slides(i, t, &out).await?;
        Made { file: out, captions: Vec::new() }
    } else {
        media(i, t, &dest, &out).await?
    };
    publish(i, t, &dest, made).await
}

struct Made {
    file: PathBuf,
    /// Language → SubRip text.
    captions: Vec<(String, String)>,
}

async fn media(i: &Arc<Inner>, t: &DownloadTask, dest: &Path, out: &Path) -> Result<Made> {
    let part = t.is_clip().then_some((t.clip_start_ms as f64 / 1000.0, t.clip_end_ms as f64 / 1000.0));
    let extras = t.extras.clone().unwrap_or_default();
    let mut wanted: Vec<(String, &str, i64)> = vec![(".part".into(), &t.url, t.total_bytes)];
    wanted.extend(t.audio_url.as_deref().map(|a| (".audio.part".into(), a, t.audio_total_bytes)));
    let own_sound = usize::from(t.audio_url.is_some());
    wanted.extend(
        extras.audio.iter().enumerate().map(|(n, a)| (format!(".audio{n}.part"), a.url.as_str(), a.size_bytes)),
    );
    let counters: Vec<Arc<Counter>> = wanted.iter().map(|w| Arc::new(Counter::new(w.2))).collect();
    let hls = |url: &str| {
        t.protocol == StreamProtocol::Hls && url.split('?').next().is_some_and(|u| u.contains(".m3u8"))
            || t.protocol == StreamProtocol::Hls && url == t.url
    };
    let ext = ext_of(dest);
    let plain = |i: &Inner| i.part(t.id, ".part");

    // Without ffmpeg a complete single file can still be saved as it came.
    let simple = part.is_none() && wanted.len() == 1 && !t.extract_audio && !hls(&t.url) && !converted(t, &ext);
    let any_file = t.content == ContentType::Other && simple;
    if any_file || ffmpeg::program().is_err() {
        if !simple {
            return Err(Error::Ffmpeg(ffmpeg::MISSING.into()));
        }
        watched(i, t.id, &counters, i.fetcher.file(&t.url, &t.headers, &plain(i), &counters[0])).await?;
        return Ok(Made { file: plain(i), captions: Vec::new() });
    }

    let mut lines = Vec::new();
    let mut inputs = Vec::new();
    if part.is_some() && t.protocol != StreamProtocol::Hls {
        for (_, url, _) in &wanted {
            // Through the relay: the site's cookies don't show up in ffmpeg's arguments.
            let line = i.relay().await?.open(url, &t.headers, None);
            inputs.push(Input { args: Vec::new(), from: line.url.clone() }.cut(part));
            lines.push(line);
        }
    } else {
        let fetch = futures_util::future::try_join_all(wanted.iter().zip(&counters).map(|((name, url, _), c)| {
            let file = i.part(t.id, name);
            let hls = hls(url);
            async move {
                if !hls {
                    i.fetcher.file(url, &t.headers, &file, c).await?;
                    return Ok(Input::file(&file).cut(part));
                }
                let (list, starts) = i.fetcher.hls(url, &t.headers, &file.with_extension("hls"), part, c).await?;
                Ok::<_, Error>(Input::playlist(&list).cut(part.map(|(a, b)| ((a - starts).max(0.0), b - starts))))
            }
        }));
        inputs = watched(i, t.id, &counters, fetch).await?;
    }

    let captions = if t.content == ContentType::Video { captions(i, t, part).await } else { Vec::new() };
    let live = !lines.is_empty();
    if !live {
        i.store.move_status(t.id, &[DownloadStatus::Running], DownloadStatus::Merging)?;
        let size: i64 = counters.iter().map(|c| c.done.load(Ordering::Relaxed)).sum();
        crate::check_space(out, size.max(0) as u64)?;
    }
    let progress = |_: f64, size: i64| {
        if live {
            counters[0].done.store(size, Ordering::Relaxed);
        }
    };
    let work = async {
        if t.content == ContentType::Audio || t.extract_audio {
            sound(t, &ext, &inputs[0], out, progress).await
        } else {
            picture(i, t, &ext, &inputs, own_sound, &extras, &captions, out, progress).await
        }
    };
    let made = if live { watched(i, t.id, &counters, work).await } else { work.await };
    let whole = match made {
        Ok(()) => {
            let info = ffmpeg::info(out).await.unwrap_or_default();
            if t.content == ContentType::Audio || t.extract_audio {
                !info.audio.is_empty()
            } else {
                info.video.is_some()
            }
        }
        // The disk is full, or the address was refused: nothing another file could fix.
        Err(e @ (Error::Full | Error::Net(_))) => return Err(e),
        Err(_) => false,
    };
    if whole {
        return Ok(Made { file: out.into(), captions });
    }
    let _ = std::fs::remove_file(out);
    // ffmpeg can't read it, but it is a complete file of the asked kind: saved as it came.
    if simple && ffmpeg::info(&plain(i)).await.is_some_and(|x| x.video.is_some() || !x.audio.is_empty()) {
        return Ok(Made { file: plain(i), captions });
    }
    for (name, ..) in &wanted {
        forget_part(&i.part(t.id, name));
    }
    Err(Error::Ffmpeg("The downloaded file is damaged. Click retry".into()))
}

/// Formats made here rather than sent by the site.
fn converted(t: &DownloadTask, ext: &str) -> bool {
    t.content == ContentType::Audio
        && matches!(ext, "aac" | "opus" | "flac" | "wav" | "ogg" | "mp3")
        && !t.url.split('?').next().is_some_and(|u| u.ends_with(ext))
}

fn about(t: &DownloadTask) -> Vec<String> {
    let tags = tags::from_title(&t.title, None, None);
    let mut a = Vec::new();
    let mut add = |k: &str, v: &str| a.extend(["-metadata".to_string(), format!("{k}={v}")]);
    add("title", &tags.title);
    if let Some(x) = &tags.artist {
        add("artist", x);
    }
    add("comment", branding::DESCRIPTION);
    add("encoder", branding::ENCODER);
    a
}

/// A sound file: the source's own sound when the format can hold it, else converted.
async fn sound(
    t: &DownloadTask,
    ext: &str,
    input: &Input,
    out: &Path,
    mut progress: impl FnMut(f64, i64),
) -> Result<()> {
    let kbps = t
        .quality
        .as_deref()
        .and_then(|q| q.rsplit(' ').next()?.strip_suffix('K')?.parse::<u32>().ok())
        .filter(|k| (32..=512).contains(k));
    let rate = format!("{}k", kbps.unwrap_or(192));
    let (same, encode): (&[&str], Vec<&str>) = match ext {
        "mp3" => (&["mp3"], vec!["-c:a", "libmp3lame", "-b:a", &rate]),
        "m4a" | "mp4" | "aac" => (&["aac"], vec!["-c:a", "aac", "-b:a", &rate]),
        "opus" => (&["opus"], vec!["-c:a", "libopus", "-b:a", &rate]),
        "ogg" => (&["opus", "vorbis"], vec!["-c:a", "libopus", "-b:a", &rate]),
        "webm" => (&["opus", "vorbis"], vec!["-c:a", "libopus", "-b:a", &rate]),
        "flac" => (&["flac"], vec!["-c:a", "flac", "-sample_fmt", "s16"]),
        "wav" => (&["pcm_s16le"], vec!["-c:a", "pcm_s16le"]),
        _ => (&[], vec!["-c:a", "copy"]),
    };
    let codec =
        ffmpeg::info_of(&input.args, &input.from).await.and_then(|i| i.audio.first().cloned()).unwrap_or_default();
    let mut tries = Vec::new();
    if same.contains(&codec.as_str()) {
        tries.push(vec!["-c:a", "copy"]);
    }
    tries.push(encode);
    let mut last = Err(Error::Ffmpeg("No sound in this video".into()));
    for how in tries {
        let mut a = input.args.clone();
        a.extend(["-i".into(), input.from.clone()]);
        a.extend(strings(&["-map", "0:a:0", "-vn", "-map_metadata", "-1"]));
        a.extend(strings(&how));
        a.extend(about(t));
        a.extend(strings(match ext {
            "aac" => &["-f", "adts"],
            "m4a" => &["-f", "ipod", "-movflags", "+faststart"],
            "mp3" => &["-id3v2_version", "3"],
            _ => &[],
        }));
        a.push(out.to_string_lossy().into_owned());
        last = ffmpeg::run(&a, &mut progress).await;
        if matches!(last, Ok(()) | Err(Error::Full | Error::Net(_))) {
            break;
        }
    }
    last
}

/// Picture, sound, other languages and captions in one file, nothing converted unless the container refuses it.
#[allow(clippy::too_many_arguments)]
async fn picture(
    i: &Inner,
    t: &DownloadTask,
    ext: &str,
    inputs: &[Input],
    own_sound: usize,
    extras: &DownloadExtras,
    captions: &[(String, String)],
    out: &Path,
    mut progress: impl FnMut(f64, i64),
) -> Result<()> {
    let mut texts = Vec::new();
    if extras.embed_subtitles {
        for (n, (lang, text)) in captions.iter().enumerate() {
            let p = i.part(t.id, &format!(".{n}.srt"));
            std::fs::write(&p, text)?;
            texts.push((lang, p));
        }
    }
    let args = |copy_sound: bool, with_texts: bool| {
        let mut a = Vec::new();
        for x in inputs {
            a.extend(x.args.clone());
            a.extend(["-i".into(), x.from.clone()]);
        }
        let texts = if with_texts { &texts[..] } else { &[] };
        for (_, p) in texts {
            a.extend(["-i".into(), p.to_string_lossy().into_owned()]);
        }
        a.extend(["-map".into(), "0:v:0".into(), "-map".into(), format!("{own_sound}:a:0?")]);
        for n in 1 + own_sound..inputs.len() {
            a.extend(["-map".into(), format!("{n}:a:0")]);
        }
        for n in 0..texts.len() {
            a.extend(["-map".into(), format!("{}:s:0", inputs.len() + n)]);
        }
        a.extend(strings(&["-map_metadata", "-1", "-c", "copy"]));
        if !copy_sound {
            let codec = if ext == "webm" { "libopus" } else { "aac" };
            a.extend(strings(&["-c:a", codec, "-b:a", "192k"]));
        }
        if !texts.is_empty() {
            a.extend(strings(&[
                "-c:s",
                match ext {
                    "webm" => "webvtt",
                    "mkv" => "srt",
                    _ => "mov_text",
                },
            ]));
        }
        for (n, l) in extras.main_language.iter().chain(extras.audio.iter().map(|x| &x.language)).enumerate() {
            a.extend([format!("-metadata:s:a:{n}"), format!("language={}", ffmpeg::iso3(l))]);
        }
        for (n, x) in extras.audio.iter().enumerate() {
            a.extend([
                format!("-metadata:s:a:{}", n + 1),
                format!("title={}", x.label),
                format!("-disposition:a:{}", n + 1),
                "0".into(),
            ]);
        }
        for (n, (l, _)) in texts.iter().enumerate() {
            a.extend([format!("-metadata:s:s:{n}"), format!("language={}", ffmpeg::iso3(l))]);
        }
        a.extend(about(t));
        if t.is_clip() {
            a.extend(strings(&["-avoid_negative_ts", "make_zero"]));
        }
        // The index first, so the file starts at once when it is put on a web site. That writes everything a second
        // time: on a slow disk a long film would take minutes more, for something only small files are used for.
        if matches!(ext, "mp4" | "m4v" | "mov") && inputs.iter().map(Input::size).sum::<u64>() < 64 << 20 {
            a.extend(strings(&["-movflags", "+faststart"]));
        }
        a.push(out.to_string_lossy().into_owned());
        a
    };
    let mut last = Ok(());
    for (copy, with_texts) in [(true, true), (false, true), (true, false), (false, false)] {
        if !with_texts && texts.is_empty() {
            break;
        }
        last = ffmpeg::run(&args(copy, with_texts), &mut progress).await;
        if matches!(last, Ok(()) | Err(Error::Full | Error::Net(_))) {
            break;
        }
    }
    last
}

/// Up to three languages of a YouTube video's captions; a video without them, or a failed look-up, is no error.
async fn captions(i: &Inner, t: &DownloadTask, part: Option<(f64, f64)>) -> Vec<(String, String)> {
    let s = i.settings.get();
    let Some(page) = t.page_url.as_deref().filter(|p| urls::youtube_video_id(p).is_some()) else { return Vec::new() };
    if !s.save_subtitles && !t.extras.as_ref().is_some_and(|e| e.embed_subtitles) {
        return Vec::new();
    }
    let tracks = i.links.captions(page).await;
    let user = if s.language.is_empty() { std::env::var("LANG").unwrap_or_default() } else { s.language };
    let mut out = Vec::new();
    for track in captions::pick(&tracks, &user, 3) {
        let headers = qt_net::headers(&[("User-Agent", qt_net::DESKTOP_UA)]);
        let Ok(vtt) = i.fetcher.http.get_text(&track.url, &headers).await else { continue };
        let mut cues = captions::cues(&vtt);
        if let Some((from, to)) = part.map(|(a, b)| ((a * 1000.0) as i64, (b * 1000.0) as i64)) {
            cues.retain(|c| c.end_ms > from && c.start_ms < to);
            for c in &mut cues {
                (c.start_ms, c.end_ms) = ((c.start_ms - from).max(0), c.end_ms.min(to) - from);
            }
        }
        if !cues.is_empty() {
            out.push((track.language.clone(), captions::srt(&cues)));
        }
    }
    out
}

/// A photo post with music as a video: each picture for an equal share of the song.
async fn slides(i: &Arc<Inner>, t: &DownloadTask, out: &Path) -> Result<()> {
    ffmpeg::program()?;
    let music = i.part(t.id, ".part");
    let dir = i.part(t.id, ".slides");
    std::fs::create_dir_all(&dir)?;
    let (c, pictures) = (Arc::new(Counter::new(t.total_bytes)), Arc::new(Counter::new(-1)));
    let fetch = async {
        i.fetcher.file(&t.url, &t.headers, &music, &c).await?;
        for (n, url) in t.slide_images.iter().enumerate() {
            let p = dir.join(format!("{n}.part"));
            let one = Counter::new(-1);
            i.fetcher.file(url, &t.headers, &p, &one).await?;
            pictures.done.fetch_add(one.done.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        Ok(())
    };
    watched(i, t.id, &[c.clone(), pictures.clone()], fetch).await?;
    i.store.move_status(t.id, &[DownloadStatus::Running], DownloadStatus::Merging)?;
    let count = t.slide_images.len();
    let folder = dir.clone();
    tokio::task::spawn_blocking(move || frames(&folder, count))
        .await
        .map_err(|_| Error::Ffmpeg("The pictures can't be read".into()))??;
    let song = ffmpeg::info(&music).await.map(|m| m.duration_sec).filter(|d| *d > 0.0).unwrap_or(count as f64 * 3.0);
    let each = (song / count as f64).max(1.5);
    let mut list = String::from("ffconcat version 1.0\n");
    // The last picture is named twice: its length counts only when something follows.
    for n in (0..count).chain([count - 1]) {
        list += &format!("file '{n}.jpg'\nduration {each:.3}\n");
    }
    std::fs::write(dir.join("list.txt"), list)?;
    let mut last = Ok(());
    for encoder in ["libx264", "libopenh264", "h264_mf", "mpeg4"] {
        let mut a = strings(&[
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            &dir.join("list.txt").to_string_lossy(),
            "-i",
            &music.to_string_lossy(),
        ]);
        a.extend(strings(&[
            "-map", "0:v:0", "-map", "1:a:0", "-r", "30", "-pix_fmt", "yuv420p", "-c:v", encoder, "-b:v", "2500k",
            "-c:a", "aac", "-b:a", "192k",
        ]));
        a.extend(["-t".into(), format!("{:.3}", each * count as f64)]);
        a.extend(about(t));
        a.extend(strings(&["-movflags", "+faststart", &out.to_string_lossy()]));
        last = ffmpeg::run(&a, |_, _| {}).await;
        if matches!(last, Ok(()) | Err(Error::Full)) {
            break;
        }
    }
    last
}

/// Every picture as a JPEG of one size (the first one's shape, at most 1080 wide or high), fitted on black.
fn frames(dir: &Path, count: usize) -> Result<()> {
    let bad = || Error::Ffmpeg("The pictures can't be read".into());
    let mut size = None;
    for n in 0..count {
        let bytes = std::fs::read(dir.join(format!("{n}.part")))?;
        let img = image::load_from_memory(&tags::cover(&bytes).ok_or_else(bad)?).map_err(|_| bad())?;
        let (w, h) = *size.get_or_insert_with(|| {
            let scale = (1080.0 / f64::from(img.width().max(img.height()))).min(1.0);
            let even = |x: u32| ((f64::from(x) * scale / 2.0).round() as u32 * 2).max(2);
            (even(img.width()), even(img.height()))
        });
        let small = img.resize(w, h, image::imageops::FilterType::CatmullRom).to_rgb8();
        let mut frame = image::RgbImage::new(w, h);
        image::imageops::overlay(
            &mut frame,
            &small,
            i64::from((w - small.width()) / 2),
            i64::from((h - small.height()) / 2),
        );
        frame.save(dir.join(format!("{n}.jpg"))).map_err(|_| bad())?;
    }
    Ok(())
}

async fn publish(i: &Arc<Inner>, t: &DownloadTask, dest: &Path, made: Made) -> Result<()> {
    let cover = match &t.thumbnail {
        Some(u) if t.content == ContentType::Audio || t.extras.as_ref().is_some_and(|e| e.save_thumbnail) => {
            let h = qt_net::headers(&[("User-Agent", qt_net::DESKTOP_UA)]);
            i.fetcher.http.get_bytes(u, &h, 20 << 20).await.ok().and_then(|b| tags::cover(&b))
        }
        _ => None,
    };
    // ffmpeg gave a video its title already. Writing tags afterwards copies the whole file, so that is only for sound,
    // and for the cover of a small video.
    let small = || std::fs::metadata(&made.file).is_ok_and(|m| m.len() < 100 << 20);
    if t.content == ContentType::Audio || t.content == ContentType::Video && cover.is_some() && small() {
        let (file, tags) = (made.file.clone(), tags::from_title(&t.title, None, cover.clone()));
        let _ = tokio::task::spawn_blocking(move || tags::write(&file, &tags)).await;
    }
    let dir = dest.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(dir)?;
    // Another program may have used the name since.
    let stem = dest.file_stem().unwrap_or_default().to_string_lossy();
    let dest = if dest.exists() {
        free_name(dir, &stem, &ext_of(dest), |p| i.store.path_taken(&p.to_string_lossy()).unwrap_or(false))
    } else {
        dest.into()
    };
    move_file(&made.file, &dest).await?;
    let size = std::fs::metadata(&dest)?.len() as i64;
    if i.settings.get().save_subtitles {
        let name = dest.file_name().unwrap_or_default().to_string_lossy();
        for (lang, text) in &made.captions {
            let _ = std::fs::write(dir.join(captions::name_for(&name, lang)), text);
        }
    }
    if t.extras.as_ref().is_some_and(|e| e.save_thumbnail)
        && let Some(c) = &cover
    {
        let _ = std::fs::write(dest.with_extension("jpg"), c);
    }
    if i.store.complete(t.id, &dest.to_string_lossy(), size, now_ms())? {
        i.delete_parts(t.id);
    }
    Ok(())
}

/// Renames, or copies to another drive under a temporary name first, so a half-copied file never looks finished.
pub(crate) async fn move_file(from: &Path, to: &Path) -> Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let size = std::fs::metadata(from)?.len();
    crate::check_space(to, size)?;
    let mut name = to.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    let temp = Temp(to.with_file_name(name));
    let (mut r, mut w) = (std::fs::File::open(from)?, std::fs::File::create(&temp.0)?);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = std::io::Read::read(&mut r, &mut buf)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut w, &buf[..n])?;
        // Lets a pause or a delete stop it in the middle.
        tokio::task::yield_now().await;
    }
    w.sync_all()?;
    std::fs::rename(&temp.0, to)?;
    std::fs::remove_file(from)?;
    Ok(())
}
