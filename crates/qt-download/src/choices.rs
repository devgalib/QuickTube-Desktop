//! From a found video's formats to a download request.
use qt_model::*;

pub const MP3_KBPS: i32 = 192;

struct Made {
    ext: &'static str,
    mime: &'static str,
    title: &'static str,
    info: &'static str,
    /// 0 = lossless, -1 = as the source.
    kbps: i32,
    /// Only from a stream of this kind, repackaged without loss.
    from: Option<&'static str>,
}
const MP3: Made = Made {
    ext: "mp3",
    mime: "audio/mpeg",
    title: "MP3 (192K)",
    info: "Plays everywhere: cars, speakers, any phone",
    kbps: MP3_KBPS,
    from: None,
};
const MADE: [Made; 6] = [
    Made { ext: "mp3", mime: "audio/mpeg", title: "MP3 (320K)", info: "Best MP3 quality", kbps: 320, from: None },
    Made { ext: "mp3", mime: "audio/mpeg", title: "MP3 (128K)", info: "Smallest MP3", kbps: 128, from: None },
    Made {
        ext: "aac",
        mime: "audio/aac",
        title: "AAC (.aac)",
        info: "Same sound as M4A, plain .aac file",
        kbps: -1,
        from: Some("m4a"),
    },
    Made {
        ext: "opus",
        mime: "audio/ogg",
        title: "Opus (.opus)",
        info: "Small and clear, .opus file",
        kbps: -1,
        from: Some("webm"),
    },
    Made {
        ext: "flac",
        mime: "audio/flac",
        title: "FLAC (lossless)",
        info: "Studio-quality, bigger file",
        kbps: 0,
        from: None,
    },
    Made {
        ext: "wav",
        mime: "audio/wav",
        title: "WAV (uncompressed)",
        info: "For editing apps, largest file",
        kbps: 0,
        from: None,
    },
];

fn best<'a>(l: &[&'a DownloadOption], ext: &str) -> Option<&'a DownloadOption> {
    // The first of equals, as listed.
    l.iter().rev().max_by_key(|o| (o.ext == ext, o.bitrate)).copied()
}

/// Adds the audio formats people ask for, made on this computer from the site's best sound: MP3 192K right after the
/// best audio, the others after the site's own. Nothing changes when the site has MP3 itself, or no sound.
pub fn with_mp3(options: Vec<DownloadOption>, duration_sec: i64) -> Vec<DownloadOption> {
    let audio: Vec<&DownloadOption> = options.iter().filter(|o| o.kind == FormatKind::Audio).collect();
    if audio.is_empty() || audio.iter().any(|o| o.ext == "mp3") {
        return options;
    }
    let native: Vec<&DownloadOption> = audio.iter().copied().filter(|o| !o.extract_audio).collect();
    let main = best(&native, "m4a").unwrap_or(audio[0]);
    let make = |s: &DownloadOption, m: &Made, id: String| DownloadOption {
        id,
        title: m.title.into(),
        info: m.info.into(),
        ext: m.ext.into(),
        mime_type: m.mime.into(),
        label: None,
        bitrate: if m.kbps >= 0 { m.kbps } else { s.bitrate },
        size_bytes: made_size(s, m, duration_sec),
        ..s.clone()
    };
    let mp3 = make(main, &MP3, format!("mp3-{}", main.id));
    let extra: Vec<DownloadOption> = MADE
        .iter()
        .filter_map(|m| {
            let source = match m.from {
                None => main,
                Some(e) => best(&native.iter().copied().filter(|o| o.ext == e).collect::<Vec<_>>(), e)?,
            };
            let kbps = if m.kbps > 0 { m.kbps.to_string() } else { String::new() };
            Some(make(source, m, format!("{}{kbps}-{}", m.ext, source.id)))
        })
        .collect();
    let first = options.iter().position(|o| o.kind == FormatKind::Audio).unwrap_or(0) + 1;
    let last = options.iter().rposition(|o| o.kind == FormatKind::Audio).unwrap_or(0) + 1;
    let mut out = options;
    out.splice(last..last, extra);
    out.insert(first, mp3);
    out
}

/// Exact for MP3 and WAV when the length is known, about right otherwise.
fn made_size(s: &DownloadOption, m: &Made, duration_sec: i64) -> i64 {
    let lossless = 1411.0 * 1000.0 / 8.0 * if m.ext == "flac" { 0.6 } else { 1.0 };
    // Sound taken out of a video is about an eighth of it.
    let size = if s.extract_audio { s.size_bytes / 8 } else { s.size_bytes };
    let seconds = if duration_sec > 0 {
        duration_sec as f64
    } else if size > 0 {
        size as f64 * 8.0 / 1000.0 / f64::from(if s.bitrate > 0 { s.bitrate } else { 128 })
    } else {
        return s.size_bytes;
    };
    match m.kbps {
        0 => (seconds * lossless) as i64,
        k if k > 0 => (seconds * f64::from(k) * 1000.0 / 8.0) as i64,
        _ => size,
    }
}

/// The format of Settings → Downloads → Default format, or the nearest there is.
pub fn default_choice<'a>(options: &'a [DownloadOption], quality: &str) -> Option<&'a DownloadOption> {
    let audio = || options.iter().filter(|o| o.kind == FormatKind::Audio);
    let video = || options.iter().filter(|o| o.kind == FormatKind::Video && !o.extract_audio);
    let sized: Vec<i32> = video().map(|o| o.height).filter(|h| *h > 0).collect();
    let by = |h: Option<i32>| video().find(|o| Some(o.height) == h);
    match quality {
        "AUDIO" => audio().next(),
        "MP3" => audio().find(|o| o.ext == "mp3").or_else(|| audio().next()),
        "BEST" => by(sized.iter().max().copied()),
        q => match default_quality::height_of(q) {
            Some(h) => by(default_quality::pick(&sized, h)),
            // "Recommended": the best up to 720p.
            None => by(sized.iter().filter(|h| **h <= 720).max().or(sized.iter().min()).copied()),
        },
    }
    .or_else(|| video().next_back())
    .or_else(|| options.first())
}

/// One quality for a whole list; each video gets its closest format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchQuality {
    Audio,
    P360,
    P720,
    P1080,
    Best,
}
impl BatchQuality {
    pub const ALL: [Self; 5] = [Self::Audio, Self::P360, Self::P720, Self::P1080, Self::Best];
    pub fn name(self) -> &'static str {
        ["AUDIO", "P360", "P720", "P1080", "BEST"][self as usize]
    }
    pub fn from_name(s: &str) -> Self {
        Self::ALL.into_iter().find(|q| q.name() == s).unwrap_or(Self::P720)
    }
    pub fn label(self) -> &'static str {
        ["Music (M4A)", "Fast (360p)", "High quality (720p)", "Full HD (1080p)", "Best available"][self as usize]
    }
    pub fn hint(self) -> &'static str {
        ["Audio only, smallest", "Small files", "Recommended", "Large files", "Up to 4K"][self as usize]
    }
    fn height(self) -> Option<i32> {
        [None, Some(360), Some(720), Some(1080), Some(i32::MAX)][self as usize]
    }
}

pub fn pick(options: &[DownloadOption], q: BatchQuality) -> Option<&DownloadOption> {
    let Some(target) = q.height() else {
        let own = options.iter().filter(|o| o.kind == FormatKind::Audio && !o.extract_audio);
        return own.min_by_key(|o| (o.ext != "m4a", -o.bitrate)).or_else(|| options.iter().find(|o| o.extract_audio));
    };
    let video = || options.iter().filter(|o| o.kind == FormatKind::Video && !o.extract_audio);
    video()
        .filter(|o| o.height > 0 && o.height <= target)
        .max_by_key(|o| o.height)
        .or_else(|| video().filter(|o| o.height > target).min_by_key(|o| o.height))
        .or_else(|| video().next())
}

/// What the download window's extras ask for: sound languages (the first in the video's order is the main one), the
/// thumbnail, captions inside the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extras {
    pub languages: Vec<String>,
    pub save_thumbnail: bool,
    pub embed_subtitles: bool,
}

/// The format with the chosen languages as its sound, and what else goes into the file.
pub fn apply_extras(
    option: &DownloadOption,
    all: &[AudioLanguage],
    choice: &Extras,
) -> (DownloadOption, Option<DownloadExtras>) {
    let picked: Vec<&AudioLanguage> = all.iter().filter(|l| choice.languages.contains(&l.id)).collect();
    let original = all.iter().find(|l| l.original).or(all.first());
    let mut o = option.clone();
    let mut main = original.map(|l| l.language.clone()).or(option.audio_language.clone());
    let mut extra: Vec<&AudioLanguage> = Vec::new();
    let from_m4a = option.kind == FormatKind::Audio
        && !option.extract_audio
        && option.ext != "opus"
        && option.mime_type != "audio/webm";
    if let Some(first) = picked.first() {
        if option.kind == FormatKind::Video && option.audio_url.is_some() {
            o.audio_url = Some(first.url.clone());
            o.audio_size_bytes = first.size_bytes;
            o.audio_language = Some(first.language.clone());
            main = Some(first.language.clone());
            extra = picked[1..].to_vec();
        } else if option.kind == FormatKind::Video {
            // The sound is part of this file: it stays, and the others are added.
            extra = picked.iter().copied().filter(|l| Some(&l.id) != original.map(|x| &x.id)).collect();
        } else if from_m4a {
            o.url = first.url.clone();
            if option.ext == "m4a" {
                o.size_bytes = first.size_bytes;
            }
            o.audio_language = Some(first.language.clone());
            main = Some(first.language.clone());
        }
    }
    let video = option.kind == FormatKind::Video;
    let e = DownloadExtras {
        main_language: main.filter(|_| all.len() > 1),
        audio: extra
            .iter()
            .map(|l| ExtraAudio {
                url: l.url.clone(),
                language: l.language.clone(),
                label: l.label.clone(),
                size_bytes: l.size_bytes,
            })
            .collect(),
        save_thumbnail: choice.save_thumbnail && video,
        embed_subtitles: choice.embed_subtitles && video,
    };
    (o, (!e.is_empty()).then_some(e))
}

/// The video a format belongs to.
#[derive(Debug, Clone, Default)]
pub struct Source {
    pub title: String,
    pub page_url: Option<String>,
    pub thumbnail: Option<String>,
    pub duration_sec: i64,
    pub headers: Vec<(String, String)>,
}

pub fn request(o: &DownloadOption, s: &Source) -> DownloadRequest {
    let quality = match o.kind {
        // A photo has no quality to tell apart.
        FormatKind::Image => None,
        FormatKind::Video if o.height > 0 => Some(format!("{}p", o.height)),
        // Unknown height: "High quality (HD)" → "HD".
        FormatKind::Video => {
            let l = o
                .title
                .rsplit_once('(')
                .and_then(|x| x.1.split(')').next())
                .filter(|l| !l.trim().is_empty() && l.len() <= 8);
            Some(l.unwrap_or("Video").to_string())
        }
        FormatKind::Audio if o.bitrate > 0 => Some(format!("{} {}K", o.ext.to_uppercase(), o.bitrate)),
        FormatKind::Audio => Some(o.ext.to_uppercase()),
    };
    DownloadRequest {
        title: if s.title.trim().is_empty() { "video".into() } else { s.title.clone() },
        url: o.url.clone(),
        audio_url: o.audio_url.clone(),
        ext: o.ext.clone(),
        mime_type: o.mime_type.clone(),
        page_url: s.page_url.clone(),
        thumbnail: s.thumbnail.clone(),
        quality,
        size_bytes: o.size_bytes,
        audio_size_bytes: o.audio_size_bytes,
        duration_sec: s.duration_sec,
        headers: s.headers.clone(),
        protocol: o.protocol,
        extract_audio: o.extract_audio,
        images: o.images.clone(),
        ..Default::default()
    }
}

/// Only a part: its own name ("Title (cut 1m23s-4m56s)"), length and sizes.
pub fn cut(mut r: DownloadRequest, from_ms: i64, to_ms: i64) -> DownloadRequest {
    let label = |ms: i64| {
        let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
        match (h, m) {
            (0, 0) => format!("{s}s"),
            (0, _) => format!("{m}m{s}s"),
            _ => format!("{h}h{m}m{s}s"),
        }
    };
    let share = if r.duration_sec > 0 {
        ((to_ms - from_ms) as f64 / 1000.0 / r.duration_sec as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let scaled = |n: i64| if n > 0 { ((n as f64 * share) as i64).max(1) } else { n };
    r.title = format!("{} (cut {}-{})", r.title, label(from_ms), label(to_ms));
    r.size_bytes = scaled(r.size_bytes);
    r.audio_size_bytes = scaled(r.audio_size_bytes);
    r.duration_sec = ((to_ms - from_ms) / 1000).max(1);
    r.clip_start_ms = from_ms;
    r.clip_end_ms = to_ms;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(id: &str, ext: &str, kbps: i32, extract: bool) -> DownloadOption {
        DownloadOption {
            id: id.into(),
            kind: FormatKind::Audio,
            ext: ext.into(),
            url: format!("https://x/{id}"),
            bitrate: kbps,
            extract_audio: extract,
            ..Default::default()
        }
    }
    fn v(h: i32) -> DownloadOption {
        DownloadOption {
            id: format!("v{h}"),
            title: format!("{h}p"),
            url: format!("u{h}"),
            audio_url: Some("orig".into()),
            height: h,
            ..Default::default()
        }
    }
    fn ids(l: &[DownloadOption]) -> Vec<&str> {
        l.iter().map(|o| o.id.as_str()).collect()
    }

    #[test]
    fn mp3_comes_from_the_best_aac_and_sits_second() {
        let out = with_mp3(
            vec![a("opus", "webm", 160, false), a("aac", "m4a", 128, false), a("aac-low", "m4a", 48, false), v(720)],
            -1,
        );
        assert_eq!(
            ids(&out),
            [
                "opus",
                "mp3-aac",
                "aac",
                "aac-low",
                "mp3320-aac",
                "mp3128-aac",
                "aac-aac",
                "opus-opus",
                "flac-aac",
                "wav-aac",
                "v720"
            ]
        );
        assert_eq!(
            [1, 4, 5, 6, 7, 8, 9].map(|i| (out[i].ext.as_str(), out[i].bitrate)),
            [("mp3", 192), ("mp3", 320), ("mp3", 128), ("aac", 128), ("opus", 160), ("flac", 0), ("wav", 0)]
        );
        assert_eq!((out[1].mime_type.as_str(), out[1].url.as_str()), ("audio/mpeg", "https://x/aac"));
    }

    #[test]
    fn a_videos_own_sound_and_sizes_from_its_length() {
        let out = with_mp3(vec![a("x", "m4a", 0, true), v(720)], 62);
        assert_eq!(ids(&out), ["x", "mp3-x", "mp3320-x", "mp3128-x", "flac-x", "wav-x", "v720"]);
        assert!(out[1].extract_audio);
        assert_eq!((out[1].size_bytes, out[5].size_bytes), (1_488_000, 10_935_250));
        assert_eq!(ids(&with_mp3(vec![v(1)], -1)), ["v1"]);
        assert_eq!(ids(&with_mp3(vec![a("m", "mp3", 128, false), v(1)], -1)), ["m", "v1"]);
    }

    #[test]
    fn the_default_format_is_exact_then_higher_then_lower() {
        let all = [a("m4a", "m4a", 0, false), a("mp3", "mp3", 0, false), v(144), v(360), v(1080), v(2160)];
        let c = |q: &str| default_choice(&all, q).unwrap().id.as_str();
        assert_eq!(
            ["P360", "P720", "P1440", "P4320", "BEST", "AUDIO", "MP3", "ASK"].map(c),
            ["v360", "v1080", "v2160", "v2160", "v2160", "m4a", "mp3", "v360"]
        );
        assert_eq!(default_choice(&[v(144), v(360)], "P1080").unwrap().id, "v360");
    }

    #[test]
    fn a_batch_takes_the_closest_quality() {
        let o = [
            a("w", "webm", 160, false),
            a("m", "m4a", 128, false),
            a("s", "m4a", 48, false),
            v(144),
            v(360),
            v(720),
            v(1080),
        ];
        assert_eq!(
            [BatchQuality::P720, BatchQuality::Best, BatchQuality::Audio].map(|q| pick(&o, q).unwrap().id.clone()),
            ["v720", "v1080", "m"]
        );
        assert_eq!(pick(&[v(144), v(240)], BatchQuality::P360).unwrap().height, 240);
        assert_eq!(pick(&[v(480), v(720)], BatchQuality::P360).unwrap().height, 480);
        assert_eq!(BatchQuality::ALL.map(|q| BatchQuality::from_name(q.name())), BatchQuality::ALL);
    }

    #[test]
    fn chosen_languages_go_into_the_download() {
        let l = |id: &str, lang: &str, original, url: &str| AudioLanguage {
            id: id.into(),
            language: lang.into(),
            label: lang.into(),
            original,
            url: url.into(),
            size_bytes: 100,
        };
        let langs = [l("en.4", "en", true, "orig"), l("es.3", "es", false, "es-url"), l("hi.3", "hi", false, "hi-url")];
        let want =
            |ids: &[&str]| Extras { languages: ids.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        let (o, e) = apply_extras(&v(720), &langs, &Extras { save_thumbnail: true, ..want(&["es.3", "hi.3"]) });
        let e = e.unwrap();
        assert_eq!(
            (o.audio_url.as_deref(), e.main_language.as_deref(), e.audio[0].language.as_str(), e.save_thumbnail),
            (Some("es-url"), Some("es"), "hi", true)
        );
        let (o, e) = apply_extras(&v(720), &langs, &want(&["en.4"]));
        assert_eq!(
            (o.audio_url.as_deref(), e),
            (Some("orig"), Some(DownloadExtras { main_language: Some("en".into()), ..Default::default() }))
        );
        let m4a = a("a", "m4a", 0, false);
        assert_eq!(apply_extras(&m4a, &langs, &want(&["hi.3"])).0.url, "hi-url");
        let muxed = DownloadOption { audio_url: None, ..v(360) };
        let (o, e) = apply_extras(&muxed, &langs, &want(&["en.4", "es.3"]));
        assert_eq!((o.audio_url, e.unwrap().audio.len()), (None, 1));
    }

    #[test]
    fn a_cut_gets_its_own_name_length_and_sizes() {
        let r = DownloadRequest {
            title: "Song".into(),
            size_bytes: 100_000,
            audio_size_bytes: 10_000,
            duration_sec: 200,
            ..Default::default()
        };
        let r = cut(r, 83_000, 123_000);
        assert_eq!((r.title.as_str(), r.clip_start_ms, r.clip_end_ms), ("Song (cut 1m23s-2m3s)", 83_000, 123_000));
        assert_eq!((r.duration_sec, r.size_bytes, r.audio_size_bytes), (40, 20_000, 2_000));
    }
}
