//! What the computer itself does for the app: opening things, the clipboard, file dialogs, notices.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn start(program: &str, args: &[&std::ffi::OsStr]) -> bool {
    let r = Command::new(program)
        .args(args)
        .env_remove("LD_LIBRARY_PATH")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match r {
        Ok(mut c) => {
            // Waited for, so no dead process stays behind.
            std::thread::spawn(move || c.wait());
            true
        }
        Err(e) => {
            log::warn!("couldn't start {program}: {}", e.kind());
            false
        }
    }
}

/// Only web addresses; the system's own browser opens them.
pub fn open_web(url: &str) -> bool {
    qt_common::urls::is_web_link(url) && open(url.as_ref())
}
/// A file or folder, with the program the system has for it.
pub fn open_path(p: &Path) -> bool {
    p.exists() && open(p.as_os_str())
}
fn open(what: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        start("rundll32", &["url.dll,FileProtocolHandler".as_ref(), what])
    } else if cfg!(target_os = "macos") {
        start("open", &[what])
    } else {
        start("xdg-open", &[what])
    }
}

/// "file:///…" with everything special written as %xx.
pub fn file_uri(p: &Path) -> String {
    let mut out = String::from(if cfg!(windows) { "file:///" } else { "file://" });
    for b in p.to_string_lossy().replace('\\', "/").bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b':' if cfg!(windows) => out.push(':'),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

/// Opens the file manager with the file selected.
pub fn show_in_folder(p: &Path) -> bool {
    if cfg!(windows) {
        let mut a = std::ffi::OsString::from("/select,");
        a.push(p);
        return start("explorer", &[&a]);
    }
    if cfg!(target_os = "macos") {
        return start("open", &["-R".as_ref(), p.as_os_str()]);
    }
    let uri = format!("array:string:{}", file_uri(p));
    let asked = Command::new("dbus-send")
        .args(["--session", "--print-reply", "--reply-timeout=3000", "--dest=org.freedesktop.FileManager1"])
        .args(["--type=method_call", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"])
        .args([uri.as_str(), "string:"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    asked.is_ok_and(|s| s.success()) || p.parent().is_some_and(open_path)
}

pub fn copy(text: &str) -> bool {
    thread_local!(static BOARD: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) });
    // Kept open: on Linux the text is gone when its owner is.
    BOARD.with(|b| {
        let mut b = b.borrow_mut();
        if b.is_none() {
            *b = arboard::Clipboard::new().ok();
        }
        b.as_mut().is_some_and(|c| c.set_text(text).is_ok())
    })
}
pub fn clipboard() -> Option<String> {
    let t = arboard::Clipboard::new().ok()?.get_text().ok()?;
    (t.len() < 100_000).then_some(t)
}

pub async fn choose_folder(title: String, at: PathBuf) -> Option<PathBuf> {
    Some(rfd::AsyncFileDialog::new().set_title(title).set_directory(at).pick_folder().await?.path().to_path_buf())
}
pub async fn choose_files(title: String, kind: String, ends: Vec<String>) -> Vec<PathBuf> {
    let d = rfd::AsyncFileDialog::new().set_title(title).add_filter(kind, &ends);
    d.pick_files().await.unwrap_or_default().iter().map(|f| f.path().to_path_buf()).collect()
}
pub async fn save_file(title: String, name: String) -> Option<PathBuf> {
    Some(rfd::AsyncFileDialog::new().set_title(title).set_file_name(name).save_file().await?.path().to_path_buf())
}

/// A desktop notice; `clicked` runs when the user clicks it (on its own thread).
pub fn notify(title: &str, text: &str, clicked: impl FnOnce() + Send + 'static) {
    let mut n = notify_rust::Notification::new();
    n.appname("QuickTube Desktop").summary(title).body(text).icon("quicktube-desktop");
    #[cfg(all(unix, not(target_os = "macos")))]
    n.action("default", "Open").hint(notify_rust::Hint::DesktopEntry("quicktube-desktop".into()));
    std::thread::spawn(move || match n.show() {
        #[cfg(all(unix, not(target_os = "macos")))]
        Ok(h) => h.wait_for_action(|a| {
            if a == "default" {
                clicked();
            }
        }),
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        Ok(_) => drop(clicked),
        Err(e) => log::info!("no notices here: {e}"),
    });
}

/// Whether the desktop asks for less motion.
pub fn wants_calm() -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        return false;
    }
    let said = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    said("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]) == "false"
        || said("kreadconfig6", &["--file", "kdeglobals", "--group", "KDE", "--key", "AnimationDurationFactor"]) == "0"
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn file_addresses_are_escaped() {
        assert_eq!(super::file_uri("/a b/ক,1.mp4".as_ref()), "file:///a%20b/%E0%A6%95%2C1.mp4");
    }
}
