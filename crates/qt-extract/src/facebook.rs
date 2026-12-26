//! Facebook posts, reels and videos as a desktop browser sees them: the page carries the player's whole quality ladder
//! and the ready-made SD/HD files. One request and no account.
use crate::{media::Candidate, profiles, resolver::sound_of};
use qt_common::{re, urls};
use qt_model::*;
use qt_net::{DESKTOP_UA, Headers, Http, header_of, headers, html::*, json::Jx};
use regex::Regex;
use serde_json::Value;

pub fn is_facebook(url: &str) -> bool {
    urls::platform_of(url) == urls::Platform::Facebook
}

fn browser_headers(cookie: Option<&str>) -> Headers {
    let mut h = headers(&[
        ("User-Agent", DESKTOP_UA),
        ("Sec-Fetch-Mode", "navigate"),
        ("Sec-Fetch-Dest", "document"),
        ("Sec-Fetch-Site", "none"),
        ("Upgrade-Insecure-Requests", "1"),
    ]);
    if let Some(c) = cookie {
        h.push(("Cookie".into(), c.into()));
    }
    h
}

pub async fn extract(http: &Http, url: &str, extra: &[(String, String)]) -> Option<ExtractedPage> {
    if !is_facebook(url) {
        return None;
    }
    // A share link redirects to the post it stands for: that address says which video is meant.
    let p = http.page(url, &browser_headers(header_of(extra, "Cookie"))).await.ok()?;
    parse(&p.body, &p.url)
}

/// A profile's reels and videos, from its two tabs.
pub async fn list(http: &Http, profile: &profiles::Profile, cookie: Option<&str>, max: usize) -> Vec<ProfileEntry> {
    let u = &profile.url;
    let pages = if u.contains("profile.php") {
        [format!("{u}&sk=reels_tab"), format!("{u}&sk=videos")]
    } else {
        [format!("{u}/reels/"), format!("{u}/videos")]
    };
    let mut out: Vec<(String, ProfileEntry)> = Vec::new();
    for p in pages {
        let Ok(p) = http.page(&p, &browser_headers(cookie)).await else { continue };
        for e in profile_entries(&p.body) {
            // Both tabs list many of the same videos.
            let key = profiles::key(profiles::Site::Facebook, &e.url);
            if !out.iter().any(|(k, _)| *k == key) {
                out.push((key, e));
            }
        }
    }
    out.into_iter().map(|e| e.1).take(max).collect()
}

pub fn profile_entries(html: &str) -> Vec<ProfileEntry> {
    let t = html.replace("\\/", "/");
    let thumb = |id: &str| -> Option<String> {
        let direct = Regex::new(&format!(r#""id":"{id}","first_frame_thumbnail":"(https:[^"]+)""#)).ok()?;
        if let Some(c) = direct.captures(&t) {
            return Some(c[1].to_string());
        }
        let at = t.find(&format!("\"id\":\"{id}\""))?;
        let c = re!(r#""(?:uri|first_frame_thumbnail)":"(https://scontent[^"]+)""#).captures(&t[at..])?;
        (c.get(0)?.start() < 4000).then(|| c[1].to_string())
    };
    let mut ids: Vec<(String, String)> = Vec::new();
    let mut add = |id: &str, link: String| {
        if !ids.iter().any(|(i, _)| i == id) {
            ids.push((id.into(), link));
        }
    };
    for c in re!(r"facebook\.com/reel/(\d{6,})").captures_iter(&t) {
        add(&c[1], format!("https://www.facebook.com/reel/{}", &c[1]));
    }
    for c in re!(r#"facebook\.com/[^"/?]+/videos/(?:[^"/?]+/)?(\d{6,})"#).captures_iter(&t) {
        add(&c[1], format!("https://www.facebook.com/watch/?v={}", &c[1]));
    }
    ids.into_iter()
        .map(|(id, url)| ProfileEntry { url, title: None, thumbnail: thumb(&id).map(|u| unescape(&u)) })
        .collect()
}

/// The id of the one video an address is about; `None` for feeds.
pub fn video_id(url: &str) -> Option<String> {
    if !is_facebook(url) {
        return None;
    }
    let c = re!(r"/(?:reel|reels|videos)/(?:[^/?#]+/)?(\d{6,})|[?&](?:v|video_id)=(\d{6,})").captures(url)?;
    c.get(1).or(c.get(2)).map(|m| m.as_str().into())
}

struct Rep {
    url: String,
    video: bool,
    codec: String,
    res: i32,
    bandwidth: i64,
}

fn rank(codec: &str) -> i32 {
    match () {
        _ if codec.starts_with("avc") => 0,
        _ if codec.starts_with("vp09") || codec.starts_with("vp9") => 1,
        _ if codec.starts_with("av01") => 2,
        _ if codec.starts_with("hvc") || codec.starts_with("hev") => 3,
        _ => 9,
    }
}

/// Signed-in pages carry many videos (the next reels, the feed), each quality list followed by its "video_id": only the
/// one the address names is used. Several videos and an address naming none gives nothing rather than someone else's.
pub fn parse(html: &str, page_url: &str) -> Option<ExtractedPage> {
    let blocks = quality_lists(html);
    let mut ids: Vec<&str> = blocks.iter().filter_map(|b| b.1).collect();
    ids.sort();
    ids.dedup();
    let wanted = video_id(page_url).or_else(|| (ids.len() == 1).then(|| ids[0].to_string()));
    if wanted.is_none() && ids.len() > 1 {
        return None;
    }
    let chosen = match &wanted {
        Some(w) if !ids.is_empty() => Some(blocks.iter().position(|b| b.1 == Some(w.as_str()))?),
        _ => (!blocks.is_empty()).then_some(0),
    };
    // The page's first length belongs to its first video.
    let duration = duration_ms(html, wanted.as_deref())
        .or_else(|| duration_ms(html, None).filter(|_| chosen.is_none_or(|c| c == 0)))
        .map(|d| d / 1000.0);
    let reps: Vec<Rep> = chosen
        .and_then(|c| serde_json::from_str::<Vec<Value>>(blocks[c].0).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|o| {
            let (w, h) = (o.int("width").unwrap_or(0) as i32, o.int("height").unwrap_or(0) as i32);
            Some(Rep {
                url: o.text("base_url").filter(|u| u.starts_with("http"))?,
                video: o.text("mime_type").is_some_and(|m| m.starts_with("video")),
                codec: o.text("codecs").unwrap_or_default().to_lowercase(),
                res: if w > 0 && w < h { w } else { h },
                bandwidth: o.int("bandwidth").unwrap_or(0),
            })
        })
        .collect();
    let size = |bw: i64| duration.filter(|_| bw > 0).map_or(-1, |d| (bw as f64 / 8.0 * d) as i64);
    let mut options: Vec<DownloadOption> = Vec::new();
    let mut audios: Vec<&Rep> = reps.iter().filter(|r| !r.video).collect();
    audios.sort_by_key(|r| -r.bandwidth);
    audios.dedup_by_key(|r| r.bandwidth / 8000);
    for (i, a) in audios.iter().enumerate() {
        options.push(DownloadOption {
            id: format!("fa{i}"),
            kind: FormatKind::Audio,
            title: format!("M4A ({}K)", a.bandwidth / 1000),
            info: "Audio".into(),
            ext: "m4a".into(),
            mime_type: "audio/mp4".into(),
            url: a.url.clone(),
            size_bytes: size(a.bandwidth),
            bitrate: (a.bandwidth / 1000) as i32,
            codec: "AAC".into(),
            ..Default::default()
        });
    }
    if let Some(audio) = audios.first() {
        for (rung, v) in ladder(&reps) {
            options.push(DownloadOption {
                id: format!("fv{rung}"),
                title: ladder_title(rung),
                info: "MP4".into(),
                url: v.url.clone(),
                audio_url: Some(audio.url.clone()),
                size_bytes: size(v.bandwidth),
                audio_size_bytes: size(audio.bandwidth),
                height: rung,
                codec: qt_youtube::codec_name(&v.codec).into(),
                label: (rung >= 1080).then(|| "HD".into()),
                ..Default::default()
            });
        }
    }
    // The ready-made files, when the page has no ladder (and only one video).
    if !options.iter().any(|o| o.kind == FormatKind::Video) && ids.len() <= 1 {
        for (key, title) in [("browser_native_sd_url", "Standard (SD)"), ("browser_native_hd_url", "High quality (HD)")]
        {
            if let Some(u) = json_string(html, key).and_then(json_unquote).filter(|u| u.starts_with("http")) {
                options.push(DownloadOption {
                    id: format!("f{key}"),
                    title: title.into(),
                    info: "MP4".into(),
                    url: u,
                    ..Default::default()
                });
            }
        }
    }
    let first_video = options.iter().find(|o| o.kind == FormatKind::Video)?.clone();
    if !options.iter().any(|o| o.kind == FormatKind::Audio) {
        options.insert(0, sound_of(&first_video));
    }
    let title = meta(html, "og:title")
        .map(|t| without_counts(&t))
        .map(|t| clean_title(t.trim_end_matches(" | Facebook")))
        .filter(|t| !t.is_empty() && t != "Facebook")
        .unwrap_or("Facebook video".into());
    Some(ExtractedPage {
        title,
        thumbnail: meta(html, "og:image"),
        duration_sec: duration,
        options,
        headers: headers(&[("User-Agent", DESKTOP_UA), ("Referer", "https://www.facebook.com/")]),
    })
}

/// "350K views · 1.3K reactions | Caption" → "Caption".
pub(crate) fn without_counts(t: &str) -> String {
    re!(r"^(?:[\d.,]+[KMB]?\s+(?:views?|reactions?|comments?|shares?|plays?)\s*[·•]?\s*)+\|\s*")
        .replace(t, "")
        .into_owned()
}

/// Facebook encodes several bitrates at one size. Each is its own choice, named by the resolution it looks like: size ×
/// √(bitrate ÷ reference), on the usual ladder.
fn ladder(reps: &[Rep]) -> std::collections::BTreeMap<i32, &Rep> {
    let mut out = std::collections::BTreeMap::new();
    let usable: Vec<&Rep> = reps.iter().filter(|r| r.video && r.res > 0 && rank(&r.codec) < 9).collect();
    let mut sizes: Vec<i32> = usable.iter().map(|r| r.res).collect();
    sizes.sort();
    sizes.dedup();
    for res in sizes {
        let mut tiers: Vec<&Rep> = Vec::new();
        for r in usable.iter().filter(|r| r.res == res) {
            // One file per bitrate: the best codec of each.
            match tiers.iter_mut().find(|t| t.bandwidth / 20_000 == r.bandwidth / 20_000) {
                Some(t) if (rank(&r.codec), -r.bandwidth) < (rank(&t.codec), -t.bandwidth) => *t = r,
                Some(_) => {}
                None => tiers.push(r),
            }
        }
        tiers.sort_by_key(|t| t.bandwidth);
        let reference = tiers[if tiers.len() >= 3 { tiers.len() - 2 } else { tiers.len() - 1 }].bandwidth.max(1);
        for t in &tiers {
            let looks =
                if tiers.len() == 1 { res as f64 } else { res as f64 * (t.bandwidth as f64 / reference as f64).sqrt() };
            let rung = nearest_rung(looks);
            if out.get(&rung).is_none_or(|p: &&Rep| t.bandwidth > p.bandwidth) {
                out.insert(rung, *t);
            }
        }
    }
    out
}

fn nearest_rung(v: f64) -> i32 {
    const RUNGS: [i32; 12] = [144, 240, 360, 480, 540, 640, 720, 840, 960, 1080, 1440, 2160];
    RUNGS.into_iter().min_by(|a, b| (*a as f64 - v).abs().total_cmp(&(*b as f64 - v).abs())).unwrap_or(720)
}

fn ladder_title(res: i32) -> String {
    let n = match res {
        ..=360 => "Fast",
        ..=640 => "Standard",
        ..=960 => "High quality",
        ..=1100 => "Full HD",
        ..=1999 => "2K",
        _ => "4K",
    };
    format!("{n} ({res}p)")
}

/// A caption as a title: one line, without hashtags and the lines of dots people pad captions with.
pub fn clean_title(raw: &str) -> String {
    let one = raw.lines().filter(|l| !l.trim().chars().all(|c| ".·•_-–—…".contains(c))).collect::<Vec<_>>().join(" ");
    let t = re!(r"#[\p{L}\p{N}\p{M}_]+").replace_all(&one, " ");
    let t = re!(r"\s+").replace_all(&t, " ");
    let t = re!(r"(?:\s*\|)+\s*").replace_all(&t, " | ");
    t.trim_matches([' ', '|', '.', '·', '-', '_']).to_string()
}

/// Every "representations" list with the video_id that follows it.
fn quality_lists(html: &str) -> Vec<(&str, Option<&str>)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = html[from..].find("\"representations\":").map(|i| i + from) {
        let Some(open) = html[at..].find('[').map(|i| i + at) else { break };
        let Some(array) = balanced(html, open) else { break };
        let end = open + array.len();
        let id = re!(r#""video_id":"(\d+)""#)
            .captures(&html[end..])
            .and_then(|c| c.get(1))
            .filter(|m| m.start() < 2000)
            .map(|m| m.as_str());
        out.push((array, id));
        from = end;
    }
    out
}

/// The length nearest to a video's id, or the page's first one.
fn duration_ms(html: &str, id: Option<&str>) -> Option<f64> {
    let r = re!(r#""playable_duration_in_ms":(\d+)"#);
    let Some(id) = id else { return r.captures(html)?[1].parse().ok() };
    let lengths: Vec<(usize, f64)> =
        r.captures_iter(html).filter_map(|c| Some((c.get(0)?.start(), c[1].parse().ok()?))).collect();
    html.match_indices(&format!("\"{id}\"")).find_map(|(at, _)| {
        let near = lengths.iter().min_by_key(|l| l.0.abs_diff(at))?;
        (near.0.abs_diff(at) <= 1500).then_some(near.1)
    })
}

/// So other modules can offer the SD/HD files a page names.
pub fn ready_made(html: &str) -> Vec<Candidate> {
    [("browser_native_hd_url", "HD", 720), ("browser_native_sd_url", "SD", 360)]
        .into_iter()
        .filter_map(|(k, l, h)| Some(Candidate::labelled(json_unquote(json_string(html, k)?)?, l, h)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rep(id: &str, mime: &str, codec: &str, w: i32, h: i32, bw: i64) -> String {
        format!(
            r#"{{"representation_id":"{id}","mime_type":"{mime}","codecs":"{codec}","base_url":"https:\/\/video.fbcdn.net\/{id}.mp4?x=1","bandwidth":{bw},"height":{h},"width":{w}}}"#
        )
    }
    fn page() -> String {
        format!(
            r#"<html><head><meta property="og:title" content="350K views · 1.3K reactions | My clip | Facebook">
        <meta property="og:image" content="https://scontent.fbcdn.net/t.jpg"></head><body><script>
        {{"playable_duration_in_ms":10000,"browser_native_sd_url":"https:\/\/video.fbcdn.net\/sd.mp4",
         "all_video_dash_prefetch_representations":[{{"representations":[{},{},{},{},{}]}}]}}</script></body></html>"#,
            rep("a1", "audio/mp4", "mp4a.40.5", 0, 0, 64000),
            rep("v480", "video/mp4", "avc1.4d401e", 480, 854, 300000),
            rep("v720av1", "video/mp4", "av01.0.05M.08", 720, 1280, 900000),
            rep("v720", "video/mp4", "avc1.64001f", 720, 1280, 1200000),
            rep("v1080", "video/mp4", "av01.0.08M.08", 1080, 1920, 2000000)
        )
    }
    fn videos(p: &ExtractedPage) -> Vec<&DownloadOption> {
        p.options.iter().filter(|o| o.kind == FormatKind::Video).collect()
    }

    #[test]
    fn the_whole_ladder() {
        let p = parse(&page(), "https://www.facebook.com/x").unwrap();
        assert_eq!(p.title, "My clip");
        let v = videos(&p);
        // The two bitrates at 720 px are two choices (the lower one looks like 640p).
        assert_eq!(
            v.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(),
            ["Standard (480p)", "Standard (640p)", "High quality (720p)", "Full HD (1080p)"]
        );
        assert!(v[2].url.contains("v720.mp4") && v.iter().all(|o| o.audio_url.as_ref().unwrap().contains("a1.mp4")));
        assert_eq!(v[2].size_bytes, 1_500_000);
        assert_eq!(p.options.iter().filter(|o| o.kind == FormatKind::Audio).count(), 1);
    }

    #[test]
    fn ready_made_files_still_give_sound() {
        let html = r#"<meta property="og:title" content="Clip"/>{"browser_native_sd_url":"https:\/\/video.fbcdn.net\/sd.mp4","browser_native_hd_url":"https:\/\/video.fbcdn.net\/hd.mp4"}"#;
        let p = parse(html, "https://www.facebook.com/x").unwrap();
        let a: Vec<_> = p.options.iter().filter(|o| o.kind == FormatKind::Audio).collect();
        assert!(a.len() == 1 && a[0].extract_audio && a[0].url.ends_with("sd.mp4"));
        assert_eq!((videos(&p).len(), ready_made(html).len()), (2, 2));
    }

    #[test]
    fn a_profile_lists_reels_and_videos_once() {
        let html = r#"{"video":{"id":"1140155918659200","first_frame_thumbnail":"https:\/\/scontent.x.fbcdn.net\/a.jpg?a=1&amp;b=2"},"shareable_url":"https:\/\/www.facebook.com\/reel\/1140155918659200"},{"shareable_url":"https:\/\/www.facebook.com\/reel\/1140155918659200"},{"url":"https:\/\/www.facebook.com\/me.page\/videos\/2233445566"}"#;
        let e = profile_entries(html);
        assert_eq!(
            e.iter().map(|e| e.url.as_str()).collect::<Vec<_>>(),
            ["https://www.facebook.com/reel/1140155918659200", "https://www.facebook.com/watch/?v=2233445566"]
        );
        assert_eq!(e[0].thumbnail.as_deref(), Some("https://scontent.x.fbcdn.net/a.jpg?a=1&b=2"));
    }

    #[test]
    fn same_size_bitrates_are_named_by_how_they_look() {
        let five: Vec<String> = [392392, 513599, 735468, 1015002, 1513832]
            .iter()
            .map(|b| rep(&format!("v{b}"), "video/mp4", "av01.0.05M.08", 720, 1424, *b))
            .collect();
        let html = format!(
            r#"{{"playable_duration_in_ms":10000,"representations":[{},{},{},{}]}}"#,
            rep("a", "audio/mp4", "mp4a.40.5", 0, 0, 60180),
            five.join(","),
            rep("v1080", "video/mp4", "av01.0.08M.08", 1080, 2136, 2148724),
            rep("v1440", "video/mp4", "av01.0.08M.08", 1440, 2848, 2413872)
        );
        let p = parse(&html, "https://www.facebook.com/x").unwrap();
        assert_eq!(videos(&p).iter().map(|o| o.height).collect::<Vec<_>>(), [480, 540, 640, 720, 840, 1080, 1440]);
    }

    #[test]
    fn ids_of_reels_and_videos() {
        assert_eq!(
            video_id("https://m.facebook.com/reel/2634990543581315/?referral_source=x").as_deref(),
            Some("2634990543581315")
        );
        assert_eq!(video_id("https://www.facebook.com/somepage/videos/1234567890/").as_deref(), Some("1234567890"));
        assert_eq!(video_id("https://www.facebook.com/watch/?v=1234567890").as_deref(), Some("1234567890"));
        assert_eq!(
            (video_id("https://m.facebook.com/"), video_id("https://example.com/reel/2634990543581315/")),
            (None, None)
        );
        assert!(is_facebook("https://fb.watch/abc/") && !is_facebook("https://www.instagram.com/reel/x/"));
    }

    fn video(id: &str, seconds: i64) -> String {
        format!(
            r#"{{"id":"{id}","playable_duration_in_ms":{}}},{{"representations":[{},{}],"video_id":"{id}"}}"#,
            seconds * 1000,
            rep(&format!("a{id}"), "audio/mp4", "mp4a.40.5", 0, 0, 64000),
            rep(&format!("v{id}"), "video/mp4", "avc1.64001f", 720, 1280, 1200000)
        )
    }

    #[test]
    fn takes_the_video_the_address_names() {
        let html = format!(
            "<html><script>[{},{},{}]</script></html>",
            video("1111111111", 15),
            video("2222222222", 26),
            video("3333333333", 195)
        );
        let p = parse(&html, "https://m.facebook.com/reel/2222222222/?referral_source=feed").unwrap();
        assert!(
            videos(&p)[0].url.contains("v2222222222.mp4")
                && videos(&p)[0].audio_url.as_ref().unwrap().contains("a2222222222.mp4")
        );
        assert_eq!(p.duration_sec, Some(26.0));
        // A post with other people's videos under it, or a video that isn't on the page: nothing.
        assert!(parse(&html, "https://www.facebook.com/61590775260449/posts/122142044991359175/").is_none());
        assert!(parse(&html, "https://www.facebook.com/reel/9999999999/").is_none());
        let one = format!("<html><script>[{}]</script></html>", video("4444444444", 40));
        assert!(
            videos(&parse(&one, "https://www.facebook.com/somepage/posts/123/").unwrap())[0]
                .url
                .contains("v4444444444.mp4")
        );
    }

    #[test]
    fn captions_become_tidy_titles() {
        assert_eq!(
            clean_title("Pretty 🔥❤️\n\n#aneetpadda #ahaanpnadey #saiyaara#foryou #life | Aneet Padda Fanpage"),
            "Pretty 🔥❤️ | Aneet Padda Fanpage"
        );
        assert_eq!(
            clean_title("Wait for the end😂\n.\n.\n.\n.\n #fbreels #trending #fyp | Taz's Vibe"),
            "Wait for the end😂 | Taz's Vibe"
        );
        assert_eq!(clean_title("আমি ছাড়া এটা আর কেউ না😆😆 | Suhasinee Mithu"), "আমি ছাড়া এটা আর কেউ না😆😆 | Suhasinee Mithu");
    }
}
