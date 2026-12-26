use crate::{Result, Store, Topic, marks};
use qt_model::{ContentType, DeletedDownload, DownloadStatus, DownloadTask, StreamProtocol, now_ms};
use rusqlite::{OptionalExtension, Row, params, params_from_iter};
use std::collections::BTreeMap;

const COLS: &str = "id,title,pageUrl,sourceHost,thumbnail,url,audioUrl,filePath,mimeType,type,quality,totalBytes,downloadedBytes,\
audioTotalBytes,audioDownloadedBytes,status,error,durationSec,createdAt,completedAt,inVault,deletedAt,lastPlayedPositionMs,headers,\
protocol,extractAudio,clipStartMs,clipEndMs,slideImages,startAfter,wifiOnly,extras";

pub(crate) fn task(r: &Row) -> rusqlite::Result<DownloadTask> {
    let text = |i: usize| r.get::<_, Option<String>>(i);
    let headers: BTreeMap<String, String> = text(23)?.and_then(|h| serde_json::from_str(&h).ok()).unwrap_or_default();
    Ok(DownloadTask {
        id: r.get(0)?,
        title: r.get(1)?,
        page_url: r.get(2)?,
        source_host: r.get(3)?,
        thumbnail: r.get(4)?,
        url: r.get(5)?,
        audio_url: r.get(6)?,
        file_path: r.get(7)?,
        mime_type: r.get(8)?,
        content: ContentType::from_name(&r.get::<_, String>(9)?),
        quality: r.get(10)?,
        total_bytes: r.get(11)?,
        downloaded_bytes: r.get(12)?,
        audio_total_bytes: r.get(13)?,
        audio_downloaded_bytes: r.get(14)?,
        status: DownloadStatus::from_name(&r.get::<_, String>(15)?),
        error: r.get(16)?,
        duration_sec: r.get(17)?,
        created_at: r.get(18)?,
        completed_at: r.get(19)?,
        in_vault: r.get(20)?,
        deleted_at: r.get(21)?,
        last_played_position_ms: r.get(22)?,
        headers: headers.into_iter().collect(),
        protocol: StreamProtocol::from_name(&r.get::<_, String>(24)?),
        extract_audio: r.get(25)?,
        clip_start_ms: r.get(26)?,
        clip_end_ms: r.get(27)?,
        slide_images: text(28)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(),
        start_after: r.get(29)?,
        wifi_only: r.get(30)?,
        extras: text(31)?.and_then(|s| serde_json::from_str(&s).ok()),
    })
}

/// What tells two downloads of one video apart from downloads of two videos.
#[derive(Debug, Default)]
pub struct SameAs<'a> {
    pub page: Option<&'a str>,
    pub title: Option<&'a str>,
    pub host: Option<&'a str>,
    pub quality: Option<&'a str>,
    /// The media file's address without its query.
    pub file: Option<&'a str>,
}

impl Store {
    /// Inserts a new row (id 0) or replaces an existing one; returns its id.
    pub fn save_download(&self, t: &DownloadTask) -> Result<i64> {
        let headers: BTreeMap<&str, &str> = t.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let headers = if headers.is_empty() { None } else { Some(serde_json::to_string(&headers)?) };
        let slides = if t.slide_images.is_empty() { None } else { Some(serde_json::to_string(&t.slide_images)?) };
        let extras = t.extras.as_ref().map(serde_json::to_string).transpose()?;
        let id = {
            let db = self.db();
            db.prepare_cached(&format!("INSERT OR REPLACE INTO downloads({COLS}) VALUES({})", marks(32)))?.execute(
                params![
                    (t.id != 0).then_some(t.id),
                    t.title,
                    t.page_url,
                    t.source_host,
                    t.thumbnail,
                    t.url,
                    t.audio_url,
                    t.file_path,
                    t.mime_type,
                    t.content.name(),
                    t.quality,
                    t.total_bytes,
                    t.downloaded_bytes,
                    t.audio_total_bytes,
                    t.audio_downloaded_bytes,
                    t.status.name(),
                    t.error,
                    t.duration_sec,
                    t.created_at,
                    t.completed_at,
                    t.in_vault,
                    t.deleted_at,
                    t.last_played_position_ms,
                    headers,
                    t.protocol.name(),
                    t.extract_audio,
                    t.clip_start_ms,
                    t.clip_end_ms,
                    slides,
                    t.start_after,
                    t.wifi_only,
                    extras
                ],
            )?;
            if t.id != 0 { t.id } else { db.last_insert_rowid() }
        };
        self.changed(Topic::Downloads);
        Ok(id)
    }

    fn tasks(&self, rest: &str, p: impl rusqlite::Params) -> Result<Vec<DownloadTask>> {
        let db = self.db();
        let mut s = db.prepare_cached(&format!("SELECT {COLS} FROM downloads {rest}"))?;
        Ok(s.query_map(p, task)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn downloads(&self) -> Result<Vec<DownloadTask>> {
        self.tasks("WHERE deletedAt = 0 ORDER BY createdAt DESC, id DESC", [])
    }
    pub fn trash(&self) -> Result<Vec<DownloadTask>> {
        self.tasks("WHERE deletedAt > 0 ORDER BY deletedAt DESC", [])
    }
    pub fn trash_older_than(&self, before: i64) -> Result<Vec<DownloadTask>> {
        self.tasks("WHERE deletedAt > 0 AND deletedAt < ?", [before])
    }
    pub fn download(&self, id: i64) -> Result<Option<DownloadTask>> {
        Ok(self.tasks("WHERE id = ?", [id])?.pop())
    }
    pub fn downloads_by_status(&self, statuses: &[DownloadStatus]) -> Result<Vec<DownloadTask>> {
        let q = format!("WHERE status IN ({}) AND deletedAt = 0 ORDER BY createdAt, id", marks(statuses.len()));
        self.tasks(&q, params_from_iter(statuses.iter().map(|s| s.name())))
    }
    pub fn download_paths(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut s = db.prepare_cached("SELECT filePath FROM downloads")?;
        Ok(s.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn path_taken(&self, path: &str) -> Result<bool> {
        Ok(self.db().prepare_cached("SELECT 1 FROM downloads WHERE filePath = ?")?.exists([path])?)
    }

    /// An earlier download of the same video in the same quality (the recycle bin doesn't count).
    pub fn find_same(&self, s: &SameAs) -> Result<Option<DownloadTask>> {
        Ok(self
            .tasks(
                "WHERE deletedAt = 0 AND quality IS ?4 AND ((?1 IS NOT NULL AND pageUrl = ?1) OR (?2 IS NOT NULL AND title = ?2 \
                 AND sourceHost IS ?3) OR (?5 IS NOT NULL AND substr(url, 1, length(?5)) = ?5)) ORDER BY id DESC LIMIT 1",
                params![s.page, s.title, s.host, s.quality, s.file],
            )?
            .pop())
    }

    pub fn set_status(&self, id: i64, status: DownloadStatus, error: Option<&str>) -> Result<()> {
        self.db().prepare_cached("UPDATE downloads SET status = ?, error = ? WHERE id = ?")?.execute(params![
            status.name(),
            error,
            id
        ])?;
        self.changed(Topic::Downloads);
        Ok(())
    }

    /// Changes the status only when it is still one of `from`, so a pause can't be overwritten by a finishing task.
    pub fn move_status(&self, id: i64, from: &[DownloadStatus], to: DownloadStatus) -> Result<bool> {
        let q =
            format!("UPDATE downloads SET status = ?, error = NULL WHERE id = ? AND status IN ({})", marks(from.len()));
        let mut p: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(to.name()), Box::new(id)];
        p.extend(from.iter().map(|s| Box::new(s.name()) as Box<dyn rusqlite::ToSql>));
        let n = self.db().execute(&q, params_from_iter(p.iter()))?;
        if n > 0 {
            self.changed(Topic::Downloads);
        }
        Ok(n > 0)
    }

    pub fn set_transfer(&self, id: i64, video: i64, audio: i64, video_total: i64, audio_total: i64) -> Result<()> {
        self.db()
            .prepare_cached("UPDATE downloads SET downloadedBytes=?, audioDownloadedBytes=?, totalBytes=?, audioTotalBytes=? WHERE id=?")?
            .execute([video, audio, video_total, audio_total, id])?;
        self.changed(Topic::Progress);
        Ok(())
    }

    /// Fresh addresses for a download whose links expired.
    pub fn set_urls(&self, id: i64, url: &str, audio: Option<&str>, protocol: StreamProtocol) -> Result<()> {
        self.db().execute(
            "UPDATE downloads SET url=?, audioUrl=?, protocol=? WHERE id=?",
            params![url, audio, protocol.name(), id],
        )?;
        Ok(())
    }

    pub fn mark_deleted(&self, ids: &[i64], at: i64) -> Result<()> {
        self.each(ids, |tx, id| tx.execute("UPDATE downloads SET deletedAt = ? WHERE id = ?", [at, id]))?;
        self.changed(Topic::Downloads);
        Ok(())
    }

    pub fn delete_downloads(&self, ids: &[i64]) -> Result<()> {
        self.each(ids, |tx, id| tx.execute("DELETE FROM downloads WHERE id = ?", [id]))?;
        self.changed(Topic::Downloads);
        Ok(())
    }

    pub(crate) fn each(
        &self,
        ids: &[i64],
        f: impl Fn(&rusqlite::Transaction, i64) -> rusqlite::Result<usize>,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for id in ids {
            f(&tx, *id)?;
        }
        Ok(tx.commit()?)
    }

    pub fn deleted_history(&self) -> Result<Vec<DeletedDownload>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT id,title,pageUrl,url,thumbnail,mimeType,quality,sizeBytes,durationSec,deletedAt FROM deleted_history ORDER BY deletedAt DESC, id DESC",
        )?;
        let rows = s.query_map([], |r| {
            Ok(DeletedDownload {
                id: r.get(0)?,
                title: r.get(1)?,
                page_url: r.get(2)?,
                url: r.get(3)?,
                thumbnail: r.get(4)?,
                mime_type: r.get(5)?,
                quality: r.get(6)?,
                size_bytes: r.get(7)?,
                duration_sec: r.get(8)?,
                deleted_at: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Moves finished rows into "Deleted downloads" (unfinished ones are just forgotten).
    pub fn archive(&self, tasks: &[DownloadTask]) -> Result<()> {
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            let now = now_ms();
            for t in tasks {
                if t.status == DownloadStatus::Completed {
                    tx.execute(
                        "INSERT INTO deleted_history(title,pageUrl,url,thumbnail,mimeType,quality,sizeBytes,durationSec,deletedAt) VALUES(?,?,?,?,?,?,?,?,?)",
                        params![t.title, t.page_url, t.url, t.thumbnail, t.mime_type, t.quality, t.total_bytes, t.duration_sec, now],
                    )?;
                }
                tx.execute("DELETE FROM downloads WHERE id = ?", [t.id])?;
            }
            tx.commit()?;
        }
        self.changed(Topic::Downloads);
        self.changed(Topic::DeletedHistory);
        Ok(())
    }

    pub fn remove_deleted_history(&self, ids: &[i64]) -> Result<()> {
        self.each(ids, |tx, id| tx.execute("DELETE FROM deleted_history WHERE id = ?", [id]))?;
        self.changed(Topic::DeletedHistory);
        Ok(())
    }

    pub fn clear_deleted_history(&self) -> Result<()> {
        self.db().execute("DELETE FROM deleted_history", [])?;
        self.changed(Topic::DeletedHistory);
        Ok(())
    }

    /// Small values kept between runs (ETags, last checks).
    pub fn flag(&self, key: &str) -> Result<Option<String>> {
        let db = self.db();
        db.execute("CREATE TABLE IF NOT EXISTS flags(name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)", [])?;
        Ok(db.query_row("SELECT value FROM flags WHERE name = ?", [key], |r| r.get(0)).optional()?)
    }
    pub fn set_flag(&self, key: &str, value: &str) -> Result<()> {
        let db = self.db();
        db.execute("CREATE TABLE IF NOT EXISTS flags(name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)", [])?;
        db.execute("INSERT OR REPLACE INTO flags VALUES(?, ?)", [key, value])?;
        Ok(())
    }
}

impl Store {
    /// The finished file's place and size, unless it was paused or deleted in the meantime.
    pub fn complete(&self, id: i64, path: &str, size: i64, at: i64) -> Result<bool> {
        let n = self.db().execute(
            "UPDATE downloads SET status='COMPLETED', error=NULL, filePath=?1, totalBytes=?2, downloadedBytes=?2, audioTotalBytes=0, \
             audioDownloadedBytes=0, completedAt=?3 WHERE id=?4 AND deletedAt=0 AND status IN ('RUNNING','MERGING')",
            params![path, size, at, id],
        )?;
        self.changed(Topic::Downloads);
        Ok(n > 0)
    }

    /// After a file was moved, renamed or hidden.
    pub fn set_place(&self, id: i64, title: &str, path: &str, in_vault: bool, deleted_at: i64) -> Result<()> {
        self.db().execute(
            "UPDATE downloads SET title=?, filePath=?, inVault=?, deletedAt=? WHERE id=?",
            params![title, path, in_vault, deleted_at, id],
        )?;
        self.changed(Topic::Downloads);
        Ok(())
    }

    pub fn set_position(&self, id: i64, ms: i64) -> Result<()> {
        self.db().prepare_cached("UPDATE downloads SET lastPlayedPositionMs=? WHERE id=?")?.execute([ms, id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qt_model::{DownloadExtras, ExtraAudio};

    fn sample(title: &str) -> DownloadTask {
        DownloadTask {
            title: title.into(),
            page_url: Some(format!("https://x.y/{title}")),
            source_host: Some("x.y".into()),
            url: format!("https://cdn/{title}.mp4?token=1"),
            file_path: format!("/d/{title}.mp4"),
            mime_type: "video/mp4".into(),
            content: ContentType::Video,
            quality: Some("720p".into()),
            total_bytes: 10,
            audio_total_bytes: -1,
            duration_sec: -1,
            created_at: 5,
            headers: vec![("Cookie".into(), "a=1".into()), ("Referer".into(), "https://x.y/".into())],
            slide_images: vec!["https://i/1".into()],
            extras: Some(DownloadExtras {
                main_language: Some("en".into()),
                audio: vec![ExtraAudio {
                    url: "u".into(), language: "bn".into(), label: "বাংলা".into(), size_bytes: 3
                }],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn rows_round_trip() {
        let s = Store::in_memory().unwrap();
        let mut t = sample("a");
        t.id = s.save_download(&t).unwrap();
        assert_eq!(s.download(t.id).unwrap().unwrap(), t);
        t.status = DownloadStatus::Completed;
        s.save_download(&t).unwrap();
        assert_eq!(s.downloads().unwrap(), [t.clone()]);
        assert!(s.path_taken("/d/a.mp4").unwrap() && !s.path_taken("/d/b.mp4").unwrap());
    }

    #[test]
    fn same_video_is_found_by_page_title_or_file() {
        let s = Store::in_memory().unwrap();
        let id = s.save_download(&sample("a")).unwrap();
        let q = Some("720p");
        let found = |x: SameAs| s.find_same(&x).unwrap().map(|t| t.id);
        assert_eq!(found(SameAs { page: Some("https://x.y/a"), quality: q, ..Default::default() }), Some(id));
        assert_eq!(found(SameAs { title: Some("a"), host: Some("x.y"), quality: q, ..Default::default() }), Some(id));
        assert_eq!(found(SameAs { file: Some("https://cdn/a.mp4"), quality: q, ..Default::default() }), Some(id));
        assert_eq!(found(SameAs { page: Some("https://x.y/a"), quality: Some("360p"), ..Default::default() }), None);
        assert_eq!(found(SameAs { title: Some("a"), host: Some("other"), quality: q, ..Default::default() }), None);
        s.mark_deleted(&[id], 9).unwrap();
        assert_eq!(found(SameAs { page: Some("https://x.y/a"), quality: q, ..Default::default() }), None);
        assert_eq!(s.trash().unwrap().len(), 1);
    }

    #[test]
    fn a_pause_is_not_overwritten() {
        let s = Store::in_memory().unwrap();
        let id = s.save_download(&sample("a")).unwrap();
        assert!(s.move_status(id, &[DownloadStatus::Queued], DownloadStatus::Running).unwrap());
        s.set_status(id, DownloadStatus::Paused, None).unwrap();
        assert!(!s.move_status(id, &[DownloadStatus::Running], DownloadStatus::Merging).unwrap());
        assert_eq!(s.downloads_by_status(&[DownloadStatus::Paused]).unwrap().len(), 1);
    }

    #[test]
    fn archive_remembers_only_finished_downloads() {
        let s = Store::in_memory().unwrap();
        for (n, st) in [("a", DownloadStatus::Completed), ("b", DownloadStatus::Failed)] {
            s.save_download(&DownloadTask { status: st, ..sample(n) }).unwrap();
        }
        s.archive(&s.downloads().unwrap()).unwrap();
        assert!(s.downloads().unwrap().is_empty());
        let h = s.deleted_history().unwrap();
        assert_eq!(h.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["a"]);
    }
}
