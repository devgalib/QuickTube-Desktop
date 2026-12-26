//! Media addresses found on a page → download choices for *the* video the user is on. Declared quality lists are kept
//! whole; sniffed streams must match the video's length, so previews, adverts and other videos are dropped.
use crate::media::*;
use futures_util::future::join_all;
use qt_common::{re, urls};
use qt_model::*;
use qt_net::{Headers, Http, header_of, hls, html::unescape, json::Jx};
use serde_json::Value;

/// The choices, and what happened on the way (shown under "Technical details").
#[derive(Debug, Default)]
pub struct Resolved {
    pub options: Vec<DownloadOption>,
    pub report: Vec<String>,
}

struct Probed {
    c: Candidate,
    mime: String,
    size: i64,
    duration: Option<f64>,
}

struct Hls {
    source: String,
    variants: Vec<String>,
    duration: f64,
    live: bool,
    options: Vec<DownloadOption>,
    labelled: bool,
}

/// Two lengths of the same video: within 3 s or 5 %, whichever is larger.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= (b * 0.05).max(3.0)
}

pub fn title_for(height: i32, label: Option<&str>, fallback: &str) -> String {
    match (height, label) {
        (1..=360, _) => format!("Fast ({height}p)"),
        (361..=576, _) => format!("Standard ({height}p)"),
        (577..=720, _) => format!("High quality ({height}p)"),
        (721..=1100, _) => format!("Full HD ({height}p)"),
        (1101..=1999, _) => format!("2K ({height}p)"),
        (2000.., _) => format!("4K ({height}p)"),
        (_, Some(l)) => format!("Video ({l})"),
        _ => fallback.into(),
    }
}

fn host(u: &str) -> String {
    urls::host(u).unwrap_or_default()
}

/// Players send Origin with their requests, and many servers refuse those without it.
fn with_origin(headers: &[(String, String)]) -> Headers {
    let mut h = headers.to_vec();
    if header_of(headers, "Origin").is_none()
        && let Some(u) = header_of(headers, "Referer").and_then(|r| url::Url::parse(r).ok())
    {
        h.push(("Origin".into(), u.origin().ascii_serialization()));
    }
    h
}

pub async fn resolve(
    http: &Http,
    input: &[Candidate],
    raw_headers: &[(String, String)],
    length: Option<f64>,
) -> Resolved {
    let headers = &with_origin(raw_headers);
    let length = length.filter(|l| *l > 0.0);
    let mut report = vec![format!("candidates: {}", input.len())];
    let mut all: Vec<Candidate> = Vec::new();
    for c in input {
        if c.remote_list {
            let list = http.get_json(&c.url, headers).await.map(|v| quality_list(&v)).unwrap_or_default();
            report.push(format!("list {} → {} items", host(&c.url), list.len()));
            all.extend(list);
        } else {
            all.push(c.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|c| urls::is_web_link(&c.url) && seen.insert(c.url.clone()));
    let is_hls = |c: &Candidate| c.hls || is_playlist_url(&c.url);
    let playlists: Vec<Candidate> = all.iter().filter(|c| is_hls(c)).take(10).cloned().collect();
    let files: Vec<Candidate> = all.iter().filter(|c| !is_hls(c) && !is_segment(&c.url)).take(10).cloned().collect();
    let (loaded, probed) = tokio::join!(
        join_all(playlists.iter().map(|c| hls_options(http, c, headers))),
        join_all(files.iter().map(|c| probe(http, c, headers)))
    );

    // ---- playlists ----
    let mut streams = Vec::new();
    for (c, r) in playlists.iter().zip(loaded) {
        match r {
            Ok(h) => {
                report.push(format!(
                    "hls {} → {} qualities, {:.0}s{}",
                    host(&c.url),
                    h.options.len(),
                    h.duration,
                    if h.live { " (live)" } else { "" }
                ));
                streams.push(h);
            }
            Err(e) => report.push(format!("hls {} → {e}", host(&c.url))),
        }
    }
    let variants: Vec<String> = streams.iter().flat_map(|h| h.variants.clone()).collect();
    streams.retain(|h| !variants.contains(&h.source) && !h.live);
    if let Some(l) = length {
        if streams.iter().any(|h| close(h.duration, l)) {
            streams.retain(|h| close(h.duration, l));
        }
    } else if streams.len() > 1 && !streams.iter().any(|h| h.labelled) {
        // No length to go by: the longest stream is the video, not an advert.
        streams.sort_by(|a, b| b.duration.total_cmp(&a.duration));
        streams.truncate(1);
    }
    let hls_choices: Vec<DownloadOption> = streams.into_iter().flat_map(|h| h.options).collect();

    // ---- plain files ----
    let mut good = Vec::new();
    for (c, p) in files.into_iter().zip(probed) {
        report.push(match &p {
            Some(p) => {
                format!("file {} → {} {} B", host(&c.url), if p.mime.is_empty() { "?" } else { &p.mime }, p.size)
            }
            None => format!("file {} → unreachable", host(&c.url)),
        });
        // A declared quality stays even when the check is refused: the download itself may still work.
        let declared = c.label.is_some() || c.height > 0;
        let p = p.or_else(|| declared.then(|| Probed { mime: mime_for(&c.url).into(), c, size: -1, duration: None }));
        good.extend(p.filter(|p| {
            let m = &p.mime;
            m.is_empty()
                || m.starts_with("video")
                || m.starts_with("audio")
                || m.contains("octet-stream")
                || m.contains("mp4")
        }));
    }
    if let Some(l) = length {
        // Another length is another video the page loaded.
        let before = good.len();
        good.retain(|p| p.duration.is_none_or(|d| close(d, l)));
        if good.len() < before {
            report.push(format!("files: {} of another length dropped", before - good.len()));
        }
    }
    let (labelled, mut other): (Vec<Probed>, Vec<Probed>) =
        good.into_iter().partition(|p| p.c.label.is_some() || p.c.height > 0);
    let biggest = other.iter().map(|p| p.size).max().unwrap_or(0);
    // Hover previews are a few hundred KB: dropped when a real file exists.
    other.retain(|p| p.size < 0 || biggest < 3_000_000 || p.size >= biggest / 4);
    other.sort_by_key(|p| (p.duration.is_none(), -p.size));
    other.truncate(if labelled.is_empty() { 3 } else { 0 });
    let several = other.len() > 1;
    let has_labelled = !labelled.is_empty();
    let file_choices: Vec<DownloadOption> = labelled
        .into_iter()
        .chain(other)
        .enumerate()
        .map(|(i, p)| {
            let m = if p.mime.trim().is_empty() || p.mime.contains("octet-stream") {
                mime_for(&p.c.url).to_string()
            } else {
                p.mime.split(';').next().unwrap_or_default().trim().to_string()
            };
            let ext = ext_for(&m);
            let fallback = if several { format!("Video {}", i + 1) } else { "Video".into() };
            DownloadOption {
                id: format!("f{i}"),
                kind: if m.starts_with("audio") { FormatKind::Audio } else { FormatKind::Video },
                title: title_for(p.c.height, p.c.label.as_deref(), &fallback),
                info: ext.to_uppercase(),
                ext: ext.into(),
                mime_type: m,
                url: p.c.url,
                size_bytes: p.size,
                height: p.c.height,
                ..Default::default()
            }
        })
        .collect();

    let audio: Vec<DownloadOption> = file_choices.iter().filter(|o| o.kind == FormatKind::Audio).cloned().collect();
    // Unnamed files next to a stream are usually previews.
    let pool =
        if !hls_choices.is_empty() && !has_labelled { hls_choices } else { [file_choices, hls_choices].concat() };
    let mut videos: Vec<DownloadOption> = Vec::new();
    for o in pool.into_iter().filter(|o| o.kind == FormatKind::Video) {
        // One choice per quality; a plain file beats a playlist (faster, no conversion).
        match videos.iter_mut().find(|v| if o.height > 0 { v.height == o.height } else { v.url == o.url }) {
            Some(v) if v.protocol == StreamProtocol::Hls && o.protocol == StreamProtocol::Http => *v = o,
            Some(_) => {}
            None => videos.push(o),
        }
    }
    videos.sort_by_key(|o| (o.height == 0, o.height));
    let sound = videos
        .iter()
        .filter(|o| o.height == 0 || o.height >= 240)
        .min_by_key(|o| if o.height > 0 { o.height } else { 9999 })
        .map(sound_of);
    Resolved { options: audio.into_iter().chain(sound).chain(videos).collect(), report }
}

/// "Audio only", made from the video: the size stays the video's, because that is what gets downloaded.
pub fn sound_of(v: &DownloadOption) -> DownloadOption {
    DownloadOption {
        id: format!("a-{}", v.id),
        kind: FormatKind::Audio,
        title: "M4A (audio only)".into(),
        info: "Sound of this video".into(),
        ext: "m4a".into(),
        mime_type: "audio/mp4".into(),
        extract_audio: true,
        label: None,
        height: 0,
        codec: "AAC".into(),
        ..v.clone()
    }
}

/// A list of qualities as many "get media" addresses answer.
fn quality_list(root: &Value) -> Vec<Candidate> {
    let empty = Vec::new();
    let items = match root {
        Value::Array(a) => a,
        Value::Object(o) => o.values().find_map(Value::as_array).unwrap_or(&empty),
        _ => &empty,
    };
    let read = |o: &Value| {
        let url = ["videoUrl", "url", "src", "file"].iter().find_map(|k| o.text(k))?;
        let label = ["quality", "label", "height"].iter().find_map(|k| o.text(k));
        Some(Candidate {
            url: unescape(&url),
            height: label.as_deref().map(height_of).unwrap_or(0),
            label: label.map(|l| if re!(r"^\d{3,4}$").is_match(&l) { format!("{l}p") } else { l }),
            remote_list: false,
            hls: o.text("format").is_some_and(|f| f.eq_ignore_ascii_case("hls")),
        })
    };
    items.iter().filter_map(read).collect()
}

async fn hls_options(http: &Http, c: &Candidate, headers: &[(String, String)]) -> qt_net::Result<Hls> {
    let base = DownloadOption { info: "MP4 · HLS".into(), protocol: StreamProtocol::Hls, ..Default::default() };
    match http.playlist(&c.url, headers).await? {
        hls::Playlist::Media(m) => Ok(Hls {
            source: c.url.clone(),
            variants: vec![],
            duration: m.duration_sec(),
            live: !m.end_list,
            labelled: c.label.is_some(),
            options: vec![DownloadOption {
                id: "h0".into(),
                title: title_for(c.height, c.label.as_deref(), "Video"),
                url: c.url.clone(),
                height: c.height,
                ..base
            }],
        }),
        hls::Playlist::Master(m) => {
            let best =
                m.variants.iter().max_by_key(|v| v.bandwidth).ok_or(qt_net::Error::Bad("Empty playlist".into()))?;
            let media = http.media_playlist(&best.url, headers).await?;
            let duration = media.duration_sec();
            let one = m.variants.len() == 1;
            let options = m
                .variants
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let group: Vec<_> =
                        m.audios.iter().filter(|a| v.audio_group.as_deref() == Some(&a.group_id)).collect();
                    let audio = group.iter().find(|a| a.is_default).or(group.first());
                    let h = match (v.width, v.height) {
                        (_, 0) => {
                            if one {
                                c.height
                            } else {
                                0
                            }
                        }
                        (w, h) if w > 0 && w < h => w,
                        (_, h) => h,
                    };
                    DownloadOption {
                        id: format!("h{i}"),
                        title: title_for(h, c.label.as_deref().filter(|_| one), &format!("Quality {}", i + 1)),
                        url: v.url.clone(),
                        audio_url: audio.map(|a| a.url.clone()),
                        size_bytes: if v.bandwidth > 0 && duration > 0.0 {
                            (v.bandwidth as f64 * duration / 8.0) as i64
                        } else {
                            -1
                        },
                        height: h,
                        fps: v.fps,
                        codec: v.codecs.as_deref().map(qt_youtube::codec_name).unwrap_or("").into(),
                        ..base.clone()
                    }
                })
                .collect();
            Ok(Hls {
                source: c.url.clone(),
                variants: m.variants.iter().map(|v| v.url.clone()).collect(),
                duration,
                live: !media.end_list,
                options,
                labelled: c.label.is_some() || !one,
            })
        }
    }
}

/// Size and type, plus the length when the file starts with its MP4 header.
async fn probe(http: &Http, c: &Candidate, headers: &[(String, String)]) -> Option<Probed> {
    let (head, mime, size) = http.head_bytes(&c.url, headers, 64 * 1024).await.ok()?;
    Some(Probed { c: c.clone(), mime, size, duration: mp4_duration(&head) })
}
