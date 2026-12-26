//! Playlists, history, watch later, subscriptions, sites, bookmarks, searches.
use crate::{Result, Store, Topic, marks};
use qt_model::*;
use rusqlite::{OptionalExtension, params, params_from_iter};

/// Rows kept in the watch history.
pub const MAX_HISTORY: i64 = 300;

impl Store {
    // ---- playlists ----
    pub fn playlists(&self) -> Result<Vec<LocalPlaylist>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT p.id,p.name,p.isMusic,p.createdAt,p.source,(SELECT COUNT(*) FROM local_playlist_items i WHERE i.playlistId=p.id) \
             FROM local_playlists p ORDER BY p.createdAt DESC, p.id DESC",
        )?;
        let mut lists: Vec<LocalPlaylist> = s
            .query_map([], |r| {
                Ok(LocalPlaylist {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    is_music: r.get(2)?,
                    created_at: r.get(3)?,
                    source: r.get(4)?,
                    count: r.get(5)?,
                    covers: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut c = db.prepare_cached(
            "SELECT thumbnail FROM local_playlist_items WHERE playlistId=? AND thumbnail IS NOT NULL ORDER BY position LIMIT 4",
        )?;
        for l in &mut lists {
            l.covers = c.query_map([l.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        Ok(lists)
    }

    pub fn playlist_entries(&self, id: i64) -> Result<Vec<LocalPlaylistEntry>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT id,url,title,thumbnail,uploader,durationSec FROM local_playlist_items WHERE playlistId=? ORDER BY position, id",
        )?;
        let rows = s.query_map([id], |r| {
            Ok(LocalPlaylistEntry {
                id: r.get(0)?,
                item: MediaItem {
                    url: r.get(1)?,
                    title: r.get(2)?,
                    thumbnail: r.get(3)?,
                    uploader: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    duration_sec: r.get(5)?,
                    ..Default::default()
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_playlist(&self, name: &str, is_music: bool, source: Option<&str>) -> Result<i64> {
        self.create_playlist_at(name, is_music, source, now_ms())
    }

    pub(crate) fn create_playlist_at(&self, name: &str, is_music: bool, source: Option<&str>, at: i64) -> Result<i64> {
        let name = match name.trim() {
            "" if is_music => "My songs",
            "" => "My videos",
            n => n,
        };
        let id = {
            let db = self.db();
            db.execute(
                "INSERT INTO local_playlists(name,isMusic,createdAt,source) VALUES(?,?,?,?)",
                params![name, is_music, at, source],
            )?;
            db.last_insert_rowid()
        };
        self.changed(Topic::Playlists);
        Ok(id)
    }

    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<()> {
        if !name.trim().is_empty() {
            self.db().execute("UPDATE local_playlists SET name=? WHERE id=?", params![name.trim(), id])?;
            self.changed(Topic::Playlists);
        }
        Ok(())
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute("DELETE FROM local_playlist_items WHERE playlistId=?", [id])?;
            tx.execute("DELETE FROM local_playlists WHERE id=?", [id])?;
            tx.commit()?;
        }
        self.changed(Topic::Playlists);
        Ok(())
    }

    /// Adds what isn't there yet; returns how many were new.
    pub fn add_to_playlist(&self, id: i64, items: &[MediaItem]) -> Result<usize> {
        let mut added = 0;
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            for i in items {
                added += tx.execute(
                    "INSERT INTO local_playlist_items(playlistId,position,url,title,thumbnail,uploader,durationSec,addedAt) \
                     SELECT ?1,(SELECT COALESCE(MAX(position),-1)+1 FROM local_playlist_items WHERE playlistId=?1),?2,?3,?4,?5,?6,?7 \
                     WHERE NOT EXISTS(SELECT 1 FROM local_playlist_items WHERE playlistId=?1 AND url=?2)",
                    params![id, i.url, i.title, i.thumbnail, (!i.uploader.is_empty()).then_some(&i.uploader), i.duration_sec, now_ms()],
                )?;
            }
            tx.commit()?;
        }
        self.changed(Topic::Playlists);
        Ok(added)
    }

    pub fn remove_playlist_entries(&self, entries: &[i64]) -> Result<()> {
        self.each(entries, |tx, id| tx.execute("DELETE FROM local_playlist_items WHERE id=?", [id]))?;
        self.changed(Topic::Playlists);
        Ok(())
    }

    /// Puts the entry at place `to` (0 = first).
    pub fn move_playlist_entry(&self, playlist: i64, entry: i64, to: usize) -> Result<()> {
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            let mut ids: Vec<i64> = tx
                .prepare("SELECT id FROM local_playlist_items WHERE playlistId=? ORDER BY position, id")?
                .query_map([playlist], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            if let Some(from) = ids.iter().position(|i| *i == entry) {
                let e = ids.remove(from);
                ids.insert(to.min(ids.len()), e);
                for (p, id) in ids.iter().enumerate() {
                    tx.execute("UPDATE local_playlist_items SET position=? WHERE id=?", params![p as i64, id])?;
                }
            }
            tx.commit()?;
        }
        self.changed(Topic::Playlists);
        Ok(())
    }

    // ---- watch history ----
    pub fn play_history(&self) -> Result<Vec<PlayHistoryEntry>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT itemKey,title,positionMs,durationMs,openedAt,thumbnail,uploader FROM play_history ORDER BY openedAt DESC",
        )?;
        let rows = s.query_map([], |r| {
            Ok(PlayHistoryEntry {
                key: r.get(0)?,
                title: r.get(1)?,
                position_ms: r.get(2)?,
                duration_ms: r.get(3)?,
                opened_at: r.get(4)?,
                thumbnail: r.get(5)?,
                uploader: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn play_position(&self, key: &str) -> Result<Option<(i64, i64)>> {
        let db = self.db();
        Ok(db
            .query_row("SELECT positionMs,durationMs FROM play_history WHERE itemKey=?", [key], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    /// Remembers where an item was left. `opened` moves it to the top; missing details keep their old values.
    pub fn save_play(&self, e: &PlayHistoryEntry, opened: bool) -> Result<()> {
        {
            let db = self.db();
            db.prepare_cached(
                "INSERT INTO play_history(itemKey,title,positionMs,durationMs,openedAt,thumbnail,uploader) VALUES(?1,?2,?3,?4,?5,?6,?7) \
                 ON CONFLICT(itemKey) DO UPDATE SET title=CASE WHEN ?2='' THEN title ELSE ?2 END, positionMs=?3, \
                 durationMs=CASE WHEN ?4>0 THEN ?4 ELSE durationMs END, openedAt=CASE WHEN ?8 THEN ?5 ELSE openedAt END, \
                 thumbnail=COALESCE(?6,thumbnail), uploader=COALESCE(NULLIF(?7,''),uploader)",
            )?
            .execute(params![e.key, e.title, e.position_ms, e.duration_ms, e.opened_at, e.thumbnail, e.uploader, opened])?;
            db.prepare_cached(
                "DELETE FROM play_history WHERE itemKey NOT IN (SELECT itemKey FROM play_history ORDER BY openedAt DESC LIMIT ?)",
            )?
            .execute([MAX_HISTORY])?;
        }
        self.changed(Topic::PlayHistory);
        Ok(())
    }

    pub fn remove_history(&self, keys: &[String]) -> Result<()> {
        self.db().execute(
            &format!("DELETE FROM play_history WHERE itemKey IN ({})", marks(keys.len())),
            params_from_iter(keys),
        )?;
        self.changed(Topic::PlayHistory);
        Ok(())
    }
    pub fn clear_history(&self) -> Result<()> {
        self.db().execute("DELETE FROM play_history", [])?;
        self.changed(Topic::PlayHistory);
        Ok(())
    }

    // ---- watch later ----
    pub fn saved(&self) -> Result<Vec<SavedVideo>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT url,title,thumbnail,uploader,durationSec,savedAt FROM saved_videos ORDER BY savedAt DESC",
        )?;
        let rows = s.query_map([], |r| {
            Ok(SavedVideo {
                url: r.get(0)?,
                title: r.get(1)?,
                thumbnail: r.get(2)?,
                uploader: r.get(3)?,
                duration_sec: r.get(4)?,
                saved_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn is_saved(&self, url: &str) -> Result<bool> {
        Ok(self.db().prepare_cached("SELECT 1 FROM saved_videos WHERE url=?")?.exists([url])?)
    }
    pub fn save_video(&self, v: &SavedVideo) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO saved_videos(url,title,thumbnail,uploader,durationSec,savedAt) VALUES(?,?,?,?,?,?)",
            params![v.url, v.title, v.thumbnail, v.uploader, v.duration_sec, v.saved_at],
        )?;
        self.changed(Topic::Saved);
        Ok(())
    }
    pub fn unsave(&self, url: &str) -> Result<()> {
        self.db().execute("DELETE FROM saved_videos WHERE url=?", [url])?;
        self.changed(Topic::Saved);
        Ok(())
    }

    // ---- subscriptions ----
    /// Followed channels; one saved under two links (its id and its @handle) is listed once, by name.
    pub fn subscriptions(&self) -> Result<Vec<Subscription>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT url,name,avatar,subscribedAt,lastVideo FROM subscriptions ORDER BY name COLLATE NOCASE",
        )?;
        let all: Vec<Subscription> = s
            .query_map([], |r| {
                Ok(Subscription {
                    url: r.get(0)?,
                    name: r.get(1)?,
                    avatar: r.get(2)?,
                    subscribed_at: r.get(3)?,
                    last_video: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut seen = std::collections::HashSet::new();
        Ok(all.into_iter().filter(|s| seen.insert(s.name.trim().to_lowercase())).collect())
    }
    pub fn subscribe_channel(&self, s: &Subscription) -> Result<()> {
        self.db().execute(
            "INSERT OR REPLACE INTO subscriptions(url,name,avatar,subscribedAt,lastVideo) VALUES(?,?,?,?,?)",
            params![s.url, s.name, s.avatar, s.subscribed_at, s.last_video],
        )?;
        self.changed(Topic::Subscriptions);
        Ok(())
    }
    /// Every link saved for this channel goes.
    pub fn unsubscribe(&self, url: &str, name: &str) -> Result<()> {
        self.db().execute(
            "DELETE FROM subscriptions WHERE url=?1 OR (?2<>'' AND lower(trim(name))=lower(trim(?2)))",
            params![url, name],
        )?;
        self.changed(Topic::Subscriptions);
        Ok(())
    }
    pub fn set_last_video(&self, url: &str, video: &str) -> Result<()> {
        self.db().execute("UPDATE subscriptions SET lastVideo=? WHERE url=?", [video, url])?;
        Ok(())
    }

    // ---- sites ----
    pub fn sites(&self) -> Result<Vec<Site>> {
        let db = self.db();
        let mut s = db.prepare_cached("SELECT id,name,url,builtIn,position FROM sites ORDER BY position, id")?;
        let rows = s.query_map([], |r| {
            Ok(Site { id: r.get(0)?, name: r.get(1)?, url: r.get(2)?, built_in: r.get(3)?, position: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    /// False when the site is already listed.
    pub fn add_site(&self, name: &str, url: &str) -> Result<bool> {
        let n = self.db().execute(
            "INSERT INTO sites(name,url,builtIn,position) SELECT ?1,?2,0,(SELECT COALESCE(MAX(position),-1)+1 FROM sites) \
             WHERE NOT EXISTS(SELECT 1 FROM sites WHERE url=?2 OR name=?1)",
            [name, url],
        )?;
        self.changed(Topic::Sites);
        Ok(n > 0)
    }
    pub fn delete_sites(&self, ids: &[i64]) -> Result<()> {
        self.each(ids, |tx, id| tx.execute("DELETE FROM sites WHERE id=?", [id]))?;
        self.changed(Topic::Sites);
        Ok(())
    }
    pub fn order_sites(&self, ids: &[i64]) -> Result<()> {
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            for (p, id) in ids.iter().enumerate() {
                tx.execute("UPDATE sites SET position=? WHERE id=?", params![p as i64, id])?;
            }
            tx.commit()?;
        }
        self.changed(Topic::Sites);
        Ok(())
    }

    // ---- browser ----
    pub fn browser_history(&self) -> Result<Vec<HistoryEntry>> {
        let db = self.db();
        let mut s = db.prepare_cached(
            "SELECT id,title,url,visitedAt FROM browser_history ORDER BY visitedAt DESC, id DESC LIMIT 500",
        )?;
        let rows = s.query_map([], |r| {
            Ok(HistoryEntry { id: r.get(0)?, title: r.get(1)?, url: r.get(2)?, visited_at: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn record_visit(&self, title: &str, url: &str) -> Result<()> {
        if !qt_common::urls::is_web_link(url) {
            return Ok(());
        }
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute("DELETE FROM browser_history WHERE url=?", [url])?;
            let title = if title.trim().is_empty() { url } else { title };
            tx.execute(
                "INSERT INTO browser_history(title,url,visitedAt) VALUES(?,?,?)",
                params![title, url, now_ms()],
            )?;
            tx.commit()?;
        }
        self.changed(Topic::BrowserHistory);
        Ok(())
    }
    pub fn delete_visit(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM browser_history WHERE id=?", [id])?;
        self.changed(Topic::BrowserHistory);
        Ok(())
    }
    pub fn clear_visits(&self) -> Result<()> {
        self.db().execute("DELETE FROM browser_history", [])?;
        self.changed(Topic::BrowserHistory);
        Ok(())
    }
    pub fn bookmarks(&self) -> Result<Vec<Bookmark>> {
        let db = self.db();
        let mut s =
            db.prepare_cached("SELECT id,title,url,createdAt FROM bookmarks ORDER BY createdAt DESC, id DESC")?;
        let rows = s.query_map([], |r| {
            Ok(Bookmark { id: r.get(0)?, title: r.get(1)?, url: r.get(2)?, created_at: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    /// Returns whether the page is bookmarked now.
    pub fn toggle_bookmark(&self, title: &str, url: &str) -> Result<bool> {
        let on = {
            let db = self.db();
            if db.execute("DELETE FROM bookmarks WHERE url=?", [url])? > 0 {
                false
            } else {
                let title = if title.trim().is_empty() { url } else { title };
                db.execute("INSERT INTO bookmarks(title,url,createdAt) VALUES(?,?,?)", params![title, url, now_ms()])?;
                true
            }
        };
        self.changed(Topic::Bookmarks);
        Ok(on)
    }

    // ---- searches ----
    pub fn searches(&self) -> Result<Vec<(String, i64)>> {
        let db = self.db();
        let mut s =
            db.prepare_cached("SELECT query,searchedAt FROM search_history ORDER BY searchedAt DESC LIMIT 20")?;
        Ok(s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn add_search(&self, query: &str, at: i64) -> Result<()> {
        if !query.trim().is_empty() {
            self.db().execute("INSERT OR REPLACE INTO search_history VALUES(?,?)", params![query.trim(), at])?;
            self.changed(Topic::Searches);
        }
        Ok(())
    }
    pub fn remove_search(&self, query: &str) -> Result<()> {
        self.db().execute("DELETE FROM search_history WHERE query=?", [query])?;
        self.changed(Topic::Searches);
        Ok(())
    }
    pub fn clear_searches(&self) -> Result<()> {
        self.db().execute("DELETE FROM search_history", [])?;
        self.changed(Topic::Searches);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(n: i32) -> MediaItem {
        MediaItem {
            url: format!("https://y/{n}"),
            title: n.to_string(),
            thumbnail: Some(format!("t{n}")),
            ..Default::default()
        }
    }

    #[test]
    fn playlists_add_once_reorder_and_show_covers() {
        let s = Store::in_memory().unwrap();
        let p = s.create_playlist("  ", true, None).unwrap();
        assert_eq!(s.add_to_playlist(p, &[v(1), v(2), v(3), v(1)]).unwrap(), 3);
        let last = s.playlist_entries(p).unwrap()[2].id;
        s.move_playlist_entry(p, last, 0).unwrap();
        let titles =
            |s: &Store| s.playlist_entries(p).unwrap().iter().map(|e| e.item.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&s), ["3", "1", "2"]);
        s.move_playlist_entry(p, last, 99).unwrap();
        assert_eq!(titles(&s), ["1", "2", "3"]);
        s.remove_playlist_entries(&[last]).unwrap();
        let l = &s.playlists().unwrap()[0];
        assert_eq!((l.name.as_str(), l.count, l.covers.len()), ("My songs", 2, 2));
        s.delete_playlist(p).unwrap();
        assert!(s.playlists().unwrap().is_empty() && s.playlist_entries(p).unwrap().is_empty());
    }

    #[test]
    fn history_keeps_details_and_the_newest_300() {
        let s = Store::in_memory().unwrap();
        let e = |k: i64, title: &str| PlayHistoryEntry {
            key: k.to_string(),
            title: title.into(),
            opened_at: k,
            ..Default::default()
        };
        s.save_play(&PlayHistoryEntry { duration_ms: 100, uploader: Some("U".into()), ..e(1, "One") }, true).unwrap();
        s.save_play(&PlayHistoryEntry { position_ms: 50, opened_at: 999, ..e(1, "") }, false).unwrap();
        let h = &s.play_history().unwrap()[0];
        assert_eq!((h.title.as_str(), h.position_ms, h.duration_ms, h.opened_at), ("One", 50, 100, 1));
        assert_eq!(h.uploader.as_deref(), Some("U"));
        for i in 2..=310 {
            s.save_play(&e(i, "x"), true).unwrap();
        }
        let all = s.play_history().unwrap();
        assert_eq!((all.len(), all[0].opened_at, all[299].opened_at), (300, 310, 11));
        s.remove_history(&["310".into(), "309".into()]).unwrap();
        assert_eq!(s.play_history().unwrap().len(), 298);
    }

    #[test]
    fn a_channel_under_two_links_counts_once() {
        let s = Store::in_memory().unwrap();
        for u in ["https://y/channel/1", "https://y/@abc"] {
            s.subscribe_channel(&Subscription {
                url: u.into(),
                name: "Abc ".into(),
                avatar: None,
                subscribed_at: 1,
                last_video: None,
            })
            .unwrap();
        }
        assert_eq!(s.subscriptions().unwrap().len(), 1);
        s.unsubscribe("https://y/@abc", "abc").unwrap();
        assert!(s.subscriptions().unwrap().is_empty());
    }

    #[test]
    fn sites_bookmarks_searches_visits() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.sites().unwrap()[0].url, BUILT_IN_YOUTUBE_URL);
        assert!(s.add_site("Mine", "https://mine.example/").unwrap());
        assert!(!s.add_site("Mine", "https://other.example/").unwrap());
        let mut ids: Vec<i64> = s.sites().unwrap().iter().map(|x| x.id).collect();
        ids.reverse();
        s.order_sites(&ids).unwrap();
        assert_eq!(s.sites().unwrap()[0].name, "Mine");
        assert!(s.toggle_bookmark("", "https://a/").unwrap());
        assert_eq!(s.bookmarks().unwrap()[0].title, "https://a/");
        assert!(!s.toggle_bookmark("", "https://a/").unwrap());
        s.add_search(" x ", 1).unwrap();
        s.add_search("y", 2).unwrap();
        s.add_search("x", 3).unwrap();
        assert_eq!(s.searches().unwrap(), [("x".to_string(), 3), ("y".to_string(), 2)]);
        s.record_visit("A", "https://a/").unwrap();
        s.record_visit("A2", "https://a/").unwrap();
        s.record_visit("no", "about:blank").unwrap();
        assert_eq!(s.browser_history().unwrap().len(), 1);
    }
}
