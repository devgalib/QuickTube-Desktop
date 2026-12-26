//! Which video the user is watching, from what the page script reports.
use qt_common::urls;
use serde::Deserialize;
use std::collections::HashMap;

/// A video element of the page. All of it is the page's word.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Video {
    pub sources: Vec<String>,
    /// The user pressed play on it, as opposed to a video that starts by itself.
    pub chosen: bool,
    pub playing: bool,
    /// Counts up to 1, so that a playing video isn't news every moment.
    pub at: f64,
    /// -1: unknown.
    pub seconds: f64,
    pub muted: bool,
    pub loops: bool,
    pub width: f64,
    /// The width of its page or frame.
    pub view: f64,
    pub poster: String,
    /// Its own page, when it plays inside a feed or a profile.
    pub link: String,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Report {
    pub frame: String,
    pub top: bool,
    pub videos: Vec<Video>,
    pub files: Vec<String>,
    pub address: String,
    pub title: String,
    pub image: String,
}
impl Report {
    pub fn read(text: &str) -> Option<Self> {
        (text.len() < 400_000).then(|| serde_json::from_str(text).ok()).flatten()
    }
}

#[derive(Debug, Default)]
pub struct Found {
    frames: HashMap<String, Vec<Video>>,
    pub main: Option<Video>,
    /// Media files the page loaded, newest last.
    pub files: Vec<String>,
    pub title: String,
    pub image: String,
}

impl Found {
    pub fn add(&mut self, r: Report) {
        for f in r.files.into_iter().filter(|f| urls::is_web_link(f)) {
            if !is_piece(&f) && !self.files.contains(&f) {
                self.files.push(f);
            }
        }
        let extra = self.files.len().saturating_sub(40);
        self.files.drain(..extra);
        if r.top {
            self.title = cut(r.title.trim(), 300);
            self.image = r.image;
        }
        // A page can't fill the memory with made-up frames.
        if self.frames.len() < 64 || self.frames.contains_key(&r.frame) {
            self.frames.insert(cut(&r.frame, 32), r.videos);
        }
        let length = |v: &Video| if v.seconds > 0.0 { v.seconds } else { 1e9 };
        let main =
            self.frames.values().flatten().filter(|v| is_watched(v)).max_by(|a, b| length(a).total_cmp(&length(b)));
        // Once found it stays until the page changes: a pause doesn't hide the button.
        if let Some(v) = main {
            self.main = Some(v.clone());
        }
    }
}
fn cut(s: &str, most: usize) -> String {
    s.chars().take(most).collect()
}

/// A piece of a stream isn't a video of its own.
fn is_piece(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default().to_lowercase();
    let name = path.rsplit('/').next().unwrap_or_default();
    path.ends_with(".ts")
        || path.ends_with(".m4s")
        || ["seg-", "segment", "chunk", "frag", "init-", "init."].iter().any(|p| name.starts_with(p))
        || url.contains("bytestart=")
        || path.contains("/range/")
}

/// Listing pages play small silent previews by themselves; those never count.
fn is_watched(v: &Video) -> bool {
    if !(v.playing || v.at > 0.5) || v.width < 80.0 {
        return false;
    }
    let big = v.view > 0.0 && v.width >= v.view * 0.6;
    if v.chosen && (big || !v.muted) {
        return true;
    }
    let known = v.seconds > 0.0;
    if v.muted && v.loops || known && v.seconds < 10.0 || v.muted && known && v.seconds < 45.0 {
        return false;
    }
    big || !v.muted
}

/// Pages for signing in ("Continue with Google", a site's own window). Other windows a page opens are advertisements.
pub fn is_sign_in(url: &str) -> bool {
    let Some(host) = urls::host(url) else { return false };
    let u = url.to_lowercase();
    let rest = u.split_once(&host).map_or("", |p| p.1);
    ["accounts.", "login.", "auth.", "sso."].iter().any(|p| host.starts_with(p))
        || host == "appleid.apple.com"
        || urls::on_domain(&host, "facebook.com") && ["/dialog/", "/login", "oauth"].iter().any(|p| rest.contains(p))
        || ["oauth", "/login", "/signin", "/sign-in", "/sign_in", "/auth", "/connect/", "openid"]
            .iter()
            .any(|p| rest.contains(p))
        // A site's own step to one of them ("/social/google?…").
        || rest
            .split(['?', '#'])
            .next()
            .is_some_and(|p| ["google", "facebook", "apple", "twitter", "microsoft"].iter().any(|n| p.contains(n)))
}

/// What the user typed: an address, or words to search for.
pub fn address(text: &str) -> String {
    let t = text.trim();
    if urls::looks_like_url(t) || t.starts_with("localhost") || t.starts_with("127.0.0.1") {
        let u = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
        if urls::is_web_link(&u) {
            return u;
        }
    }
    let q: String = url_escape(t);
    format!("https://www.google.com/search?q={q}")
}
fn url_escape(t: &str) -> String {
    t.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b' ' => "+".into(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Whether a page view may go there. Frames also use the last three.
pub fn may_load(url: &str) -> bool {
    urls::is_web_link(url) || ["about:", "blob:http", "data:"].iter().any(|p| url.starts_with(p))
}

/// The same page, whatever stands after "#".
pub fn same_page(a: &str, b: &str) -> bool {
    a.split('#').next() == b.split('#').next()
}

/// A cookie that only says that this browser passed a check against robots.
pub fn is_check_mark(cookie: &str) -> bool {
    let c = cookie.to_lowercase();
    c.contains("clearance") || c.starts_with("__cf") || c.starts_with("cf_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_of_robot_checks_stay_in_the_browser() {
        assert!(["cf_clearance", "__cf_bm", "player_clearance"].iter().all(|c| is_check_mark(c)));
        assert!(!["session", "LOGIN_INFO", "sessionid"].iter().any(|c| is_check_mark(c)));
    }

    fn video(seconds: f64) -> Video {
        Video { playing: true, seconds, width: 700.0, view: 1000.0, ..Default::default() }
    }

    #[test]
    fn previews_never_count_and_chosen_ones_do() {
        assert!(is_watched(&video(120.0)));
        assert!(!is_watched(&Video { muted: true, loops: true, ..video(120.0) }));
        assert!(!is_watched(&Video { muted: true, ..video(30.0) }));
        assert!(!is_watched(&video(6.0)));
        assert!(is_watched(&Video { chosen: true, ..video(6.0) }));
        assert!(!is_watched(&Video { muted: true, width: 200.0, ..video(300.0) }));
        assert!(!is_watched(&Video { chosen: true, width: 60.0, ..video(300.0) }));
        assert!(!is_watched(&Video { playing: false, ..video(300.0) }));
        assert!(is_watched(&Video { playing: false, at: 1.0, ..video(300.0) }));
    }

    #[test]
    fn the_longest_one_is_kept_after_a_pause() {
        let mut f = Found::default();
        let r = |frame: &str, l: Vec<Video>| Report { frame: frame.into(), videos: l, ..Default::default() };
        f.add(r("a", vec![video(15.0)]));
        f.add(r("b", vec![video(600.0)]));
        assert_eq!(f.main.as_ref().unwrap().seconds, 600.0);
        f.add(r("b", vec![Video { playing: false, at: 1.0, ..video(600.0) }]));
        f.add(r("a", vec![]));
        assert_eq!(f.main.unwrap().seconds, 600.0);
    }

    #[test]
    fn stream_pieces_and_odd_addresses_are_left_out() {
        let mut f = Found::default();
        let files = [
            "https://c.example/v/master.m3u8?x=1",
            "https://c.example/v/seg-1.mp4",
            "https://c.example/v/master.m3u8?x=1",
            "blob:https://c.example/1",
            "file:///x.mp4",
        ];
        f.add(Report { files: files.map(String::from).to_vec(), ..Default::default() });
        assert_eq!(f.files, ["https://c.example/v/master.m3u8?x=1"]);
        for i in 0..100 {
            f.add(Report {
                files: vec![format!("https://c.example/{i}.mp4")],
                frame: i.to_string(),
                ..Default::default()
            });
        }
        assert_eq!((f.files.len(), f.frames.len()), (40, 64));
        assert!(Report::read("nonsense").is_none() && Report::read(r#"{"videos":[{"seconds":null}]}"#).is_none());
        assert!(Report::read(r#"{"top":true,"new":1}"#).unwrap().top);
    }

    #[test]
    fn sign_in_windows_are_kept_and_advertisements_are_not() {
        for u in [
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=1",
            "https://www.facebook.com/v19.0/dialog/oauth?app_id=1",
            "https://appleid.apple.com/auth/authorize?x=1",
            "https://www.dailymotion.com/signin",
            "https://example.com/social/google?next=/",
        ] {
            assert!(is_sign_in(u), "{u}");
        }
        for u in [
            "https://ads.example-network.com/click?id=42",
            "https://www.casino-bonus.example/landing",
            "https://ads.example/go?to=google",
            "about:blank",
        ] {
            assert!(!is_sign_in(u), "{u}");
        }
    }

    #[test]
    fn typed_words_are_searched_and_only_web_addresses_opened() {
        assert_eq!(address(" vimeo.com/1 "), "https://vimeo.com/1");
        assert_eq!(address("http://a.example/x y"), "https://www.google.com/search?q=http%3A%2F%2Fa.example%2Fx+y");
        assert_eq!(address("বাংলা গান").matches('%').count(), 24);
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "-o/x"] {
            assert!(address(bad).starts_with("https://www.google.com/search?q="), "{bad}");
        }
        assert!(may_load("https://a.example/") && may_load("about:srcdoc") && may_load("blob:https://a.example/1"));
        assert!(!may_load("file:///etc/passwd") && !may_load("intent://x") && !may_load("blob:null/1"));
        assert!(same_page("https://a/x#1", "https://a/x") && !same_page("https://a/x?1", "https://a/x"));
    }
}
