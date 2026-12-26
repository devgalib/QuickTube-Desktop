//! What the app and its browser window say to each other. The app only needs [`open`], [`receive`] and
//! [`cookies::header`]; nothing of the web view is linked by using this crate.
pub mod cookies;

use qt_common::{dirs, urls};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The program ends with this when the system has no web view.
pub const NO_WEB_VIEW: i32 = 3;
/// Printed once its window is there.
pub const READY: &str = "ready";
const LINK: &str = "quicktube://browser/";
const LARGEST: u64 = 24 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// The browser program isn't beside the app.
    NotInstalled,
    NoWebView,
    Failed,
}
impl Problem {
    /// English; translate it where it is shown.
    pub fn text(self) -> &'static str {
        // words
        match self {
            Self::NotInstalled => {
                "The browser window isn't installed. Everything else works; links can still be pasted."
            }
            Self::NoWebView if cfg!(windows) => {
                "The browser window needs Microsoft Edge WebView2, which isn't installed. Everything else works; links can still be pasted."
            }
            Self::NoWebView => {
                "The browser window needs WebKitGTK (the package webkit2gtk-4.1), which isn't installed. Everything else works; links can still be pasted."
            }
            Self::Failed => "The browser window couldn't open",
        }
        // end
    }
}

fn program(name: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let p = me.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

/// Opens the browser window, or a new tab in the one that is open. Waits until the window is there: not for the
/// thread that draws the interface. Without a link the start page is shown. `dark`: how the app looks now, which
/// matters when it follows the system.
pub fn open(link: Option<&str>, dark: bool) -> Result<(), Problem> {
    open_with(&program("quicktube-browser").ok_or(Problem::NotInstalled)?, link, dark)
}
fn open_with(program: &std::path::Path, link: Option<&str>, dark: bool) -> Result<(), Problem> {
    let mut c = Command::new(program);
    c.env("QT_DARK", if dark { "1" } else { "0" });
    c.args(link.filter(|l| urls::is_web_link(l)));
    if let Ok(me) = std::env::current_exe() {
        c.env("QT_APP", me);
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = c.spawn().map_err(|_| Problem::Failed)?;
    let mut first = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = std::io::BufReader::new(out).read_line(&mut first);
    }
    if first.trim() == READY {
        // Collects it when it ends.
        std::thread::spawn(move || child.wait());
        return Ok(());
    }
    // 127: the system couldn't load the web view's library.
    match child.wait().ok().and_then(|s| s.code()) {
        Some(NO_WEB_VIEW | 127) => Err(Problem::NoWebView),
        _ => Err(Problem::Failed),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Kind {
    /// The address names the video or post: look it up as if it had been pasted.
    #[default]
    Page,
    /// The video that plays on the page: try `media` in order.
    Media,
    /// A file the page wanted to save: `media` has it.
    File,
    /// Every post the page lists: `links`, for a bulk download called `title`.
    All,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Media {
    pub url: String,
    /// The `Cookie` header for this address alone.
    pub cookie: Option<String>,
}

/// What the user pressed "Download" on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub kind: Kind,
    pub page: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub seconds: Option<f64>,
    /// With [`Kind::Page`] these are a second choice, for when the address leads to nothing.
    pub media: Vec<Media>,
    /// The page is a feed or a profile: what its code says belongs to other posts, so `media` goes first.
    pub feed: bool,
    pub links: Vec<String>,
    /// A name for `media` when the page gave one.
    pub file_name: Option<String>,
    /// The page as the user sees it, for the page reader (signed-in pages look different from outside).
    pub html: Option<String>,
    pub user_agent: Option<String>,
    /// The `Cookie` header for `page`.
    pub cookie: Option<String>,
}
impl Ask {
    /// Everything in it came from a web page: only web links stay.
    fn clean(mut self) -> Option<Self> {
        let web = |u: &String| urls::is_web_link(u);
        self.media.retain(|m| web(&m.url));
        self.media.truncate(60);
        self.links.retain(web);
        self.links.truncate(2000);
        self.thumbnail = self.thumbnail.filter(web);
        self.seconds = self.seconds.filter(|s| s.is_finite() && *s > 0.0);
        let useful = match self.kind {
            Kind::Page => true,
            Kind::All => !self.links.is_empty(),
            _ => !self.media.is_empty(),
        };
        (web(&self.page) && useful).then_some(self)
    }
}

fn asks() -> PathBuf {
    dirs::data().join("asks")
}

/// Leaves the request in a private file and returns the link that names it.
pub fn leave(ask: &Ask) -> std::io::Result<String> {
    let dir = asks();
    private_dir(&dir)?;
    // Files nobody came for.
    for e in std::fs::read_dir(&dir)?.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t.as_secs() > 3600));
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let mut f = tempfile::Builder::new().prefix("a").suffix(".json").rand_bytes(16).tempfile_in(&dir)?;
    f.write_all(&serde_json::to_vec(ask)?)?;
    let (_, path) = f.keep().map_err(|e| e.error)?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(format!("{LINK}{name}"))
}

/// Gives the request to the app: the one that runs, or a new one.
pub fn send(ask: &Ask) -> std::io::Result<()> {
    let link = leave(ask)?;
    let app = std::env::var_os("QT_APP").map(PathBuf::from).filter(|p| p.is_file());
    let app = app.or_else(|| program("quicktube-desktop")).ok_or(std::io::ErrorKind::NotFound)?;
    let mut child =
        Command::new(app).arg(link).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Whether a link the app was started with is one of these requests.
pub fn is_ask(link: &str) -> bool {
    link.starts_with(LINK)
}
/// The request behind such a link; it can be read once.
pub fn receive(link: &str) -> Option<Ask> {
    let name = link.strip_prefix(LINK)?.trim_end_matches('/');
    if name.is_empty() || name.len() > 40 || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let path = asks().join(format!("{name}.json"));
    let small = std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= LARGEST);
    let text = small.then(|| std::fs::read(&path).ok()).flatten();
    let _ = std::fs::remove_file(&path);
    serde_json::from_slice::<Ask>(&text?).ok()?.clean()
}

/// A folder only this user can look into.
pub fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_read_once_and_only_web_links_survive() {
        let ask = Ask {
            kind: Kind::Media,
            page: "https://a.example/v".into(),
            thumbnail: Some("file:///etc/passwd".into()),
            seconds: Some(f64::NAN),
            media: ["https://a.example/1.mp4", "blob:x", "-o/x"]
                .map(|u| Media { url: u.into(), cookie: Some("a=1".into()) })
                .to_vec(),
            ..Default::default()
        };
        // NaN can't be written as a number: it comes back as nothing.
        let link = leave(&ask).unwrap();
        assert!(is_ask(&link) && !is_ask("quicktube://open?url=x"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let f = asks().join(format!("{}.json", link.rsplit('/').next().unwrap()));
            assert_eq!(std::fs::metadata(f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let got = receive(&link).unwrap();
        assert_eq!((got.media.len(), got.thumbnail, got.seconds), (1, None, None));
        assert_eq!(receive(&link), None);
    }

    #[test]
    fn made_up_links_name_no_file() {
        for l in ["quicktube://browser/", "quicktube://browser/../window", "quicktube://browser/a%2f", "https://x"] {
            assert_eq!(receive(l), None, "{l}");
        }
        let empty = Ask { kind: Kind::All, page: "https://a.example/".into(), ..Default::default() };
        assert_eq!(empty.clone().clean(), None);
        assert_eq!(Ask { kind: Kind::Page, page: "javascript:1".into(), ..empty }.clean(), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_web_view_is_told_apart() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let run = |script: &str| {
            let p = d.path().join(format!("p{}", script.len()));
            std::fs::write(&p, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
            open_with(&p, Some("https://a.example/"), true)
        };
        assert_eq!(run("echo ready"), Ok(()));
        assert_eq!(run("exit 3"), Err(Problem::NoWebView));
        assert_eq!(run("exit 127"), Err(Problem::NoWebView));
        assert_eq!(run("exit  1"), Err(Problem::Failed));
    }
}
