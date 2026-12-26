//! Where the app keeps its files. A new folder name, so it can live beside the old app.
use std::path::{Path, PathBuf};

const FOLDER: &str = "QuickTube-rs";

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn home() -> PathBuf {
    env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_else(std::env::temp_dir)
}

/// Unfinished builds never touch the user's own files: without folders of their own they use the project's `.dev`.
fn dev_dir(var: &str, name: &str) -> Option<PathBuf> {
    // A release build doesn't even hold the folder's name.
    #[cfg(debug_assertions)]
    let project = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    #[cfg(not(debug_assertions))]
    let project = "";
    let project = Path::new(project);
    (cfg!(debug_assertions) && env_dir(var).is_none() && project.is_dir()).then(|| project.join(".dev").join(name))
}

fn data_base() -> PathBuf {
    if let Some(d) = dev_dir("XDG_DATA_HOME", "data") {
        d
    } else if cfg!(windows) {
        env_dir("APPDATA").unwrap_or_else(|| home().join("AppData/Roaming"))
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support")
    } else {
        env_dir("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local/share"))
    }
}

/// Database, settings, tools, vault.
pub fn data() -> PathBuf {
    data_base().join(FOLDER)
}

/// The old app's data folder; only ever read, from a copy.
pub fn old_app_data() -> PathBuf {
    data_base().join("QuickTube")
}

pub fn cache() -> PathBuf {
    let base = if let Some(d) = dev_dir("XDG_CACHE_HOME", "cache") {
        d
    } else if cfg!(windows) {
        env_dir("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData/Local"))
    } else if cfg!(target_os = "macos") {
        home().join("Library/Caches")
    } else {
        env_dir("XDG_CACHE_HOME").unwrap_or_else(|| home().join(".cache"))
    };
    base.join(FOLDER)
}

/// Download parts while they are fetched and merged.
pub fn parts() -> PathBuf {
    data().join("parts")
}
pub fn bin() -> PathBuf {
    data().join("bin")
}
pub fn vault() -> PathBuf {
    data().join("vault")
}
pub fn trash() -> PathBuf {
    data().join("trash")
}

/// The default download folder: the system's Downloads + QuickTube (`QT_DOWNLOAD_DIR` overrides it).
pub fn downloads() -> PathBuf {
    env_dir("QT_DOWNLOAD_DIR")
        .or_else(|| dev_dir("QT_DOWNLOAD_DIR", "downloads"))
        .unwrap_or_else(|| user_dir("DOWNLOAD", "Downloads").join("QuickTube"))
}

/// One of the user's folders. Linux desktops may move and translate them; user-dirs.dirs says where.
pub fn user_dir(key: &str, fallback: &str) -> PathBuf {
    if cfg!(target_os = "linux") {
        let conf = env_dir("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join("user-dirs.dirs");
        let found = std::fs::read_to_string(conf).ok().and_then(|t| parse_user_dir(&t, key, &home()));
        if let Some(p) = found.filter(|p| p.is_dir()) {
            return p;
        }
    }
    home().join(fallback)
}

fn parse_user_dir(conf: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let prefix = format!("XDG_{key}_DIR=");
    let value = conf.lines().find_map(|l| l.trim().strip_prefix(&prefix))?.trim_matches('"');
    Some(match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    })
}

/// A program the app runs: beside the app, in its `bin` folder, then on PATH.
pub fn find_tool(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let path = std::env::var_os("PATH").unwrap_or_default();
    beside
        .into_iter()
        .flat_map(|d| [d.join("tools"), d])
        .chain([bin()])
        .chain(std::env::split_paths(&path))
        .map(|d| d.join(&exe))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    p.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_moved_and_translated_folders() {
        let conf =
            "# x\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOWNLOAD_DIR=\"$HOME/ডাউনলোড\"\nXDG_MUSIC_DIR=\"/mnt/music\"\n";
        let h = Path::new("/home/u");
        assert_eq!(parse_user_dir(conf, "DOWNLOAD", h), Some(PathBuf::from("/home/u/ডাউনলোড")));
        assert_eq!(parse_user_dir(conf, "MUSIC", h), Some(PathBuf::from("/mnt/music")));
        assert_eq!(parse_user_dir(conf, "VIDEOS", h), None);
    }
}
