//! The video a page is about, as the page itself declares it: quality lists of players, JSON-LD, Open Graph, HTML5
//! sources with a quality. Only declared sources count, so previews that play on listing pages are never picked up.
use crate::media::{Candidate, height_of, is_playlist_url, is_segment};
use qt_common::re;
use qt_net::{
    html::{absolute, balanced, decode_entities, json_string, meta, title, unescape},
    json::Jx,
};
use regex::Regex;
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageMedia {
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub duration_sec: Option<f64>,
    pub candidates: Vec<Candidate>,
    /// A photo post's pictures in order, and the music played over them.
    pub photos: Vec<String>,
    pub music: Option<String>,
}

struct Found<'a> {
    page: &'a str,
    list: Vec<Candidate>,
}

impl Found<'_> {
    fn add(&mut self, raw: &str, label: Option<&str>, remote_list: bool, hls: bool) {
        let u = absolute(unescape(raw).trim(), self.page);
        if !u.starts_with("http") || is_segment(&u) {
            return;
        }
        let new = Candidate {
            label: label.map(|l| if re!(r"^\d{3,4}$").is_match(l) { format!("{l}p") } else { l.to_string() }),
            height: label.map(height_of).unwrap_or(0),
            remote_list,
            hls: hls || is_playlist_url(&u),
            url: u,
        };
        match self.list.iter_mut().find(|c| c.url == new.url) {
            None => self.list.push(new),
            Some(old) if old.label.is_none() && new.label.is_some() => *old = new,
            Some(_) => {}
        }
    }
    fn opt(&mut self, raw: Option<&str>, label: Option<&str>) {
        if let Some(r) = raw {
            self.add(r, label, false, false);
        }
    }
}

pub fn parse(html: &str, page_url: &str) -> Option<PageMedia> {
    let mut out = Found { page: page_url, list: Vec::new() };
    // A TikTok page's own item, never the profile's or the feed's first video.
    let tiktok = tiktok_item(html);
    if let Some(t) = &tiktok
        && t.images.is_empty()
    {
        out.opt(t.play.as_deref(), Some("HD"));
    }

    // Player configs: "mediaDefinitions":[{"format":"mp4","videoUrl":"…","quality":"720"}, …]
    for m in re!(r#""mediaDefinitions"\s*:\s*\["#).find_iter(html) {
        let Some(list) = balanced(html, m.end() - 1).and_then(|a| serde_json::from_str::<Vec<Value>>(a).ok()) else {
            continue;
        };
        for o in list {
            let Some(url) = o.text("videoUrl") else { continue };
            let is_list = o.at("quality").is_array()
                || url.contains("get_media")
                || o.flag("remote")
                || o.text("remote").as_deref() == Some("true");
            let hls = o.text("format").is_some_and(|f| f.eq_ignore_ascii_case("hls"));
            out.add(&url, o.text("quality").as_deref(), is_list, hls);
        }
    }
    for c in re!(r#"setVideoUrl(Low|High)\(\s*['"]([^'"]+)['"]"#).captures_iter(html) {
        out.add(&c[2], Some(if &c[1] == "High" { "HD" } else { "SD" }), false, false);
    }
    for c in re!(r#"setVideoHLS\(\s*['"]([^'"]+)['"]"#).captures_iter(html) {
        out.add(&c[1], None, false, true);
    }
    for (u, l) in this_pages_group(source_objects(html), page_url) {
        let label = l.map(|l| {
            let l = l.to_uppercase();
            let l = if l == "UHD" { "4K".into() } else { l };
            let n = l.trim_end_matches('P');
            if n.chars().all(|c| c.is_ascii_digit()) { format!("{n}p") } else { l }
        });
        out.add(&u, label.as_deref(), false, false);
    }
    for tag in re!(r"(?i)<source[^>]+>").find_iter(html).map(|m| m.as_str()) {
        let label = re!(r#"(?i)(?:size|res|label|data-quality|data-res|title)=["']([^"']+)["']"#).captures(tag);
        let src = re!(r#"(?i)src=["']([^"']+)["']"#).captures(tag);
        if let (Some(l), Some(s)) = (label, src)
            && height_of(&l[1]) > 0
        {
            out.add(&s[1], Some(&l[1]), false, false);
        }
    }

    let (mut ld_title, mut ld_thumb, mut ld_duration) = (None, None, None);
    for c in re!(r"(?is)<script[^>]+application/ld\+json[^>]*>(.*?)</script>").captures_iter(html) {
        let Ok(root) = serde_json::from_str::<Value>(c[1].trim()) else { continue };
        let mut videos = Vec::new();
        video_objects(&root, &mut videos, 0);
        for v in videos {
            ld_title = ld_title.or_else(|| v.text("name"));
            ld_thumb = ld_thumb.or_else(|| v.text("thumbnailUrl").or_else(|| v.text("thumbnailUrl/0")));
            ld_duration = ld_duration.or_else(|| v.text("duration").and_then(|d| iso_duration(&d)));
            out.opt(v.text("contentUrl").as_deref(), None);
        }
    }
    for p in ["og:video:secure_url", "og:video:url", "og:video", "twitter:player:stream"] {
        if let Some(u) = meta(html, p).filter(|u| re!(r"\.(mp4|m3u8|webm|mov)(\?|$)").is_match(u)) {
            out.add(&u, None, false, false);
        }
    }
    for (key, label) in [
        ("browser_native_hd_url", Some("HD")),
        ("playable_url_quality_hd", Some("HD")),
        ("browser_native_sd_url", Some("SD")),
        ("playable_url", Some("SD")),
        ("playAddr", Some("HD")),
        ("video_url", None),
    ] {
        out.opt(json_string(html, key), label);
    }
    for c in re!(r#""(?:hls|hlsUrl|hls_url|manifestUrl)"\s*:\s*"([^"]+\.m3u8[^"]*)""#).captures_iter(html) {
        out.add(&c[1], None, false, true);
    }

    let photos = tiktok.as_ref().map(|t| t.images.clone()).unwrap_or_default();
    if out.list.is_empty() && photos.is_empty() {
        return None;
    }
    let number = |s: Option<String>| s.and_then(|s| s.trim().parse::<f64>().ok());
    let duration = tiktok
        .as_ref()
        .and_then(|t| t.duration_sec)
        .or(ld_duration)
        .or_else(|| number(meta(html, "video:duration")))
        .or_else(|| number(meta(html, "og:video:duration")))
        .or_else(|| re!(r#""video_duration"\s*:\s*"?(\d{1,6})(?:\.\d+)?"?"#).captures(html)?[1].parse().ok())
        .filter(|d| *d > 0.0);
    Some(PageMedia {
        title: tiktok
            .as_ref()
            .map(|t| t.title.clone())
            .or_else(|| meta(html, "og:title"))
            .or(ld_title)
            .or_else(|| title(html))
            .map(|t| decode_entities(&t)),
        thumbnail: tiktok
            .as_ref()
            .and_then(|t| t.cover.clone())
            .or_else(|| meta(html, "og:image").or(ld_thumb).map(|t| unescape(&t))),
        duration_sec: duration,
        candidates: if photos.is_empty() { out.list } else { Vec::new() },
        photos,
        music: tiktok.and_then(|t| t.music),
    })
}

/// Player source objects: {file|src|link|url: "…mp4", label|quality|height: …}.
fn source_objects(html: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    let src = re!(
        r#"["']?(?:file|src|link|url|videoUrl|contentUrl)["']?\s*:\s*["']([^"']+?\.(?:mp4|m3u8|webm|mov)(?:\?[^"']*)?)["']"#
    );
    let mut last_end = 0;
    for c in src.captures_iter(html) {
        let (Some(all), Some(link)) = (c.get(0), c.get(1)) else { continue };
        if all.start() < last_end {
            continue;
        }
        // The innermost {…} around it, and not a huge one.
        let near = |from: usize| (0..=from).rev().take(700).find(|i| matches!(html.as_bytes()[*i], b'{' | b'}'));
        let open = all.start().checked_sub(1).and_then(near).filter(|i| html.as_bytes()[*i] == b'{');
        let close =
            html.as_bytes()[all.end()..].iter().take(700).position(|b| matches!(b, b'{' | b'}')).map(|i| i + all.end());
        let (Some(open), Some(close)) = (open, close.filter(|i| html.as_bytes()[*i] == b'}')) else { continue };
        last_end = close;
        let obj = &html[open..=close];
        let label = re!(r#"["']?height["']?\s*:\s*["']?(\d{3,4})"#)
            .captures(obj)
            .or_else(|| {
                re!(r#"["']?(?:label|res|size|quality)["']?\s*:\s*["']?(\d{3,4}p?|HD|SD|4K|hd|sd|uhd)"#).captures(obj)
            })
            .map(|c| c[1].to_string());
        // Without a quality this is just as likely a preview clip.
        if label.is_some() || obj.contains("m3u8") {
            out.push((unescape(link.as_str()), label));
        }
    }
    out
}

/// Listing pages hold the files of many videos: keep the folder whose id is in the page's address, or the only one.
fn this_pages_group(items: Vec<(String, Option<String>)>, page_url: &str) -> Vec<(String, Option<String>)> {
    fn folder(u: &str) -> &str {
        let p = u.split('?').next().unwrap_or(u);
        p.rsplit_once('/').map_or(p, |x| x.0)
    }
    let Some(first) = items.first().map(|i| folder(&i.0).to_string()) else { return items };
    if items.iter().all(|i| folder(&i.0) == first) {
        return items;
    }
    let after_host = page_url.split_once("://").and_then(|x| x.1.split_once('/')).map_or("", |x| x.1);
    let ids: Vec<&str> = re!(r"[A-Za-z0-9]{5,}")
        .find_iter(after_host)
        .map(|m| m.as_str())
        .filter(|i| i.chars().any(|c| c.is_ascii_digit()))
        .collect();
    let Some(ours) = items.iter().map(|i| folder(&i.0)).find(|d| ids.iter().any(|i| d.contains(i))).map(str::to_string)
    else {
        return Vec::new();
    };
    items.into_iter().filter(|i| folder(&i.0) == ours).collect()
}

fn video_objects<'a>(e: &'a Value, out: &mut Vec<&'a Value>, depth: usize) {
    if depth > 8 {
        return;
    }
    match e {
        Value::Array(a) => a.iter().for_each(|v| video_objects(v, out, depth + 1)),
        Value::Object(o) => {
            let is = |v: &Value| v.as_str() == Some("VideoObject");
            if o.get("@type").is_some_and(|t| is(t) || t.as_array().is_some_and(|a| a.iter().any(is))) {
                out.push(e);
            }
            for k in ["@graph", "video"] {
                if let Some(v) = o.get(k) {
                    video_objects(v, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

/// "PT1H2M3S" → seconds.
fn iso_duration(v: &str) -> Option<f64> {
    let Some(c) = re!(r"^P(?:(\d+)D)?T?(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?$").captures(v.trim()) else {
        return v.trim().parse().ok();
    };
    let n = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<f64>().ok()).unwrap_or(0.0);
    Some(n(1) * 86400.0 + n(2) * 3600.0 + n(3) * 60.0 + n(4))
}

struct TikTok {
    title: String,
    cover: Option<String>,
    duration_sec: Option<f64>,
    play: Option<String>,
    images: Vec<String>,
    music: Option<String>,
}

/// TikTok's page of a removed or private video still loads, with a status instead of the video. Other statuses are
/// passing refusals, worth another try.
pub fn tiktok_gone(html: &str) -> bool {
    let c = re!(r#""(?:webapp\.video-detail|videoDetail)":\{"statusCode":(\d+)"#).captures(html);
    c.is_some_and(|c| matches!(&c[1], "10204" | "10216" | "10222"))
}

fn tiktok_item(html: &str) -> Option<TikTok> {
    let at = html.find("\"itemStruct\":")?;
    let open = at + html[at..].find('{')?;
    let item: Value = serde_json::from_str(balanced(html, open)?).ok()?;
    let v = item.at("video");
    let kind = if item.at("imagePost").is_object() { "photo" } else { "video" };
    let desc = item.text("desc").map(|d| d.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|d| !d.is_empty());
    Some(TikTok {
        title: desc
            .or_else(|| item.text("author/uniqueId").map(|a| format!("TikTok {kind} by @{a}")))
            .unwrap_or_else(|| format!("TikTok {kind} {}", item.text("id").unwrap_or_default()).trim().to_string()),
        cover: v.text("cover").or_else(|| v.text("originCover")),
        duration_sec: v.num("duration").filter(|d| *d > 0.0),
        play: v.text("playAddr").or_else(|| v.text("downloadAddr")),
        images: item.list("imagePost/images").iter().filter_map(|i| i.text("imageURL/urlList/0")).collect(),
        music: item.text("music/playUrl"),
    })
}

/// Every match of a pattern's first group.
pub(crate) fn all<'a>(re: &'a Regex, html: &'a str) -> impl Iterator<Item = &'a str> {
    re.captures_iter(html).filter_map(|c| c.get(1)).map(|m| m.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_list_of_a_player() {
        let html = r#"<html><head><meta property="og:title" content="Clip"><meta property="video:duration" content="615"></head><script>
            var flashvars_1 = {"video_duration":615,"mediaDefinitions":[
              {"defaultQuality":false,"format":"hls","videoUrl":"https:\/\/cdn.example\/v\/720P_4000K.mp4\/master.m3u8?t=1","quality":"720"},
              {"defaultQuality":true,"format":"hls","videoUrl":"https:\/\/cdn.example\/v\/480P_2000K.mp4\/master.m3u8?t=1","quality":"480"},
              {"defaultQuality":false,"format":"mp4","videoUrl":"https:\/\/www.example\/video\/get_media?s=abc&v=1","quality":[],"remote":true}
            ],"isVR":0};</script></html>"#;
        let p = parse(html, "https://www.example/view?v=1").unwrap();
        assert_eq!((p.title.as_deref(), p.duration_sec), (Some("Clip"), Some(615.0)));
        assert_eq!(p.candidates.len(), 3);
        assert_eq!((p.candidates[0].label.as_deref(), p.candidates[0].height), (Some("720p"), 720));
        assert!(p.candidates[0].hls && p.candidates[2].remote_list);
    }

    #[test]
    fn html5_player_setup() {
        let html = "html5player.setVideoUrlLow('https://cdn.x/low.mp4?e=1');\n html5player.setVideoUrlHigh('https://cdn.x/high.mp4?e=1');\n html5player.setVideoHLS('https://cdn.x/hls.m3u8');";
        let p = parse(html, "https://site.x/video1/").unwrap();
        assert_eq!(p.candidates.iter().map(|c| c.label.as_deref()).collect::<Vec<_>>(), [Some("SD"), Some("HD"), None]);
        assert_eq!(p.candidates[1].height, 720);
    }

    #[test]
    fn json_ld_and_player_sources() {
        let html = r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"VideoObject","name":"My video",
            "duration":"PT1H2M3S","thumbnailUrl":["https://i.x/t.jpg"],"contentUrl":"https://cdn.x/full.mp4"}</script>
            <script>player.setup({sources:[{file:"https://cdn.x/1080.mp4",label:"1080p"},{file:"https://cdn.x/360.mp4",label:"360p"}]})</script>"#;
        let p = parse(html, "https://x/v/1").unwrap();
        assert_eq!((p.duration_sec, p.thumbnail.as_deref()), (Some(3723.0), Some("https://i.x/t.jpg")));
        assert!(p.candidates.iter().any(|c| c.url == "https://cdn.x/full.mp4"));
        assert_eq!(p.candidates.iter().find(|c| c.url.ends_with("1080.mp4")).unwrap().height, 1080);
    }

    #[test]
    fn previews_on_listing_pages_are_ignored() {
        let html = r#"<div class="thumb"><video muted loop autoplay src="https://cdn.x/preview1.mp4"></video></div>
            <div class="thumb"><video muted loop><source src="https://cdn.x/preview2.webm" type="video/webm"></video></div>
            <a data-mediabook="https://cdn.x/preview3.mp4">"#;
        assert_eq!(parse(html, "https://x/"), None);
    }

    #[test]
    fn source_lists_keep_only_this_pages_video() {
        let files = |id: i32| {
            format!(
                r#"{{"id":{id},"video_files":[{{"quality":"hd","link":"https://videos.x/video-files/{id}/{id}-hd_1920_1080_30fps.mp4","width":1920,"height":1080}},{{"quality":"sd","link":"https://videos.x/video-files/{id}/{id}-sd_640_360_25fps.mp4","width":640,"height":360}}]}}"#
            )
        };
        let p = parse(&(files(1093662) + &files(555555)), "https://x.com/video/waves-on-the-shore-1093662/").unwrap();
        assert_eq!(p.candidates.iter().map(|c| c.height).collect::<Vec<_>>(), [1080, 360]);
        assert!(p.candidates.iter().all(|c| c.url.contains("1093662")));
        assert_eq!(parse(&(files(1) + &files(2) + &files(3)), "https://x.com/search/videos/ocean/"), None);
    }

    fn tiktok(desc: &str) -> String {
        format!(
            r#"<html><head><title>TikTok - Make Your Day</title></head><body><script id="__UNIVERSAL_DATA_FOR_REHYDRATION__">
        {{"__DEFAULT_SCOPE__":{{"webapp.video-detail":{{"itemInfo":{{"itemStruct":{{"id":"6718335390845095173","desc":"{desc}",
        "author":{{"uniqueId":"scout2015"}},"video":{{"duration":10,"cover":"https://p16.tiktokcdn.com/c.jpg",
        "playAddr":"https://v16-webapp-prime.tiktok.com/video/tos/maliva/abcdefghijklmnopqrst/?a=1"}}}}}}}},
        "webapp.related":{{"itemList":[{{"desc":"another video","video":{{"playAddr":"https://v16/other"}}}}]}}}}}}</script></body></html>"#
        )
    }

    #[test]
    fn a_tiktok_pages_own_video() {
        let p = parse(
            &tiktok("Scramble up ur name #foryoupage"),
            "https://www.tiktok.com/@scout2015/video/6718335390845095173",
        )
        .unwrap();
        assert_eq!(p.title.as_deref(), Some("Scramble up ur name #foryoupage"));
        assert_eq!((p.thumbnail.as_deref(), p.duration_sec), (Some("https://p16.tiktokcdn.com/c.jpg"), Some(10.0)));
        assert_eq!(
            p.candidates[0].url,
            "https://v16-webapp-prime.tiktok.com/video/tos/maliva/abcdefghijklmnopqrst/?a=1"
        );
        let p = parse(&tiktok(""), "https://www.tiktok.com/@scout2015/video/1").unwrap();
        assert_eq!(p.title.as_deref(), Some("TikTok video by @scout2015"));
    }

    #[test]
    fn a_tiktok_photo_post() {
        let html = r#"{"itemStruct":{"id":"1","desc":"Pics","imagePost":{"images":[{"imageURL":{"urlList":["https://i/1.jpg","https://j/1.jpg"]}},{"imageURL":{"urlList":["https://i/2.jpg"]}}]},"music":{"playUrl":"https://m/1.mp3"},"video":{"playAddr":""}}}"#;
        let p = parse(html, "https://www.tiktok.com/@a/photo/1").unwrap();
        assert_eq!((p.photos.len(), p.music.as_deref(), p.candidates.len()), (2, Some("https://m/1.mp3"), 0));
    }

    #[test]
    fn a_removed_tiktok_is_recognised() {
        assert!(tiktok_gone(r#"{"webapp.video-detail":{"statusCode":10204,"statusMsg":"item doesn't exist"}}"#));
        assert!(tiktok_gone(
            r#"<script id="api-data" type="application/json">{"videoDetail":{"statusCode":10204,"statusMessage":""}}</script>"#
        ));
        for ok in [
            r#"{"webapp.video-detail":{"statusCode":0,"itemInfo":{}}}"#,
            "<html>no data</html>",
            r#"{"videoDetail":{"statusCode":10000}}"#,
        ] {
            assert!(!tiktok_gone(ok));
        }
    }
}
