//! Takes the old app's data over. Its files are only read, and the database only from a copy.
use crate::{Result, Store, Topic};
use rusqlite::{Connection, types::Value};
use std::path::{Path, PathBuf};

const TABLES: &[&str] = &[
    "downloads",
    "bulk_jobs",
    "bulk_items",
    "local_playlists",
    "local_playlist_items",
    "sites",
    "browser_history",
    "bookmarks",
    "search_history",
    "deleted_history",
    "play_history",
    "saved_videos",
    "subscriptions",
];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportSummary {
    pub downloads: usize,
    pub playlists: usize,
    pub history: usize,
    pub subscriptions: usize,
    pub saved: usize,
}

/// The old app's database, when there is one.
pub fn old_app_database() -> Option<PathBuf> {
    Some(qt_common::dirs::old_app_data().join("quicktube.db")).filter(|p| p.is_file())
}

fn columns(c: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    c.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?.query_map([], |r| r.get(0))?.collect()
}

impl Store {
    /// Copies every row that isn't here yet. Row 7 of the old app becomes row -7 here: links between rows hold, a
    /// second time brings nothing twice, and nothing meets what this app has made itself (its rows count up from 1).
    pub fn import_old(&self, old: &Path) -> Result<ImportSummary> {
        let tmp = tempfile::tempdir()?;
        let copy = tmp.path().join("old.db");
        std::fs::copy(old, &copy)?;
        // Recent writes may still be in the write-ahead log.
        let wal = PathBuf::from(format!("{}-wal", old.display()));
        if wal.is_file() {
            std::fs::copy(&wal, tmp.path().join("old.db-wal"))?;
        }
        let src = Connection::open(&copy)?;
        let mut sum = ImportSummary::default();
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            for t in TABLES {
                let ours = columns(&tx, t)?;
                let cols: Vec<String> = columns(&src, t)?.into_iter().filter(|c| ours.contains(c)).collect();
                if cols.is_empty() {
                    continue;
                }
                if *t == "sites" {
                    tx.execute("DELETE FROM sites WHERE builtIn = 1", [])?;
                }
                let list = cols.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(",");
                let filter = if *t == "downloads" {
                    " WHERE status = 'COMPLETED' AND deletedAt = 0 AND inVault = 0"
                } else {
                    ""
                };
                let ids = ["id", "jobId", "playlistId", "downloadId"];
                let from = cols
                    .iter()
                    .map(|c| if ids.contains(&c.as_str()) { format!("-\"{c}\"") } else { format!("\"{c}\"") })
                    .collect::<Vec<_>>()
                    .join(",");
                let mut read = src.prepare(&format!("SELECT {from} FROM {t}{filter}"))?;
                let mut write =
                    tx.prepare(&format!("INSERT OR IGNORE INTO {t}({list}) VALUES({})", crate::marks(cols.len())))?;
                let mut rows = read.query([])?;
                let mut n = 0;
                while let Some(r) = rows.next()? {
                    let vals: Vec<Value> = (0..cols.len()).map(|i| r.get(i)).collect::<rusqlite::Result<_>>()?;
                    n += write.execute(rusqlite::params_from_iter(vals))?;
                }
                match *t {
                    // A file this app found in the folder by itself is there already.
                    "downloads" => {
                        let twice = tx.execute(
                            "DELETE FROM downloads WHERE id < 0 AND filePath IN (SELECT filePath FROM downloads WHERE id > 0)",
                            [],
                        )?;
                        sum.downloads = n.saturating_sub(twice);
                    }
                    "local_playlists" => sum.playlists = n,
                    "play_history" => sum.history = n,
                    "subscriptions" => sum.subscriptions = n,
                    "saved_videos" => sum.saved = n,
                    _ => {}
                }
            }
            // The old extras column has another form; those files are finished, so it is not needed.
            tx.execute("UPDATE downloads SET extras = NULL WHERE extras LIKE 'v1%'", [])?;
            // Links that were still being looked up belong to the old app's queue.
            tx.execute("UPDATE bulk_items SET status='FAILED', message='Not finished in the old app' WHERE status IN ('PENDING','CHECKING')", [])?;
            tx.execute("DELETE FROM sites WHERE url = 'quicktube://status-saver'", [])?;
            tx.commit()?;
        }
        for t in [
            Topic::Downloads,
            Topic::Playlists,
            Topic::PlayHistory,
            Topic::Sites,
            Topic::Saved,
            Topic::Subscriptions,
            Topic::Bulk,
        ] {
            self.changed(t);
        }
        Ok(sum)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_rows_from_an_older_schema_without_writing_to_it() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("quicktube.db");
        {
            let c = Connection::open(&p).unwrap();
            // Like the old app's version 10: no `extras` column.
            c.execute_batch(
                "CREATE TABLE downloads(id INTEGER PRIMARY KEY, title TEXT, pageUrl TEXT, url TEXT, filePath TEXT, mimeType TEXT, type TEXT, \
                 totalBytes INT, downloadedBytes INT, audioTotalBytes INT, audioDownloadedBytes INT, status TEXT, durationSec INT, createdAt INT, \
                 completedAt INT, inVault INT, deletedAt INT, lastPlayedPositionMs INT, protocol TEXT NOT NULL DEFAULT 'HTTP');
                 INSERT INTO downloads VALUES(7,'Done','p','u','/f.mp4','video/mp4','VIDEO',1,1,-1,0,'COMPLETED',9,1,1,0,0,0,'HTTP');
                 INSERT INTO downloads VALUES(8,'Half','p','u','/g.mp4','video/mp4','VIDEO',1,1,-1,0,'RUNNING',9,1,1,0,0,0,'HTTP');
                 CREATE TABLE local_playlists(id INTEGER PRIMARY KEY, name TEXT, isMusic INT, createdAt INT);
                 INSERT INTO local_playlists VALUES(1,'Old list',0,1);
                 CREATE TABLE local_playlist_items(id INTEGER PRIMARY KEY, playlistId INT, position INT, url TEXT, title TEXT, durationSec INT, addedAt INT);
                 INSERT INTO local_playlist_items VALUES(1,1,0,'https://a/','A',1,1);
                 CREATE TABLE sites(id INTEGER PRIMARY KEY, name TEXT, url TEXT, builtIn INT, position INT);
                 INSERT INTO sites VALUES(1,'YouTube','quicktube://youtube',1,-1),(2,'Status Saver','quicktube://status-saver',1,4),(3,'Mine','https://m/',0,100);
                 CREATE TABLE search_history(query TEXT PRIMARY KEY, searchedAt INT); INSERT INTO search_history VALUES('q',1);",
            )
            .unwrap();
        }
        let before = std::fs::read(&p).unwrap();
        let s = Store::in_memory().unwrap();
        let own = s.create_playlist("New list", false, None).unwrap();
        assert_eq!(s.import_old(&p).unwrap().downloads, 1);
        assert_eq!(s.download(-7).unwrap().unwrap().title, "Done");
        assert_eq!(s.sites().unwrap().iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["YouTube", "Mine"]);
        assert_eq!(s.searches().unwrap().len(), 1);
        // Its list came with its video, and mine stayed empty.
        assert_eq!((s.playlist_entries(own).unwrap().len(), s.playlist_entries(-1).unwrap().len()), (0, 1));
        // Again: nothing twice, and the old file is as it was.
        assert_eq!(s.import_old(&p).unwrap().downloads, 0);
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }
}
