//! Finds the media of an ordinary web page, and of X and Reddit through their public embeds.
use crate::media::{Candidate, is_playlist_url, is_site_asset, mime_for};
use crate::page;
use qt_common::{re, urls};
use qt_net::{DESKTOP_UA, Headers, Http, MOBILE_UA, headers, html::*, json::Jx};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FoundPage {
    pub title: String,
    pub thumbnail: Option<String>,
    pub headers: Headers,
    pub duration_sec: Option<f64>,
    pub candidates: Vec<Candidate>,
    pub photos: Vec<String>,
    pub music: Option<String>,
    /// The site says the post was removed or is private.
    pub gone: bool,
}

/// `session`: the user's own cookies for this site. They are sent with the page only, never with what it links to.
pub async fn find(http: &Http, url: &str, session: Option<&str>) -> Option<FoundPage> {
    let path = url.split('?').next().unwrap_or(url);
    if re!(r"(?i)\.(mp4|m4a|mp3|webm|mkv|mov|3gp|ogg|wav|jpg|jpeg|png|gif|webp|m3u8)$").is_match(path) {
        let mime = mime_for(url);
        let direct = Candidate { url: url.into(), hls: is_playlist_url(url), ..Default::default() };
        let name = path.rsplit('/').next().unwrap_or("video").to_string();
        return Some(FoundPage {
            title: name,
            photos: if mime.starts_with("image") { vec![url.into()] } else { vec![] },
            candidates: if mime.starts_with("image") { vec![] } else { vec![direct] },
            ..Default::default()
        });
    }
    if let Some(p) = twitter(http, url).await {
        return Some(p);
    }
    if let Some(p) = reddit(http, url).await {
        return Some(p);
    }
    let read = async |ua: &str| {
        let mut h = headers(&[("User-Agent", ua)]);
        h.extend(session.map(|c| ("Cookie".to_string(), c.to_string())));
        http.page(url, &h)
            .await
            .ok()
            .map(|p| with_session(parse(&p.body, &p.url), ua, p.cookies.filter(|_| session.is_none())))
    };
    // Some sites refuse the mobile browser, others show media only to the desktop one.
    let mobile = read(MOBILE_UA).await;
    if let Some(m) = &mobile
        && (!m.candidates.is_empty() || !m.photos.is_empty() || m.gone)
    {
        return mobile;
    }
    match read(DESKTOP_UA).await {
        Some(d) if !d.candidates.is_empty() || !d.photos.is_empty() || d.gone => Some(d),
        d => mobile.or(d),
    }
}

/// Media addresses are often served only to the same "browser": downloads get the page's cookies and agent.
fn with_session(mut p: FoundPage, ua: &str, cookies: Option<String>) -> FoundPage {
    p.headers.push(("User-Agent".into(), ua.into()));
    if let Some(c) = cookies {
        p.headers.push(("Cookie".into(), c));
    }
    p
}

pub fn parse(html: &str, page_url: &str) -> FoundPage {
    let referer = headers(&[("Referer", page_url)]);
    if page::tiktok_gone(html) {
        return FoundPage { title: "TikTok video".into(), gone: true, ..Default::default() };
    }
    if let Some(m) = page::parse(html, page_url) {
        let real: Vec<Candidate> = m.candidates.into_iter().filter(|c| !is_site_asset(&c.url)).collect();
        if !m.photos.is_empty() || !real.is_empty() {
            return FoundPage {
                title: m.title.unwrap_or_else(|| if m.photos.is_empty() { "video" } else { "Photos" }.into()),
                thumbnail: m.thumbnail,
                headers: referer,
                duration_sec: m.duration_sec,
                candidates: real,
                photos: m.photos,
                music: m.music,
                gone: false,
            };
        }
    }
    let mut out: Vec<Candidate> = Vec::new();
    let mut add = |raw: &str, label: Option<&str>, height: i32| {
        let u = unescape(raw);
        if u.starts_with("http") && !is_site_asset(&u) && !out.iter().any(|c| c.url == u) {
            out.push(Candidate {
                hls: is_playlist_url(&u),
                url: u,
                label: label.map(Into::into),
                height,
                remote_list: false,
            });
        }
    };
    for u in page::all(re!(r#""(?:hd_src|hd_src_no_ratelimit)"\s*:\s*"([^"]+)""#), html) {
        add(u, Some("HD"), 720);
    }
    for u in page::all(re!(r#""(?:sd_src|sd_src_no_ratelimit)"\s*:\s*"([^"]+)""#), html) {
        add(u, Some("SD"), 360);
    }
    for (key, label) in [("downloadAddr", Some("Watermark")), ("video_url", None), ("contentUrl", None)] {
        if let Some(u) = json_string(html, key) {
            add(u, label, 0);
        }
    }
    for p in ["og:video:secure_url", "og:video:url", "og:video", "twitter:player:stream"] {
        if let Some(u) = meta(html, p) {
            add(&u, None, 0);
        }
    }
    for u in page::all(re!(r#"(?i)<(?:video|source)[^>]+src=["']([^"']+)["']"#), html) {
        add(&absolute(u, page_url), None, 0);
    }
    for u in re!(r#"https?:\\?/\\?/[^"'\s<>]+?\.m3u8(?:\?[^"'\s<>]*)?"#).find_iter(html).take(10) {
        add(u.as_str(), None, 0);
    }
    if out.is_empty() {
        // Last resort: plain links to files. Previews are dropped later by their size.
        let mut add = |u: String| {
            if !is_site_asset(&u) && !out.iter().any(|c| c.url == u) {
                out.push(Candidate { url: u, ..Default::default() });
            }
        };
        for u in re!(r#"https?:\\?/\\?/[^"'\s<>]+?\.(?:mp4|m4a|mp3|webm)(?:\?[^"'\s<>]*)?"#).find_iter(html).take(12) {
            add(unescape(u.as_str()));
        }
    }
    FoundPage {
        title: meta(html, "og:title").or_else(|| title(html)).unwrap_or("video".into()),
        thumbnail: meta(html, "og:image").or_else(|| meta(html, "twitter:image")).map(|t| unescape(&t)),
        headers: referer,
        candidates: out,
        ..Default::default()
    }
}

/// X: the public endpoint behind embedded posts.
async fn twitter(http: &Http, url: &str) -> Option<FoundPage> {
    let id = re!(r"(?:twitter\.com|x\.com)/[^/]+/status/(\d+)").captures(url)?[1].to_string();
    let api = format!("https://cdn.syndication.twimg.com/tweet-result?id={id}&lang=en&token={}", twitter_token(&id));
    parse_tweet(&http.get_json(&api, &headers(&[("User-Agent", DESKTOP_UA)])).await.ok()?, &id)
}

fn parse_tweet(o: &Value, id: &str) -> Option<FoundPage> {
    // The links X adds to the text would end up in the file name.
    let text = o.text("text").unwrap_or_default();
    let text = decode_entities(re!(r"\s*https?://t\.co/\S+").replace_all(&text, "").trim());
    let details = o.list("mediaDetails");
    let mut p = FoundPage {
        title: if text.is_empty() { format!("X post {id}") } else { text.chars().take(80).collect() },
        thumbnail: details.iter().find_map(|m| m.text("media_url_https")),
        duration_sec: details
            .iter()
            .find_map(|m| m.num("video_info/duration_millis"))
            .filter(|d| *d > 0.0)
            .map(|d| d / 1000.0),
        headers: headers(&[("User-Agent", DESKTOP_UA)]),
        ..Default::default()
    };
    for v in details.iter().flat_map(|m| m.list("video_info/variants")) {
        if v.text("content_type").as_deref() != Some("video/mp4") {
            continue;
        }
        let Some(url) = v.text("url") else { continue };
        // Vertical posts are named by their short side.
        let h = re!(r"/(\d+)x(\d+)/")
            .captures(&url)
            .and_then(|c| Some(c[1].parse::<i32>().ok()?.min(c[2].parse().ok()?)))
            .unwrap_or(0);
        p.candidates.push(Candidate { url, label: (h > 0).then(|| format!("{h}p")), height: h, ..Default::default() });
    }
    p.candidates.sort_by_key(|c| -c.height);
    if p.candidates.is_empty() {
        p.photos = details
            .iter()
            .filter(|m| m.text("type").as_deref() == Some("photo"))
            .filter_map(|m| m.text("media_url_https"))
            .map(|u| format!("{u}?name=orig"))
            .collect();
    }
    (!p.candidates.is_empty() || !p.photos.is_empty()).then_some(p)
}

/// The widget's own token: ((id / 1e15) × π) in base 36, without zeros and the point.
fn twitter_token(id: &str) -> String {
    let v = id.parse::<f64>().unwrap_or(0.0) / 1e15 * std::f64::consts::PI;
    let digit = |d: u64| char::from_digit(d as u32, 36).unwrap_or('0');
    let (mut whole, mut frac, mut out) = (v as u64, v.fract(), String::new());
    while whole > 0 {
        out.insert(0, digit(whole % 36));
        whole /= 36;
    }
    for _ in 0..12 {
        frac *= 36.0;
        out.push(digit(frac as u64));
        frac = frac.fract();
    }
    out.replace('0', "")
}

/// Reddit answers apps with a browser check, but its embed page names the post's video, whose playlist is public.
async fn reddit(http: &Http, url: &str) -> Option<FoundPage> {
    let host = urls::host(url)?;
    if !(host == "redd.it" || urls::on_domain(&host, "reddit.com") || host == "v.redd.it") {
        return None;
    }
    if host == "v.redd.it" {
        return Some(reddit_video(url.trim_end_matches('/').rsplit('/').next()?, "Reddit video".into()));
    }
    let post = re!(r"reddit\.com/r/([A-Za-z0-9_]+)/comments/([a-z0-9]+)");
    // Share links redirect to the post.
    let at = if post.is_match(url) { url.to_string() } else { http.final_url(url, MOBILE_UA).await.ok()? };
    let c = post.captures(&at)?;
    let embed = format!("https://embed.reddit.com/r/{}/comments/{}/", &c[1], &c[2]);
    let html = http.page(&embed, &headers(&[("User-Agent", MOBILE_UA)])).await.ok()?.body;
    let title = re!(r#""title"\s*:\s*"((?:[^"\\]|\\.){1,300})""#)
        .captures(&html)
        .and_then(|c| json_unquote(&c[1]))
        .unwrap_or("Reddit video".into());
    let id = re!(r"v\.redd\.it/([a-z0-9]+)").captures(&html)?[1].to_string();
    Some(reddit_video(&id, title))
}

fn reddit_video(id: &str, title: String) -> FoundPage {
    FoundPage {
        title,
        headers: headers(&[("User-Agent", MOBILE_UA)]),
        candidates: vec![Candidate::hls(format!("https://v.redd.it/{id}/HLSPlaylist.m3u8"))],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn first(p: &FoundPage) -> &str {
        &p.candidates[0].url
    }

    #[test]
    fn open_graph_video() {
        let html = r#"<html><head><title>x</title>
            <meta property="og:title" content="My &amp; clip">
            <meta property="og:image" content="https://cdn.example.com/t.jpg">
            <meta property="og:video:secure_url" content="https://cdn.example.com/v.mp4?sig=1"></head></html>"#;
        let p = parse(html, "https://example.com/p");
        assert_eq!((p.title.as_str(), p.thumbnail.as_deref()), ("My & clip", Some("https://cdn.example.com/t.jpg")));
        assert_eq!((p.candidates.len(), first(&p)), (1, "https://cdn.example.com/v.mp4?sig=1"));
    }

    #[test]
    fn interface_sounds_are_not_the_video() {
        let html = r#"<html><head><title>Threads</title></head><body>
            <script>{"url":"https:\/\/static.cdninstagram.com\/rsrc.php\/y_\/r\/i8Ek3A1myhR.mp4"}</script>
            <video src="https://static.xx.fbcdn.net/rsrc.php/v3/abc.mp4"></video></body></html>"#;
        assert!(parse(html, "https://www.threads.com/share/x/").candidates.is_empty());
    }

    #[test]
    fn inline_json_players() {
        let html = r#"{"browser_native_hd_url":"https:\/\/video.fbcdn.net\/hd.mp4?a=1&b=2","browser_native_sd_url":"https:\/\/video.fbcdn.net\/sd.mp4"}"#;
        let p = parse(html, "https://www.facebook.com/watch/?v=1");
        assert_eq!((first(&p), p.candidates[0].height), ("https://video.fbcdn.net/hd.mp4?a=1&b=2", 720));
        assert!(p.candidates.iter().any(|c| c.url == "https://video.fbcdn.net/sd.mp4"));
    }

    #[test]
    fn a_post_on_x() {
        let v = json!({"text": "Look https://t.co/abc", "mediaDetails": [{"media_url_https": "https://t/1.jpg", "video_info": {"duration_millis": 9500, "variants": [
            {"content_type": "application/x-mpegURL", "url": "https://v/a.m3u8"}, {"content_type": "video/mp4", "url": "https://v/vid/320x568/a.mp4"},
            {"content_type": "video/mp4", "url": "https://v/vid/720x1280/b.mp4"}]}}]});
        let p = parse_tweet(&v, "1").unwrap();
        assert_eq!((p.title.as_str(), p.duration_sec), ("Look", Some(9.5)));
        assert_eq!(p.candidates.iter().map(|c| c.height).collect::<Vec<_>>(), [720, 320]);
        let v = json!({"text": "", "mediaDetails": [{"type": "photo", "media_url_https": "https://t/1.jpg"}]});
        assert_eq!(parse_tweet(&v, "1").unwrap().photos, ["https://t/1.jpg?name=orig"]);
    }

    #[test]
    fn the_widgets_token() {
        let t = twitter_token("1629307668568633344");
        assert!(t.len() > 8 && !t.contains('0') && !t.contains('.'));
    }
}
