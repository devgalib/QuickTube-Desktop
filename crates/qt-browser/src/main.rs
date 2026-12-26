//! QuickTube's browser window: the system's own web view, a bar with tabs, and a "Download" button that hands what is
//! on the page to the app. `quicktube-browser [LINK]`. See README.md.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod found;
mod one;
mod texts;
mod view;

use qt_common::{dirs, urls};
use qt_model::{AppSettings, ThemeAccent, ThemeMode};

/// What the window should look like.
pub struct Look {
    pub dark: bool,
    pub language: String,
    pub css: String,
}

fn look() -> Look {
    // Only read: the settings belong to the app.
    let s: AppSettings = std::fs::read_to_string(dirs::data().join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let dark = match s.theme_mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        // The app knows what the desktop prefers.
        ThemeMode::System => std::env::var("QT_DARK").map_or(true, |v| v != "0"),
    };
    let accent = match (s.accent, dark) {
        (ThemeAccent::Mint, true) => "#1dd8b8",
        (ThemeAccent::Mint, false) => "#00806c",
        (ThemeAccent::Ocean, true) => "#5aa9ff",
        (ThemeAccent::Ocean, false) => "#1b6fe0",
        (ThemeAccent::Violet, true) => "#ae94ff",
        (ThemeAccent::Violet, false) => "#6e48e8",
        (ThemeAccent::Sunset, true) => "#ff9257",
        (ThemeAccent::Sunset, false) => "#c2410c",
        (ThemeAccent::Rose, true) => "#ff7aa8",
        (ThemeAccent::Rose, false) => "#d02a68",
        (ThemeAccent::Lime, true) => "#b3ee4a",
        (ThemeAccent::Lime, false) => "#447700",
        (ThemeAccent::Gold, true) => "#ffcb52",
        (ThemeAccent::Gold, false) => "#8a6000",
    };
    let colours = match (dark, s.amoled) {
        (true, true) => "--back:#000;--panel:#101418;--field:#1d232b;--hover:#262e37;--text:#eef1f4;--soft:#98a2ae",
        (true, false) => "--back:#0b0f14;--panel:#161b22;--field:#1f262e;--hover:#29313b;--text:#eef1f4;--soft:#98a2ae",
        _ => "--back:#eceff3;--panel:#fff;--field:#f0f2f5;--hover:#e3e7ec;--text:#10151b;--soft:#5a6570",
    };
    let on = if dark { "#0b0f14" } else { "#fff" };
    let scheme = if dark { "dark" } else { "light" };
    Look {
        dark,
        language: s.language,
        css: format!(":root{{color-scheme:{scheme};{colours};--accent:{accent};--on:{on}}}"),
    }
}

/// Tells the app that the window is there; nobody may be listening.
pub fn ready() {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{}", qt_bridge::READY);
}

/// Some decoders that use the graphics chip stop at the first picture inside a web page (seen with VP9 on AMD, GStreamer
/// 1.28): the sound goes on, the video doesn't. The ones on the processor always work.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn sound_decoders() {
    const NAME: &str = "GST_PLUGIN_FEATURE_RANK";
    let off =
        ["vavp9dec", "vavp9alphadecodebin", "vulkanvp9dec", "vaav1dec", "vulkanav1dec"].map(|d| format!("{d}:NONE"));
    // What the user set comes last and wins.
    let all: Vec<String> = off.into_iter().chain(std::env::var(NAME).ok().filter(|v| !v.is_empty())).collect();
    // SAFETY: called first thing in `main`, while this is the program's only thread.
    unsafe { std::env::set_var(NAME, all.join(",")) };
}

fn main() {
    // Cookies and pages are nobody else's business; the web view's own processes take this over.
    #[cfg(unix)]
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    #[cfg(target_os = "linux")]
    sound_decoders();
    let link = std::env::args().nth(1).filter(|l| urls::is_web_link(l));
    let one = match one::first(link.as_deref()) {
        Ok(Some(one)) => one,
        Ok(None) => {
            ready();
            return;
        }
        Err(e) => {
            eprintln!("the browser window can't start: {e}");
            std::process::exit(1);
        }
    };
    if wry::webview_version().is_err() {
        eprintln!("{}", qt_bridge::Problem::NoWebView.text());
        std::process::exit(qt_bridge::NO_WEB_VIEW);
    }
    if let Err(e) = view::run(one, link, look()) {
        eprintln!("the browser window can't open: {e}");
        std::process::exit(1);
    }
}
