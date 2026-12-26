//! Profile links of TikTok, Instagram and Facebook, and the post links found on such pages.
use qt_common::{re, urls};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    TikTok,
    Instagram,
    Facebook,
}
impl Site {
    pub fn label(self) -> &'static str {
        match self {
            Self::TikTok => "TikTok",
            Self::Instagram => "Instagram",
            Self::Facebook => "Facebook",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub site: Site,
    pub url: String,
    pub handle: String,
    /// The profile's page that lists its videos.
    pub videos_url: String,
}

const IG_RESERVED: [&str; 14] = [
    "p",
    "reel",
    "reels",
    "tv",
    "stories",
    "explore",
    "accounts",
    "direct",
    "about",
    "developer",
    "legal",
    "web",
    "api",
    "share",
];
const FB_RESERVED: [&str; 38] = [
    "reel",
    "reels",
    "watch",
    "video",
    "videos",
    "share",
    "story.php",
    "photo",
    "photo.php",
    "photos",
    "groups",
    "events",
    "marketplace",
    "gaming",
    "login",
    "login.php",
    "help",
    "settings",
    "notifications",
    "messages",
    "friends",
    "search",
    "hashtag",
    "permalink.php",
    "posts",
    "home.php",
    "fb",
    "plugins",
    "dialog",
    "sharer",
    "sharer.php",
    "l.php",
    "privacy",
    "policies",
    "business",
    "ads",
    "pages",
    "legal",
];

pub fn parse(raw: &str) -> Option<Profile> {
    let u = url::Url::parse(raw.trim()).ok()?;
    let host = urls::host(raw)?;
    let host = host.strip_prefix("web.").or(host.strip_prefix("mbasic.")).unwrap_or(&host);
    let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
    let first = *parts.first()?;
    let second = parts.get(1).copied();
    let make = |site, url: String, handle: &str, videos_url: String| {
        Some(Profile { site, url, handle: handle.into(), videos_url })
    };
    match host {
        "tiktok.com" => {
            if first.len() < 2 || !first.starts_with('@') || matches!(second, Some("video" | "photo")) {
                return None;
            }
            let url = format!("https://www.tiktok.com/{first}");
            make(Site::TikTok, url.clone(), first, url)
        }
        "instagram.com" => {
            let name =
                re!(r"^[A-Za-z0-9._]{1,30}$").is_match(first) && !IG_RESERVED.contains(&first.to_lowercase().as_str());
            if !name || !matches!(second, None | Some("reels" | "tagged")) {
                return None;
            }
            make(
                Site::Instagram,
                format!("https://www.instagram.com/{first}/"),
                first,
                format!("https://www.instagram.com/{first}/reels/"),
            )
        }
        "facebook.com" | "fb.com" => {
            if first == "profile.php" {
                let id = u.query_pairs().find(|(k, _)| k == "id")?.1.into_owned();
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                let url = format!("https://www.facebook.com/profile.php?id={id}");
                return make(Site::Facebook, url.clone(), &id, format!("{url}&sk=reels_tab"));
            }
            // "/page/videos/123" is one video; "/page", "/page/videos" and "/page/reels" are the page.
            if FB_RESERVED.contains(&first.to_lowercase().as_str())
                || parts.len() > 2
                || !matches!(second, None | Some("videos" | "reels" | "reels_tab"))
            {
                return None;
            }
            let url = format!("https://www.facebook.com/{first}");
            let videos = if second == Some("videos") { format!("{url}/videos") } else { format!("{url}/reels/") };
            make(Site::Facebook, url, first, videos)
        }
        _ => None,
    }
}

/// What makes two links the same post.
pub fn key(site: Site, link: &str) -> String {
    match site {
        Site::Facebook => re!(r"\d{6,}").find_iter(link).last().map_or(link, |m| m.as_str()).to_string(),
        _ => link.to_string(),
    }
}

/// A post link in its plain form; `None` when it isn't one.
pub fn post_link(site: Site, href: &str) -> Option<String> {
    let h = href.replace("&amp;", "&");
    match site {
        Site::TikTok => {
            let c = re!(r"https?://(?:www\.)?tiktok\.com(/@[^/?#]+/(?:video|photo)/\d+)").captures(&h)?;
            Some(format!("https://www.tiktok.com{}", &c[1]))
        }
        Site::Instagram => {
            let c = re!(r"https?://(?:www\.)?instagram\.com/(?:[A-Za-z0-9._]+/)?(reel|p|tv)/([A-Za-z0-9_-]+)")
                .captures(&h)?;
            Some(format!("https://www.instagram.com/{}/{}/", &c[1], &c[2]))
        }
        Site::Facebook => {
            let c = re!(r"https?://(?:www\.|m\.|web\.)?facebook\.com/(?:reel/(\d+)|(?:[^/?#]+/)?videos/(?:[^/?#]+/)?(\d+)|watch/?\?v=(\d+))").captures(&h)?;
            match c.get(1) {
                Some(reel) => Some(format!("https://www.facebook.com/reel/{}", reel.as_str())),
                None => Some(format!("https://www.facebook.com/watch/?v={}", c.get(2).or(c.get(3))?.as_str())),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_are_recognised() {
        assert_eq!(parse("https://www.tiktok.com/@khaby.lame?lang=en").unwrap().site, Site::TikTok);
        assert_eq!(
            parse("https://instagram.com/natgeo/").unwrap().videos_url,
            "https://www.instagram.com/natgeo/reels/"
        );
        assert_eq!(
            parse("https://m.facebook.com/somepage").unwrap().videos_url,
            "https://www.facebook.com/somepage/reels/"
        );
        assert_eq!(parse("https://www.facebook.com/profile.php?id=123").unwrap().handle, "123");
        for not in [
            "https://www.tiktok.com/@khaby.lame/video/7123456789",
            "https://www.instagram.com/reel/Cx1abc/",
            "https://www.instagram.com/p/Cx1abc/",
            "https://www.facebook.com/reel/2634990543581315",
            "https://www.facebook.com/somepage/videos/1234567890/",
            "https://www.facebook.com/watch/?v=1",
            "https://www.youtube.com/@MrBeast",
        ] {
            assert_eq!(parse(not), None, "{not}");
        }
    }

    #[test]
    fn post_links_are_cleaned() {
        assert_eq!(
            post_link(Site::TikTok, "https://www.tiktok.com/@a.b/video/71?is_from_webapp=1").as_deref(),
            Some("https://www.tiktok.com/@a.b/video/71")
        );
        assert_eq!(
            post_link(Site::Instagram, "https://www.instagram.com/natgeo/reel/Abc_1/?x=1").as_deref(),
            Some("https://www.instagram.com/reel/Abc_1/")
        );
        assert_eq!(
            post_link(Site::Facebook, "https://m.facebook.com/reel/99/?s=1").as_deref(),
            Some("https://www.facebook.com/reel/99")
        );
        assert_eq!(
            post_link(Site::Facebook, "https://www.facebook.com/page/videos/title-here/55/").as_deref(),
            Some("https://www.facebook.com/watch/?v=55")
        );
        assert_eq!(post_link(Site::Facebook, "https://www.facebook.com/page/photos/1"), None);
    }
}
