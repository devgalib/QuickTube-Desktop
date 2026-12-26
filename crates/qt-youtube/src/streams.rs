//! The player answer → formats, captions and languages.
use crate::parse::text;
use qt_model::*;
use qt_net::json::Jx;
use serde_json::Value;

#[derive(Debug, Clone)]
struct Format {
    itag: i64,
    url: String,
    video: bool,
    audio: bool,
    mp4: bool,
    codec: String,
    width: i32,
    height: i32,
    fps: i32,
    size: i64,
    kbps: i32,
    /// "en.4", and whether it is the original sound.
    track: Option<(String, String, bool, bool)>,
}

impl Format {
    fn res(&self) -> i32 {
        qt_common::format::picture_height(self.width, self.height)
    }
}

pub fn codec_name(codec: &str) -> &'static str {
    let c = codec.to_lowercase();
    let on = |p: &[&str]| p.iter().any(|p| c.starts_with(p));
    match () {
        _ if on(&["avc", "h264"]) => "H.264",
        _ if on(&["vp9", "vp09"]) => "VP9",
        _ if on(&["vp8"]) => "VP8",
        _ if on(&["av01", "av1"]) => "AV1",
        _ if on(&["hev", "hvc", "h265"]) => "HEVC",
        _ if on(&["mp4a", "aac"]) => "AAC",
        _ if on(&["opus"]) => "Opus",
        _ if on(&["vorbis"]) => "Vorbis",
        _ if on(&["mp3"]) => "MP3",
        _ => "",
    }
}

fn formats(p: &Value) -> Vec<Format> {
    let read = |f: &Value| -> Option<Format> {
        let mime = f.text("mimeType")?;
        let codecs = mime.split("codecs=\"").nth(1).unwrap_or("").trim_end_matches('"').to_string();
        let track = f.text("audioTrack/id").map(|id| {
            let name = f.text("audioTrack/displayName").unwrap_or_default();
            // "…acont=original:lang=en" inside the stream's tags; the name says it too.
            let tags = f.text("url").unwrap_or_default();
            let original = tags.contains("acont%3Doriginal")
                || name.contains("original")
                || f.flag("audioTrack/audioIsDefault") && !tags.contains("acont%3Ddubbed");
            (id, name, original, tags.contains("acont%3Ddescriptive"))
        });
        Some(Format {
            itag: f.int("itag")?,
            url: f.text("url")?,
            video: mime.starts_with("video"),
            audio: mime.starts_with("audio") || codecs.contains(','),
            mp4: mime.contains("/mp4"),
            codec: codecs,
            width: f.int("width").unwrap_or(0) as i32,
            height: f.int("height").unwrap_or(0) as i32,
            fps: f.int("fps").unwrap_or(0) as i32,
            size: f.int("contentLength").unwrap_or(-1),
            kbps: (f.int("averageBitrate").or(f.int("bitrate")).unwrap_or(0) / 1000) as i32,
            track,
        })
    };
    p.list("streamingData/formats").iter().chain(p.list("streamingData/adaptiveFormats")).filter_map(read).collect()
}

/// Dubbed videos list every language's sound together and the loudest can be a dub: only the original's streams.
fn original(all: &[Format]) -> Vec<&Format> {
    let audio: Vec<&Format> = all.iter().filter(|f| f.audio && !f.video).collect();
    let mut ids: Vec<_> = audio.iter().map(|f| f.track.as_ref().map(|t| &t.0)).collect();
    ids.dedup();
    if ids.len() <= 1 {
        return audio;
    }
    let orig: Vec<&Format> = audio.iter().copied().filter(|f| f.track.as_ref().is_some_and(|t| t.2)).collect();
    if !orig.is_empty() {
        return orig;
    }
    let first = audio[0].track.as_ref().map(|t| t.0.clone());
    audio.into_iter().filter(|f| f.track.is_none() || f.track.as_ref().map(|t| t.0.clone()) == first).collect()
}

fn best_m4a<'a>(l: &[&'a Format]) -> Option<&'a Format> {
    l.iter().filter(|f| f.mp4).max_by_key(|f| f.kbps).or_else(|| l.iter().max_by_key(|f| f.kbps)).copied()
}

fn language_of(id: &str) -> String {
    id.split('.').next().unwrap_or(id).to_string()
}

pub struct Streams {
    pub options: Vec<DownloadOption>,
    pub audio_url: Option<String>,
    pub languages: Vec<AudioLanguage>,
    pub subtitles: Vec<SubtitleTrack>,
    pub hls: Option<String>,
}

pub fn read(p: &Value) -> Streams {
    let all = formats(p);
    let audios = original(&all);
    let main = audios.iter().find_map(|a| a.track.as_ref().map(|t| language_of(&t.0)));
    let mut options = Vec::new();
    let audio_option = |f: &Format, title: String, info: &str, label: Option<&str>| DownloadOption {
        id: format!("a{}", f.itag),
        kind: FormatKind::Audio,
        title,
        info: info.into(),
        ext: if f.mp4 { "m4a" } else { "webm" }.into(),
        mime_type: if f.mp4 { "audio/mp4" } else { "audio/webm" }.into(),
        url: f.url.clone(),
        size_bytes: f.size,
        bitrate: f.kbps,
        label: label.map(Into::into),
        codec: codec_name(&f.codec).into(),
        ..Default::default()
    };
    let mut m4a: Vec<&Format> = audios.iter().copied().filter(|f| f.mp4).collect();
    m4a.sort_by_key(|f| f.kbps);
    let mut opus: Vec<&Format> = audios.iter().copied().filter(|f| !f.mp4).collect();
    opus.sort_by_key(|f| f.kbps);
    if let Some(f) = m4a.last() {
        options.push(audio_option(f, format!("M4A ({}K)", f.kbps), "Plays everywhere", None));
        if m4a.len() > 1 {
            options.push(audio_option(m4a[0], format!("M4A ({}K)", m4a[0].kbps), "Smaller file", Some("Low")));
        }
    }
    if let Some(f) = opus.last() {
        options.push(audio_option(f, format!("Opus ({}K)", f.kbps), "Best sound for its size", None));
    }

    let sound = m4a.last().or(opus.last()).copied();
    let rank = |c: &str| match codec_name(c) {
        "H.264" => 0,
        "VP9" => 1,
        "AV1" => 2,
        _ => 9,
    };
    let mut by_res: std::collections::BTreeMap<i32, (&Format, Option<&Format>)> = Default::default();
    let mut silent: Vec<&Format> = all.iter().filter(|f| f.video && !f.audio && rank(&f.codec) < 9).collect();
    silent.sort_by_key(|f| (rank(&f.codec), -f.fps, -f.kbps));
    for f in all.iter().filter(|f| f.video && f.audio && f.mp4) {
        by_res.insert(f.res(), (f, None));
    }
    if let Some(a) = sound {
        for f in silent {
            by_res.entry(f.res()).or_insert((f, Some(a)));
        }
    }
    for (res, (f, a)) in by_res {
        options.push(DownloadOption {
            id: format!("v{}", f.itag),
            kind: FormatKind::Video,
            title: quality_title(res),
            info: match res {
                ..=240 => "Low quality",
                ..=360 => "Normal quality, small file",
                ..=480 => "Good quality",
                ..=720 => "HD quality",
                _ => "Best quality, larger file",
            }
            .into(),
            url: f.url.clone(),
            audio_url: a.map(|a| a.url.clone()),
            size_bytes: f.size,
            audio_size_bytes: a.map_or(-1, |a| a.size),
            height: res,
            fps: f.fps,
            codec: codec_name(&f.codec).into(),
            label: match res {
                ..=240 => Some("Low".into()),
                1080.. => Some("HD".into()),
                _ => None,
            },
            ..Default::default()
        });
    }
    if let Some(l) = &main {
        for o in &mut options {
            o.audio_language = Some(l.clone());
        }
    }
    Streams {
        audio_url: best_m4a(&audios).map(|f| f.url.clone()),
        languages: languages(&all),
        subtitles: subtitles(p),
        hls: p.text("streamingData/hlsManifestUrl"),
        options,
    }
}

pub fn quality_title(res: i32) -> String {
    let name = match res {
        ..=360 => "Fast",
        ..=480 => "Standard",
        ..=720 => "High quality",
        ..=1080 => "Full HD",
        ..=1440 => "2K",
        _ => "4K",
    };
    format!("{name} ({res}p)")
}

fn languages(all: &[Format]) -> Vec<AudioLanguage> {
    let mut ids: Vec<&str> = Vec::new();
    for t in all.iter().filter_map(|f| f.track.as_ref()) {
        if !ids.contains(&t.0.as_str()) {
            ids.push(&t.0);
        }
    }
    if ids.len() <= 1 {
        return Vec::new();
    }
    let mut out: Vec<AudioLanguage> = ids
        .iter()
        .filter_map(|id| {
            let list: Vec<&Format> =
                all.iter().filter(|f| f.audio && !f.video && f.track.as_ref().is_some_and(|t| t.0 == *id)).collect();
            let best = best_m4a(&list)?;
            let (_, name, original, descriptive) = best.track.as_ref()?;
            let mut label = name.trim_end_matches(" (original)").trim_end_matches(" original").to_string();
            if label.is_empty() {
                label = language_of(id);
            }
            if *descriptive {
                label += " (audio description)";
            }
            if *original {
                label += " (original)";
            }
            Some(AudioLanguage {
                id: id.to_string(),
                language: language_of(id),
                label,
                original: *original,
                url: best.url.clone(),
                size_bytes: best.size,
            })
        })
        .collect();
    out.sort_by(|a, b| (!a.original, &a.label).cmp(&(!b.original, &b.label)));
    out
}

/// One WebVTT track per language and kind, people's own captions before automatic ones.
fn subtitles(p: &Value) -> Vec<SubtitleTrack> {
    let mut out: Vec<SubtitleTrack> = Vec::new();
    for t in p.list("captions/playerCaptionsTracklistRenderer/captionTracks") {
        let (Some(url), Some(language)) = (t.text("baseUrl"), t.text("languageCode")) else { continue };
        let auto = t.text("kind").as_deref() == Some("asr");
        if out.iter().any(|s| s.language == language && s.auto_generated == auto) {
            continue;
        }
        let name = text(t.at("name"));
        let name = if name.is_empty() { language.clone() } else { name };
        out.push(SubtitleTrack { language, label: name, url: vtt_url(&url), auto_generated: auto });
    }
    out.sort_by(|a, b| (a.auto_generated, &a.label).cmp(&(b.auto_generated, &b.label)));
    out
}

fn vtt_url(url: &str) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let keep = query.split('&').filter(|p| !p.is_empty() && !p.starts_with("fmt="));
    format!("{base}?{}", keep.chain(["fmt=vtt"]).collect::<Vec<_>>().join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(itag: i64, mime: &str, w: i64, h: i64, kbps: i64, extra: Value) -> Value {
        let mut v = json!({"itag": itag, "url": format!("https://cdn/{itag}"), "mimeType": mime, "width": w, "height": h, "averageBitrate": kbps * 1000, "contentLength": "1000", "fps": 30});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    }

    #[test]
    fn h264_first_then_vp9_for_the_heights_it_lacks() {
        let p = json!({"streamingData": {"formats": [f(18, "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"", 640, 360, 500, json!({}))],
            "adaptiveFormats": [
              f(137, "video/mp4; codecs=\"avc1.640028\"", 1920, 1080, 4000, json!({})), f(248, "video/webm; codecs=\"vp9\"", 1920, 1080, 3000, json!({})),
              f(313, "video/webm; codecs=\"vp9\"", 3840, 2160, 13000, json!({})), f(134, "video/mp4; codecs=\"avc1.4d401e\"", 640, 360, 300, json!({})),
              f(140, "audio/mp4; codecs=\"mp4a.40.2\"", 0, 0, 129, json!({})), f(139, "audio/mp4; codecs=\"mp4a.40.5\"", 0, 0, 48, json!({})),
              f(251, "audio/webm; codecs=\"opus\"", 0, 0, 128, json!({}))]}});
        let s = read(&p);
        let v: Vec<_> = s
            .options
            .iter()
            .filter(|o| o.kind == FormatKind::Video)
            .map(|o| (o.height, o.codec.as_str(), o.audio_url.is_some()))
            .collect();
        assert_eq!(v, [(360, "H.264", false), (1080, "H.264", true), (2160, "VP9", true)]);
        assert_eq!(s.options.iter().filter(|o| o.kind == FormatKind::Audio).count(), 3);
        assert_eq!(s.audio_url.as_deref(), Some("https://cdn/140"));
        assert_eq!(s.options.last().unwrap().total_size(), 2000);
    }

    #[test]
    fn vertical_videos_are_named_by_their_short_side() {
        let p = json!({"streamingData": {"adaptiveFormats": [f(137, "video/mp4; codecs=\"avc1\"", 1080, 1920, 1, json!({})), f(140, "audio/mp4; codecs=\"mp4a\"", 0, 0, 1, json!({}))]}});
        assert_eq!(read(&p).options.last().unwrap().title, "Full HD (1080p)");
    }

    #[test]
    fn the_original_language_wins_over_a_louder_dub() {
        let t = |id: &str, n: &str| json!({"audioTrack": {"id": id, "displayName": n}});
        let p = json!({"streamingData": {"adaptiveFormats": [
            f(1, "audio/mp4; codecs=\"mp4a\"", 0, 0, 200, t("es.3", "Spanish")), f(2, "audio/mp4; codecs=\"mp4a\"", 0, 0, 128, t("en.4", "English original"))]}});
        let s = read(&p);
        assert_eq!(s.audio_url.as_deref(), Some("https://cdn/2"));
        assert_eq!(s.languages.iter().map(|l| l.label.as_str()).collect::<Vec<_>>(), ["English (original)", "Spanish"]);
        assert_eq!(s.options[0].audio_language.as_deref(), Some("en"));
    }

    #[test]
    fn captions_become_vtt_with_own_ones_first() {
        let p = json!({"captions": {"playerCaptionsTracklistRenderer": {"captionTracks": [
            {"baseUrl": "https://y/t?v=1&lang=en&kind=asr&fmt=srv3", "name": {"runs": [{"text": "English (auto-generated)"}]}, "languageCode": "en", "kind": "asr"},
            {"baseUrl": "https://y/t?v=1&lang=bn", "name": {"simpleText": "Bangla"}, "languageCode": "bn"}]}}});
        let s = read(&p).subtitles;
        assert_eq!((s[0].label.as_str(), s[0].url.as_str()), ("Bangla", "https://y/t?v=1&lang=bn&fmt=vtt"));
        assert_eq!(s[1].url, "https://y/t?v=1&lang=en&kind=asr&fmt=vtt");
    }
}
