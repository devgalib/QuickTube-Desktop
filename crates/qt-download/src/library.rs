//! What happens to finished files: recycle bin, deleting for good, renaming, hiding, files deleted outside the app.
use crate::engine::{Engine, free_name};
use crate::finish::move_file;
use crate::{Error, Result};
use qt_common::{branding, dirs, sidecars, urls};
use qt_model::{ContentType, DownloadStatus, DownloadTask, now_ms};
use std::path::{Path, PathBuf};

/// Beside the files it holds, so deleting is instant on every drive. Hidden on Linux and macOS.
pub const BIN: &str = ".quicktube-bin";
pub const BIN_DAYS: i64 = 30;

impl Engine {
    /// Moves a file and the captions beside it to `dir`; its new place.
    async fn carry(&self, from: &Path, dir: &Path, stem: Option<&str>) -> Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let old = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let ext = from.extension().unwrap_or_default().to_string_lossy();
        let to = free_name(dir, stem.unwrap_or(&old), &ext, |p| {
            self.0.store.path_taken(&p.to_string_lossy()).unwrap_or(false)
        });
        let captions = sidecars::find(from);
        move_file(from, &to).await?;
        let new = to.file_stem().unwrap_or_default().to_string_lossy();
        for (_, c) in captions {
            if let Some(rest) = c.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(old.as_str())) {
                let _ = move_file(&c, &dir.join(format!("{new}{rest}"))).await;
            }
        }
        Ok(to)
    }

    /// Finished files go to the recycle bin; an unfinished download is cancelled and its parts removed.
    pub async fn delete(&self, ids: &[i64]) -> Result<()> {
        for &id in ids {
            let Some(t) = self.0.store.download(id)? else { continue };
            if t.status != DownloadStatus::Completed {
                self.cancel(id).await?;
                continue;
            }
            let file = Path::new(&t.file_path);
            let place = match file.parent() {
                // Hidden files stay hidden.
                Some(dir) if file.exists() && !t.in_vault => self.carry(file, &dir.join(BIN), None).await?,
                _ => file.into(),
            };
            self.0.store.set_place(id, &t.title, &place.to_string_lossy(), t.in_vault, now_ms())?;
        }
        Ok(())
    }

    pub async fn restore(&self, ids: &[i64]) -> Result<()> {
        for &id in ids {
            let Some(t) = self.0.store.download(id)?.filter(|t| t.deleted_at > 0) else { continue };
            let file = PathBuf::from(&t.file_path);
            let bin = file.parent().filter(|d| d.file_name().is_some_and(|n| n == BIN));
            let place = match bin.and_then(Path::parent) {
                Some(dir) if file.exists() => self.carry(&file, dir, None).await?,
                _ => file.clone(),
            };
            self.0.store.set_place(id, &t.title, &place.to_string_lossy(), t.in_vault, 0)?;
            let _ = bin.map(std::fs::remove_dir);
        }
        Ok(())
    }

    /// Files and rows; finished ones are remembered under "Deleted downloads".
    pub async fn delete_for_good(&self, ids: &[i64]) -> Result<()> {
        let mut gone = Vec::new();
        for &id in ids {
            let Some(t) = self.0.store.download(id)? else { continue };
            if t.status != DownloadStatus::Completed {
                self.cancel(id).await?;
                continue;
            }
            let file = Path::new(&t.file_path);
            for (_, c) in sidecars::find(file) {
                let _ = std::fs::remove_file(c);
            }
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            let _ = file.parent().filter(|d| d.file_name().is_some_and(|n| n == BIN)).map(std::fs::remove_dir);
            gone.push(t);
        }
        Ok(self.0.store.archive(&gone)?)
    }

    pub async fn empty_old_bin(&self) -> Result<usize> {
        let old: Vec<i64> =
            self.0.store.trash_older_than(now_ms() - BIN_DAYS * 86_400_000)?.iter().map(|t| t.id).collect();
        self.delete_for_good(&old).await?;
        Ok(old.len())
    }

    /// Files deleted outside the app become "Deleted downloads". Nothing is concluded from a folder that isn't there: its
    /// drive may be unplugged.
    pub fn archive_missing(&self) -> Result<usize> {
        let gone: Vec<DownloadTask> = self
            .0
            .store
            .downloads_by_status(&[DownloadStatus::Completed])?
            .into_iter()
            .filter(|t| {
                let p = Path::new(&t.file_path);
                !t.in_vault && p.parent().is_some_and(Path::exists) && !p.exists()
            })
            .collect();
        self.0.store.archive(&gone)?;
        Ok(gone.len())
    }

    pub async fn rename(&self, id: i64, title: &str) -> Result<()> {
        let title = urls::safe_file_name(title.trim(), 180);
        let Some(t) = self.0.store.download(id)?.filter(|t| t.status == DownloadStatus::Completed) else {
            return Ok(());
        };
        if title.is_empty() {
            return Err(Error::Broken("Type a name".into()));
        }
        let file = Path::new(&t.file_path);
        let same = file.file_stem().is_some_and(|s| s.to_string_lossy() == title);
        let place = match file.parent() {
            Some(dir) if file.exists() && !same => self.carry(file, dir, Some(&title)).await?,
            _ => file.into(),
        };
        self.0.store.set_place(id, &title, &place.to_string_lossy(), t.in_vault, t.deleted_at)?;
        Ok(())
    }

    /// Into the app's own private folder, or back to the download folder.
    pub async fn hide(&self, ids: &[i64], hide: bool) -> Result<()> {
        let dir = if hide { dirs::vault() } else { self.0.folder() };
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        if hide {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        }
        for &id in ids {
            let Some(t) =
                self.0.store.download(id)?.filter(|t| t.status == DownloadStatus::Completed && t.in_vault != hide)
            else {
                continue;
            };
            let file = Path::new(&t.file_path);
            let place = if file.exists() { self.carry(file, &dir, None).await? } else { file.into() };
            self.0.store.set_place(id, &t.title, &place.to_string_lossy(), hide, t.deleted_at)?;
        }
        Ok(())
    }

    /// Media files in the download folder the list doesn't know yet (copied there, or from the old app).
    pub fn find_files(&self) -> Result<usize> {
        let known: std::collections::HashSet<String> = self.0.store.download_paths()?.into_iter().collect();
        let mut folders = vec![(self.0.folder(), 0)];
        let mut added = 0;
        while let Some((dir, depth)) = folders.pop() {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    if depth < 3 {
                        folders.push((p, depth + 1));
                    }
                    continue;
                }
                let (Some(mime), path) = (mime_of(&name), p.to_string_lossy().into_owned()) else { continue };
                let Ok(m) = e.metadata() else { continue };
                if known.contains(&path) || m.len() == 0 {
                    continue;
                }
                let at = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or_else(now_ms, |d| d.as_millis() as i64);
                let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let (title, quality) = title_of(&stem);
                self.0.store.save_download(&DownloadTask {
                    title,
                    quality,
                    file_path: path,
                    mime_type: mime.into(),
                    content: ContentType::from_mime(mime),
                    total_bytes: m.len() as i64,
                    downloaded_bytes: m.len() as i64,
                    duration_sec: -1,
                    status: DownloadStatus::Completed,
                    created_at: at,
                    completed_at: at,
                    ..Default::default()
                })?;
                added += 1;
            }
        }
        Ok(added)
    }
}

/// "Song(720p) - QuickTube edureminder.com" → ("Song", "720p").
fn title_of(stem: &str) -> (String, Option<String>) {
    let s = stem.strip_suffix(branding::FILE_SUFFIX).unwrap_or(stem).trim();
    let q = s.strip_suffix(')').and_then(|s| s.rsplit_once('(')).filter(|(t, q)| {
        !t.trim().is_empty()
            && (q.strip_suffix('p').is_some_and(|n| n.parse::<u32>().is_ok())
                || q.split(' ').next().is_some_and(|e| mime_of(&format!("x.{}", e.to_lowercase())).is_some()))
    });
    q.map_or((s.to_string(), None), |(t, q)| (t.trim().to_string(), Some(q.to_string())))
}

pub fn mime_of(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1.to_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "flv" => "video/x-flv",
        "3gp" => "video/3gpp",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "opus" | "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles_come_back_from_file_names() {
        assert_eq!(title_of("Song(720p) - QuickTube edureminder.com"), ("Song".into(), Some("720p".into())));
        assert_eq!(
            title_of("Song (live)(M4A 128K) - QuickTube edureminder.com"),
            ("Song (live)".into(), Some("M4A 128K".into()))
        );
        assert_eq!(title_of("Holiday (2024)"), ("Holiday (2024)".into(), None));
    }
}
