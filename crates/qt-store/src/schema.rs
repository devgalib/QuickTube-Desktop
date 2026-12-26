//! Tables with the old app's names and columns, made by numbered migrations.
use crate::{Error, Result};
use rusqlite::Connection;

const MIGRATIONS: &[&str] = &[
    // 1: everything the old app has at its version 11.
    r#"
CREATE TABLE downloads(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, title TEXT NOT NULL, pageUrl TEXT, sourceHost TEXT,
  thumbnail TEXT, url TEXT NOT NULL, audioUrl TEXT, filePath TEXT NOT NULL, mimeType TEXT NOT NULL, type TEXT NOT NULL,
  quality TEXT, totalBytes INTEGER NOT NULL, downloadedBytes INTEGER NOT NULL, audioTotalBytes INTEGER NOT NULL,
  audioDownloadedBytes INTEGER NOT NULL, status TEXT NOT NULL, error TEXT, durationSec INTEGER NOT NULL,
  createdAt INTEGER NOT NULL, completedAt INTEGER NOT NULL, inVault INTEGER NOT NULL, deletedAt INTEGER NOT NULL,
  lastPlayedPositionMs INTEGER NOT NULL, headers TEXT, protocol TEXT NOT NULL DEFAULT 'HTTP',
  extractAudio INTEGER NOT NULL DEFAULT 0, clipStartMs INTEGER NOT NULL DEFAULT 0, clipEndMs INTEGER NOT NULL DEFAULT 0,
  slideImages TEXT, startAfter INTEGER NOT NULL DEFAULT 0, wifiOnly INTEGER NOT NULL DEFAULT 0, extras TEXT);
CREATE INDEX index_downloads_status ON downloads(status);
CREATE INDEX index_downloads_deletedAt ON downloads(deletedAt);
CREATE TABLE bulk_jobs(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, name TEXT NOT NULL, folder TEXT NOT NULL,
  createdAt INTEGER NOT NULL, quality TEXT NOT NULL DEFAULT 'P720');
CREATE TABLE bulk_items(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, jobId INTEGER NOT NULL, position INTEGER NOT NULL,
  link TEXT NOT NULL, title TEXT, status TEXT NOT NULL, message TEXT, downloadId INTEGER NOT NULL);
CREATE INDEX index_bulk_items_jobId ON bulk_items(jobId);
CREATE TABLE local_playlists(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, name TEXT NOT NULL, isMusic INTEGER NOT NULL,
  createdAt INTEGER NOT NULL, source TEXT);
CREATE TABLE local_playlist_items(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, playlistId INTEGER NOT NULL,
  position INTEGER NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, thumbnail TEXT, uploader TEXT,
  durationSec INTEGER NOT NULL, addedAt INTEGER NOT NULL);
CREATE INDEX index_local_playlist_items_playlistId ON local_playlist_items(playlistId);
CREATE TABLE sites(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, name TEXT NOT NULL, url TEXT NOT NULL,
  builtIn INTEGER NOT NULL, position INTEGER NOT NULL);
CREATE TABLE browser_history(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, title TEXT NOT NULL, url TEXT NOT NULL,
  visitedAt INTEGER NOT NULL);
CREATE INDEX index_browser_history_url ON browser_history(url);
CREATE TABLE bookmarks(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, title TEXT NOT NULL, url TEXT NOT NULL,
  createdAt INTEGER NOT NULL);
CREATE UNIQUE INDEX index_bookmarks_url ON bookmarks(url);
CREATE TABLE search_history(query TEXT PRIMARY KEY NOT NULL, searchedAt INTEGER NOT NULL);
CREATE TABLE deleted_history(id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL, title TEXT NOT NULL, pageUrl TEXT,
  url TEXT NOT NULL, thumbnail TEXT, mimeType TEXT NOT NULL, quality TEXT, sizeBytes INTEGER NOT NULL,
  durationSec INTEGER NOT NULL, deletedAt INTEGER NOT NULL);
CREATE INDEX index_deleted_history_deletedAt ON deleted_history(deletedAt);
CREATE TABLE play_history(itemKey TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, positionMs INTEGER NOT NULL,
  durationMs INTEGER NOT NULL, openedAt INTEGER NOT NULL, thumbnail TEXT, uploader TEXT);
CREATE INDEX index_play_history_openedAt ON play_history(openedAt);
CREATE TABLE saved_videos(url TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, thumbnail TEXT, uploader TEXT NOT NULL,
  durationSec INTEGER NOT NULL, savedAt INTEGER NOT NULL);
CREATE INDEX index_saved_videos_savedAt ON saved_videos(savedAt);
CREATE TABLE subscriptions(url TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, avatar TEXT, subscribedAt INTEGER NOT NULL,
  lastVideo TEXT);
INSERT INTO sites(name, url, builtIn, position) VALUES
  ('YouTube', 'quicktube://youtube', 1, 0), ('YouTube Web', 'https://www.youtube.com/', 1, 1),
  ('Instagram', 'https://www.instagram.com/', 1, 2), ('Facebook', 'https://www.facebook.com/', 1, 3),
  ('TikTok', 'https://www.tiktok.com/', 1, 4), ('Twitter/X', 'https://x.com/', 1, 5),
  ('Dailymotion', 'https://www.dailymotion.com/', 1, 6), ('Vimeo', 'https://vimeo.com/', 1, 7),
  ('SoundCloud', 'https://soundcloud.com/', 1, 8), ('Bilibili', 'https://www.bilibili.com/', 1, 9);
"#,
    // 2: finding a page's or a file's download without reading the whole table.
    "CREATE INDEX index_downloads_pageUrl ON downloads(pageUrl);
     CREATE INDEX index_downloads_filePath ON downloads(filePath);",
];

pub fn migrate(conn: &mut Connection) -> Result<()> {
    let version = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    if version > MIGRATIONS.len() {
        return Err(Error::Newer);
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_upgrades_the_one_before_and_keeps_rows() {
        for from in 0..=MIGRATIONS.len() {
            let mut c = Connection::open_in_memory().unwrap();
            for (i, sql) in MIGRATIONS.iter().enumerate().take(from) {
                c.execute_batch(sql).unwrap();
                c.pragma_update(None, "user_version", (i + 1) as i64).unwrap();
            }
            if from > 0 {
                c.execute("INSERT INTO search_history VALUES('x', 1)", []).unwrap();
            }
            migrate(&mut c).unwrap();
            migrate(&mut c).unwrap();
            let v = c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap() as usize;
            assert_eq!(v, MIGRATIONS.len());
            let n: i64 = c.query_row("SELECT COUNT(*) FROM search_history", [], |r| r.get(0)).unwrap();
            assert_eq!(n, i64::from(from > 0));
        }
    }

    #[test]
    fn a_newer_database_is_refused_not_damaged() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", 99).unwrap();
        assert!(matches!(migrate(&mut c), Err(Error::Newer)));
    }
}
