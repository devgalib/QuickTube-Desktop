//! One settings file, written atomically; readers get a snapshot and hear about changes.
use crate::Result;
use qt_model::AppSettings;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Clone)]
pub struct SettingsStore {
    path: Arc<PathBuf>,
    tx: Arc<watch::Sender<AppSettings>>,
    writing: Arc<Mutex<()>>,
}

impl SettingsStore {
    /// Reads the file; a missing one gives the defaults, a broken one is kept aside and replaced by the defaults.
    pub fn open(path: &Path) -> Self {
        let mut settings = match std::fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t).unwrap_or_else(|e| {
                log::warn!("settings file not readable, using defaults: {e}");
                let _ = std::fs::rename(path, path.with_extension("broken.json"));
                AppSettings::default()
            }),
            Err(_) => AppSettings::default(),
        };
        // "About 720p" of the first versions.
        if settings.default_quality == "ASK" {
            settings.default_quality = AppSettings::default().default_quality;
        }
        Self { path: Arc::new(path.to_path_buf()), tx: Arc::new(watch::channel(settings).0), writing: Arc::default() }
    }

    pub fn get(&self) -> AppSettings {
        self.tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<AppSettings> {
        self.tx.subscribe()
    }

    /// Changes the settings in memory at once; call [`Self::save`] off the UI thread to write them.
    pub fn update(&self, change: impl FnOnce(&mut AppSettings)) {
        self.tx.send_if_modified(|s| {
            let before = s.clone();
            change(s);
            *s != before
        });
    }

    pub fn save(&self) -> Result<()> {
        let _one = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let text = serde_json::to_vec_pretty(&*self.tx.borrow())?;
        write_atomic(&self.path, &text)
    }
}

/// Writes a private file beside `path` and swaps it in, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    f.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saves_loads_and_survives_a_broken_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a/settings.json");
        let s = SettingsStore::open(&p);
        let mut rx = s.subscribe();
        s.update(|s| s.max_tasks = 7);
        assert!(rx.has_changed().unwrap());
        rx.mark_unchanged();
        s.update(|s| s.max_tasks = 7);
        assert!(!rx.has_changed().unwrap());
        s.save().unwrap();
        assert_eq!(SettingsStore::open(&p).get().max_tasks, 7);
        std::fs::write(&p, "{broken").unwrap();
        assert_eq!(SettingsStore::open(&p).get(), AppSettings::default());
        assert!(d.path().join("a/settings.broken.json").exists());
    }
}
