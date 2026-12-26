//! Anonymous usage counts and crash places, sent to Google Analytics by the official releases only.
//!
//! Never sent: addresses, titles, searches, file names, what a panic said. See PRIVACY.md. The two values below are given
//! by the release build; without them, in development builds and in scripted runs nothing is ever sent.
use crate::app::App;
use qt_common::dirs;
use qt_model::{ContentType, DownloadStatus, DownloadTask};
use serde_json::{Value, json};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const STREAM: Option<&str> = option_env!("QT_GA_ID");
const KEY: Option<&str> = option_env!("QT_GA_KEY");
const ADDRESS: &str = "https://www.google-analytics.com/mp/collect";
/// Only these are named; every other site is counted as "other".
const SITES: [&str; 20] = [
    "youtube.com",
    "youtu.be",
    "tiktok.com",
    "facebook.com",
    "fb.watch",
    "instagram.com",
    "twitter.com",
    "x.com",
    "reddit.com",
    "vimeo.com",
    "dailymotion.com",
    "bilibili.com",
    "twitch.tv",
    "soundcloud.com",
    "bandcamp.com",
    "pinterest.com",
    "linkedin.com",
    "threads.net",
    "tumblr.com",
    "ok.ru",
];

pub struct Usage {
    session: u64,
    last: Cell<Instant>,
}
impl Default for Usage {
    fn default() -> Self {
        Self { session: now(), last: Cell::new(Instant::now()) }
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
/// The build may report at all; the settings page has a switch only then.
pub fn built_in() -> bool {
    let given = |v: Option<&str>| v.is_some_and(|v| !v.is_empty());
    !cfg!(debug_assertions) && given(STREAM) && given(KEY)
}

/// A random number for this installation; it says nothing about the person or the computer.
fn client(file: &Path) -> Option<String> {
    let good = |s: &str| s.len() < 40 && s.split_once('.').is_some_and(|(a, b)| digits(a) && digits(b));
    if let Ok(s) = std::fs::read_to_string(file)
        && good(s.trim())
    {
        return Some(s.trim().to_string());
    }
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).ok()?;
    let id = format!("{}.{}", u32::from_le_bytes(b), now());
    std::fs::write(file, &id).ok()?;
    Some(id)
}
fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
fn site(d: &DownloadTask) -> &'static str {
    let host = d.source_host.as_deref().unwrap_or_default().to_lowercase();
    SITES.into_iter().find(|s| host == *s || host.strip_suffix(s).is_some_and(|h| h.ends_with('.'))).map_or(
        "other",
        |s| match s {
            "youtu.be" => "youtube.com",
            "fb.watch" => "facebook.com",
            "twitter.com" => "x.com",
            s => s,
        },
    )
}
/// One of the app's own sentences for a failure, or "Other": free text could name a file.
fn reason(d: &DownloadTask) -> String {
    const KNOWN: [&str; 11] = [
        "Not enough storage",
        "Name too long. Click retry",
        "Link expired. Click retry",
        "Needs sign-in on this site",
        "Video was removed",
        "No internet connection",
        "Connection timed out. Click retry",
        "Format not supported. Click retry",
        "Protected video (DRM)",
        "Live streams can't be downloaded",
        "Couldn't save the file. Click retry",
    ];
    let e = qt_common::errors::friendly(d.error.as_deref().unwrap_or_default());
    KNOWN.into_iter().find(|k| *k == e).unwrap_or("Other").into()
}
fn body(client: &str, session: u64, engaged: u64, name: &str, mut params: Value) -> Value {
    params["session_id"] = json!(session.to_string());
    params["engagement_time_msec"] = json!(engaged.max(1));
    params["app_version"] = json!(env!("CARGO_PKG_VERSION"));
    params["platform_name"] = json!(format!("{} {}", std::env::consts::OS, std::env::consts::ARCH));
    let os = match std::env::consts::OS {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    };
    json!({
        "client_id": client,
        "consent": {"ad_user_data": "DENIED", "ad_personalization": "DENIED"},
        "device": {"category": "desktop", "operating_system": os},
        "events": [{"name": name, "params": params}],
    })
}

impl App {
    /// Counts something, if this build may and the person hasn't switched it off.
    pub fn count(self: &Rc<Self>, name: &str, params: Value) {
        let s = self.settings.get();
        let scripted = ["QT_STEPS", "QT_START", "QT_SNAPSHOT"].iter().any(|v| std::env::var_os(v).is_some());
        if !built_in() || !s.usage_reports || !s.onboarded || (scripted && std::env::var_os("QT_USAGE").is_none()) {
            return;
        }
        let (Some(stream), Some(key)) = (STREAM, KEY) else { return };
        let Some(id) = client(&dirs::data().join("usage-id")) else { return };
        // An app left open over night wasn't used all night.
        let engaged = self.usage.last.replace(Instant::now()).elapsed().min(Duration::from_secs(1800)).as_millis();
        let body = body(&id, self.usage.session, engaged as u64, name, params);
        let to = format!("{ADDRESS}?measurement_id={stream}&api_secret={key}");
        let ask = self.http.client().post(to).json(&body);
        self.rt.spawn(async move {
            // The address holds the key, so the error isn't written anywhere.
            if ask.timeout(Duration::from_secs(15)).send().await.is_err() {
                log::debug!("a usage count wasn't sent");
            }
        });
    }
    pub fn count_page(self: &Rc<Self>, page: &str) {
        self.count(
            "page_view",
            json!({"page_title": page, "page_location": format!("https://app.quicktube.desktop/{page}")}),
        );
    }
    pub fn count_download(self: &Rc<Self>, d: &DownloadTask) {
        let kind = match d.content {
            ContentType::Video => "video",
            ContentType::Image => "picture",
            ContentType::Other => "file",
            _ => "audio",
        };
        match d.status {
            DownloadStatus::Completed => self.count("download_finished", json!({"site": site(d), "kind": kind})),
            DownloadStatus::Failed => {
                self.count("download_failed", json!({"site": site(d), "kind": kind, "reason": reason(d)}))
            }
            _ => {}
        }
    }
    /// This start, and how the last one ended.
    pub fn count_start(self: &Rc<Self>) {
        self.count("app_start", json!({"interface_language": self.settings.get().language}));
        if let Some(c) = last_end() {
            match c {
                End::Crash(place, version) => {
                    self.count("app_crash", json!({"crash_place": place, "crash_version": version}))
                }
                End::Cut => self.count("app_cut_off", json!({})),
            }
        }
        // Someone who listens for days is a user on each of them.
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, Duration::from_secs(4 * 3600), || {
            if let Some(a) = crate::app::get() {
                a.count("app_open", json!({}));
            }
        });
        std::mem::forget(t);
    }
}

enum End {
    Crash(String, String),
    /// Ended without saying goodbye: killed, a power cut, or a crash outside of Rust.
    Cut,
}

/// "…/index.crates.io-1949cf8c6b5b557f/slint-1.2.3/src/a.rs" → "slint-1.2.3/src/a.rs": no folder of the building computer.
fn place(file: &str, line: u32) -> String {
    let f = file.replace('\\', "/");
    let short = match f.split_once("/registry/src/") {
        Some((_, rest)) => rest.split_once('/').map_or(rest, |r| r.1),
        None => f.find("crates/").map_or_else(|| f.rsplit('/').next().unwrap_or(&f), |i| &f[i..]),
    };
    format!("{}:{line}", short.chars().take(90).collect::<String>())
}

/// Notes where the program broke, for its log and for the next start.
pub fn watch_crashes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let at = p.location().map_or_else(|| "unknown".into(), |l| place(l.file(), l.line()));
        log::error!("broke at {at}");
        let _ = std::fs::write(dirs::data().join("crash"), format!("{at}\n{}", env!("CARGO_PKG_VERSION")));
        before(p);
    }));
}
fn last_end() -> Option<End> {
    let (crash, open) = (dirs::data().join("crash"), dirs::data().join("open"));
    let text = std::fs::read_to_string(&crash).ok();
    let _ = std::fs::remove_file(&crash);
    let cut = open.exists();
    let _ = std::fs::write(&open, "");
    match text {
        Some(t) => {
            let (place, version) = t.split_once('\n').unwrap_or((&t, ""));
            Some(End::Crash(place.chars().take(100).collect(), version.chars().take(20).collect()))
        }
        None => cut.then_some(End::Cut),
    }
}
/// The program ended as it should.
pub fn ended_well() {
    let _ = std::fs::remove_file(dirs::data().join("open"));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_only_well_known_sites() {
        let of = |h: &str| site(&DownloadTask { source_host: Some(h.into()), ..Default::default() });
        assert_eq!(of("www.youtube.com"), "youtube.com");
        assert_eq!(of("youtu.be"), "youtube.com");
        assert_eq!(of("notyoutube.com"), "other");
        assert_eq!(of("my-private-site.example"), "other");
        assert_eq!(site(&DownloadTask::default()), "other");
    }
    #[test]
    fn a_failure_never_carries_free_text() {
        let of = |e: &str| reason(&DownloadTask { error: Some(e.into()), ..Default::default() });
        assert_eq!(of("HTTP 403"), "Link expired. Click retry");
        assert_eq!(of("My holiday"), "Other");
    }
    #[test]
    fn places_have_no_folders_of_the_building_computer() {
        assert_eq!(
            place("/home/me/.cargo/registry/src/index.crates.io-19/slint-1.2/src/a.rs", 7),
            "slint-1.2/src/a.rs:7"
        );
        assert_eq!(place(r"D:\a\QuickTube\crates\qt-app\src\app.rs", 9), "crates/qt-app/src/app.rs:9");
        assert_eq!(place("/home/me/x.rs", 1), "x.rs:1");
    }
    #[test]
    fn the_number_of_an_installation_stays() {
        let f = std::env::temp_dir().join(format!("qt-usage-{}", std::process::id()));
        let a = client(&f);
        assert!(a.is_some() && a == client(&f));
        std::fs::write(&f, "someone@example.com").expect("a temporary file");
        assert_ne!(client(&f).as_deref(), Some("someone@example.com"));
        let _ = std::fs::remove_file(f);
    }
    #[test]
    fn a_count_is_what_the_service_expects() {
        let b = body("1.2", 5, 0, "app_start", json!({}));
        assert_eq!(b["events"][0]["params"]["engagement_time_msec"], 1);
        assert_eq!(b["events"][0]["params"]["session_id"], "5");
        assert_eq!(b["consent"]["ad_user_data"], "DENIED");
    }
}
