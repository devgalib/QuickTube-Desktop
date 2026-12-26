//! What a link is, and safe file names.
use crate::re;
use std::collections::HashSet;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    YouTube,
    Instagram,
    Facebook,
    TikTok,
    Twitter,
    WhatsApp,
    SoundCloud,
    Dailymotion,
    Vimeo,
    Bilibili,
    Other,
}

impl Platform {
    pub const ALL: [Self; 11] = [
        Self::YouTube,
        Self::Instagram,
        Self::Facebook,
        Self::TikTok,
        Self::Twitter,
        Self::WhatsApp,
        Self::SoundCloud,
        Self::Dailymotion,
        Self::Vimeo,
        Self::Bilibili,
        Self::Other,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Instagram => "Instagram",
            Self::Facebook => "Facebook",
            Self::TikTok => "TikTok",
            Self::Twitter => "Twitter/X",
            Self::WhatsApp => "WhatsApp Status",
            Self::SoundCloud => "SoundCloud",
            Self::Dailymotion => "Dailymotion",
            Self::Vimeo => "Vimeo",
            Self::Bilibili => "Bilibili",
            Self::Other => "Web",
        }
    }
}

const TRAILING: &[char] = &['.', ',', ')'];

/// The first link in a text.
pub fn extract_url(text: &str) -> Option<String> {
    re!(r#"(?i)https?://[^\s<>"']+"#).find(text).map(|m| m.as_str().trim_end_matches(TRAILING).to_string())
}

/// Every link in `text` (a pasted list or a .txt file), in order and each once: full addresses anywhere in a line, plus
/// bare "youtu.be/…" lines. Links differing only by "www."/"m." or a trailing slash are the same.
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut found: Vec<String> =
            re!(r#"(?i)https?://[^\s<>"']+"#).find_iter(line).map(|m| m.as_str().to_string()).collect();
        if found.is_empty() {
            found = line
                .split_whitespace()
                .filter(|w| w.contains('.') && w.contains('/') && looks_like_url(w))
                .map(normalize)
                .collect();
        }
        for raw in found {
            let u = raw.trim_end_matches(['.', ',', ')', ';', ']', '"', '\'']);
            let key = youtube_video_id(u).map(|id| format!("yt:{id}")).unwrap_or_else(|| {
                re!(r"^https?://(www\.|m\.)?").replace(&u.to_lowercase(), "").trim_end_matches('/').to_string()
            });
            if key.len() > 3 && seen.insert(key) {
                out.push(u.to_string());
            }
        }
    }
    out
}

fn extension(url: &str) -> String {
    let path = path_only(url);
    path.rsplit('/').next().and_then(|n| n.rsplit_once('.')).map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

fn path_only(url: &str) -> &str {
    url.split(['#', '?']).next().unwrap_or(url)
}

/// A direct link to a video, song or picture file.
pub fn is_media_file(url: &str) -> bool {
    const EXT: [&str; 20] = [
        "mp4", "m4v", "webm", "mkv", "mov", "m3u8", "mpd", "mp3", "m4a", "aac", "ogg", "opus", "flac", "wav", "jpg",
        "jpeg", "png", "webp", "gif", "3gp",
    ];
    EXT.contains(&extension(url).as_str())
}

pub fn has_scheme(t: &str) -> bool {
    let t = t.as_bytes();
    let starts = |p: &str| t.len() >= p.len() && t[..p.len()].eq_ignore_ascii_case(p.as_bytes());
    starts("http://") || starts("https://")
}

pub fn looks_like_url(text: &str) -> bool {
    let t = text.trim();
    !t.contains(' ') && (has_scheme(t) || re!(r"^[\w-]+(\.[\w-]+)+(/.*)?$").is_match(t))
}

pub fn normalize(text: &str) -> String {
    let t = text.trim();
    if has_scheme(t) { t.to_string() } else { format!("https://{t}") }
}

/// Only http(s) links are ever opened or handed to a tool.
pub fn is_web_link(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// A media file's address without its query, when its name says which video it is; `None` for shared names.
pub fn media_file_key(url: &str) -> Option<String> {
    let path = path_only(url);
    let trimmed = path.trim_end_matches('/');
    // TikTok's CDN names each video by a long id folder without an extension.
    if path.contains("/video/tos/") && trimmed.rsplit('/').next().is_some_and(|n| n.len() >= 16) {
        return Some(trimmed.to_string());
    }
    let name = path.rsplit('/').next()?;
    (["mp4", "webm", "m4a", "mov", "mkv", "mp3"].contains(&extension(path).as_str()) && name.len() >= 12)
        .then(|| path.to_string())
}

/// Whether this is the page of one video or post, not a feed, profile or home page.
pub fn names_one_media(url: &str) -> bool {
    let Ok(u) = Url::parse(url) else { return false };
    let path = u.path().trim_end_matches('/');
    let h = host(url).unwrap_or_default();
    match platform_of(url) {
        Platform::YouTube => youtube_video_id(url).is_some(),
        Platform::TikTok => re!(r"/(video|photo)/\d+").is_match(path) || h.starts_with("vm.") || h.starts_with("vt."),
        Platform::Instagram => re!(r"/(p|reel|reels|tv)/[^/]+|/stories/[^/]+/\d+").is_match(path),
        Platform::Facebook => {
            re!(r"/(videos|reel|reels|posts|permalink|watch|share)/|story_fbid=|[?&]v=\d|/photo")
                .is_match(&url.to_lowercase())
                || h == "fb.watch" && !path.is_empty()
        }
        _ if h == "x.com" || h == "twitter.com" => path.contains("/status/"),
        _ => !path.is_empty(),
    }
}

/// The address names one video by a fixed id, so two addresses are two videos even with the same title.
pub fn has_stable_media_id(url: &str) -> bool {
    let u = url.split('#').next().unwrap_or(url);
    re!(concat!(
        r"/reel/\d{6,}|/videos/(?:[^/?#]+/)?\d{6,}|[?&](?:v|video_id|story_fbid)=\d{6,}|/video/\d{8,}|/photo/\d{8,}|",
        r"instagram\.com/(?:[^/?#]+/)?(?:reel|p|tv)/[A-Za-z0-9_-]{5,}|/status/\d{6,}"
    ))
    .is_match(u)
        || youtube_video_id(url).is_some()
}

/// A title that says nothing about the video: blank, "video", or just the site's name.
pub fn is_generic_title(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    t.is_empty()
        || t == "video"
        || Platform::ALL.iter().map(|p| p.title().to_lowercase()).any(|p| t == p || t == format!("{p} video"))
}

/// The host without "www." or "m.".
pub fn host(url: &str) -> Option<String> {
    let u = Url::parse(url.trim()).ok()?;
    let h = u.host_str()?.to_lowercase();
    let h = h.strip_prefix("www.").unwrap_or(&h);
    Some(h.strip_prefix("m.").unwrap_or(h).to_string())
}

/// `h` is `domain` or one of its subdomains.
pub fn on_domain(h: &str, domain: &str) -> bool {
    h == domain || h.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))
}

pub fn platform_of(url: &str) -> Platform {
    let Some(h) = host(url) else {
        return Platform::Other;
    };
    let on = |d: &[&str]| d.iter().any(|d| on_domain(&h, d));
    match () {
        _ if on(&["youtube.com", "youtu.be", "youtube-nocookie.com"]) => Platform::YouTube,
        _ if on(&["instagram.com"]) => Platform::Instagram,
        _ if on(&["facebook.com", "fb.watch", "fb.com"]) => Platform::Facebook,
        _ if on(&["tiktok.com"]) => Platform::TikTok,
        _ if on(&["dailymotion.com", "dai.ly"]) => Platform::Dailymotion,
        _ if on(&["vimeo.com"]) => Platform::Vimeo,
        _ if on(&["bilibili.com", "b23.tv"]) => Platform::Bilibili,
        _ if on(&["twitter.com", "x.com", "t.co"]) => Platform::Twitter,
        _ if on(&["soundcloud.com"]) => Platform::SoundCloud,
        _ => Platform::Other,
    }
}

/// A file name from a title: nothing any file system refuses (Windows device names included), and at most `max_bytes`
/// of UTF-8, never cut inside a character.
pub fn safe_file_name(name: &str, max_bytes: usize) -> String {
    let clean: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || matches!(c, '\n' | '\r' | '\t') { '_' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let mut out = String::new();
    for c in clean.trim().chars() {
        if out.len() + c.len_utf8() > max_bytes {
            break;
        }
        out.push(c);
    }
    // A leading dot would hide the file (and ".." must never survive).
    let out = out.trim_start_matches('.').trim_end_matches([' ', '.', '_']).trim_start();
    if out.is_empty() {
        return "download".into();
    }
    let stem = out.split('.').next().unwrap_or(out);
    if re!(r"(?i)^(con|prn|aux|nul|com[1-9]|lpt[1-9])$").is_match(stem.trim()) {
        format!("_{out}")
    } else {
        out.to_string()
    }
}

/// The 11-character id of any YouTube watch, shorts, live, embed or youtu.be link.
pub fn youtube_video_id(url: &str) -> Option<&str> {
    re!(r"(?:youtube(?:-nocookie)?\.com/(?:watch/?\?(?:.*&)?v=|shorts/|live/|embed/|v/)|youtu\.be/)([A-Za-z0-9_-]{11})")
        .captures(url)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
}

pub fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_ids() {
        for (u, id) in [
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", "dQw4w9WgXcQ"),
            ("https://m.youtube.com/watch?v=1PtOb0pMYW8&list=RD1&start_radio=1&pp=x", "1PtOb0pMYW8"),
            ("https://m.youtube.com/watch?feature=share&v=1PtOb0pMYW8", "1PtOb0pMYW8"),
            ("https://youtu.be/jNQXAC9IVRw?si=abc", "jNQXAC9IVRw"),
            ("https://youtube.com/shorts/abcdefghijk?feature=share", "abcdefghijk"),
        ] {
            assert_eq!(youtube_video_id(u), Some(id));
        }
        assert_eq!(youtube_video_id("https://www.youtube.com/playlist?list=PL123"), None);
    }

    #[test]
    fn extracts_from_shared_text() {
        assert_eq!(extract_url("Check this out! https://fb.watch/abc/").as_deref(), Some("https://fb.watch/abc/"));
        assert_eq!(
            extract_url("https://vt.tiktok.com/ZS123/ Shared via TikTok").as_deref(),
            Some("https://vt.tiktok.com/ZS123/")
        );
        assert_eq!(extract_url("no links here"), None);
    }

    #[test]
    fn every_link_once_in_order() {
        let text = "My list:\nhttps://www.youtube.com/watch?v=abc123DEF45,\nyoutu.be/xyz98765432\nhttps://youtu.be/abc123DEF45\n\
            https://youtube.com/watch?v=abc123DEF45\nsee https://www.tiktok.com/@a/video/123 and https://www.instagram.com/reel/C1/.\n\
            not a link\nhttps://m.facebook.com/watch?v=55\nhttps://facebook.com/watch?v=55";
        assert_eq!(
            extract_urls(text),
            [
                "https://www.youtube.com/watch?v=abc123DEF45",
                "https://youtu.be/xyz98765432",
                "https://www.tiktok.com/@a/video/123",
                "https://www.instagram.com/reel/C1/",
                "https://m.facebook.com/watch?v=55"
            ]
        );
    }

    #[test]
    fn url_detection() {
        assert!(looks_like_url("youtube.com/watch?v=x"));
        assert!(looks_like_url("https://x.com/a/status/1"));
        assert!(!looks_like_url("coldplay yellow"));
        assert_eq!(normalize("example.com"), "https://example.com");
        assert!(is_media_file("https://cdn.x/a/clip.MP4?token=1"));
        assert!(!is_media_file("https://github.com/emonbudc/VidGrab/releases/latest"));
        assert!(!is_web_link("file:///etc/passwd") && !is_web_link("--exec=x") && is_web_link("https://a.b/c"));
    }

    #[test]
    fn platforms() {
        for (u, p) in [
            ("https://www.tiktok.com/@a/video/1", Platform::TikTok),
            ("https://fb.watch/xyz", Platform::Facebook),
            ("https://x.com/a/status/1", Platform::Twitter),
            ("https://youtu.be/abc", Platform::YouTube),
            ("https://dai.ly/x8abc", Platform::Dailymotion),
            ("https://player.vimeo.com/video/1", Platform::Vimeo),
            ("https://b23.tv/abc", Platform::Bilibili),
            // Not on the site just because its name is inside another one.
            ("https://notyoutube.com/abc", Platform::Other),
            ("https://reddit.com/abc", Platform::Other),
        ] {
            assert_eq!(platform_of(u), p, "{u}");
        }
    }

    #[test]
    fn one_post_pages_versus_feeds() {
        for u in [
            "https://www.tiktok.com/@khaby.lame/video/7301234567890123456",
            "https://www.tiktok.com/@user/photo/7301234567890123456",
            "https://vm.tiktok.com/ZMabc123/",
            "https://www.instagram.com/reel/C1abcDEF/",
            "https://www.instagram.com/p/C1abcDEF/?img_index=2",
            "https://www.youtube.com/watch?v=JGwWNGJdvx8",
            "https://www.facebook.com/watch/?v=1234567890",
            "https://x.com/user/status/123",
            "https://example.com/videos/42",
        ] {
            assert!(names_one_media(u), "{u}");
        }
        for u in [
            "https://www.tiktok.com/@khaby.lame",
            "https://www.tiktok.com/foryou",
            "https://www.instagram.com/someone/",
            "https://www.instagram.com/someone/reels/",
            "https://m.youtube.com/",
            "https://m.facebook.com/",
            "https://x.com/home",
            "https://example.com/",
            "",
        ] {
            assert!(!names_one_media(u), "{u}");
        }
    }

    #[test]
    fn stable_ids() {
        for u in [
            "https://www.facebook.com/reel/1473193092547060",
            "https://www.facebook.com/watch/?v=1167168772490810",
            "https://www.facebook.com/tasty/videos/some-title/2233445566/",
            "https://www.tiktok.com/@a/video/7312345678901234567",
            "https://www.instagram.com/reel/Cx1abcD/",
            "https://youtu.be/jNQXAC9IVRw",
        ] {
            assert!(has_stable_media_id(u), "{u}");
        }
        assert!(!has_stable_media_id("https://www.facebook.com/share/r/1CTXvB4igB/"));
        assert!(!has_stable_media_id("https://fb.watch/abc/"));
    }

    #[test]
    fn media_keys_and_generic_titles() {
        let fb = "https://video.fdac1-1.fna.fbcdn.net/v/t42.1790-2/440912345_1234567_n.mp4";
        assert_eq!(media_file_key(&format!("{fb}?_nc_cat=1&oh=abc")).as_deref(), Some(fb));
        let tt = "https://v16-webapp-prime.tiktok.com/video/tos/maliva/tos-maliva-ve-0068c799-us/oUhfAQAbCdEfGhIjKlMn";
        assert_eq!(media_file_key(&format!("{tt}/?a=1988&mime_type=video_mp4")).as_deref(), Some(tt));
        for u in [
            "https://rr3---sn-abc.googlevideo.com/videoplayback?id=1&itag=18",
            "https://cdn.example.com/hls/master.m3u8?token=1",
            "https://cdn.example.com/video.mp4",
            "https://example.com/watch?id=1",
        ] {
            assert_eq!(media_file_key(u), None, "{u}");
        }
        assert!(is_generic_title("Facebook") && is_generic_title("Facebook video") && is_generic_title(" video "));
        assert!(!is_generic_title("শাইখ ইবনু উসাইমীন রাহিমাহুল্লাহ"));
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("a/b:c", 150), "a_b_c");
        assert_eq!(safe_file_name("   ", 150), "download");
        assert_eq!(safe_file_name("../../etc/passwd", 150), "_.._etc_passwd");
        assert_eq!(safe_file_name("CON", 150), "_CON");
        assert_eq!(safe_file_name("nul.txt", 150), "_nul.txt");
        assert_eq!(safe_file_name("..", 150), "download");
        let long = "350K views · 1.3K reactions | আমি এই বিল্ডিংয়ে জীবনের ঝুঁকি নিয়ে সমুদ্রের লাইট🕹️".repeat(3);
        assert!(safe_file_name(&long, 150).len() <= 150);
    }
}
