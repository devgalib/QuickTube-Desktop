//! Many links at once: looked up a few at a time in the background, saved together in one folder, and picked up again
//! after a restart.
use crate::choices::{BatchQuality, Source, pick, request};
use crate::{Engine, Result};
use qt_common::{re, urls};
use qt_model::{FormatKind, now_ms};
use qt_store::{BulkItem, BulkStatus};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Mutex as AsyncMutex, mpsc};

const PARALLEL: usize = 3;

#[derive(Clone)]
pub struct Bulk {
    engine: Engine,
    queue: mpsc::UnboundedSender<i64>,
    /// Links that had their one automatic second try.
    retried: Arc<Mutex<HashSet<i64>>>,
    pause: Duration,
}

impl Bulk {
    /// `pause`: before the second try of a link a site refused.
    pub fn start(engine: Engine, pause: Duration) -> Result<Self> {
        let (queue, rx) = mpsc::unbounded_channel();
        let b = Self { engine, queue, retried: Arc::default(), pause };
        let rx = Arc::new(AsyncMutex::new(rx));
        for _ in 0..PARALLEL {
            let (b, rx) = (b.clone(), rx.clone());
            tokio::spawn(async move {
                loop {
                    let Some(id) = rx.lock().await.recv().await else { return };
                    if let Err(e) = b.process(id).await {
                        log::warn!("bulk link: {e}");
                        let _ = b.mark(id, BulkStatus::Failed, Some("Couldn't add this link".into()));
                    }
                }
            });
        }
        for mut i in b.engine.store().bulk_unfinished()? {
            i.status = BulkStatus::Pending;
            b.engine.store().save_bulk_item(&i)?;
            let _ = b.queue.send(i.id);
        }
        Ok(b)
    }

    pub fn add(&self, name: &str, links: &[String], q: BatchQuality) -> Result<i64> {
        let name = match name.trim() {
            "" => chrono::Local::now().format("Bulk %Y-%m-%d %H.%M").to_string(),
            n => n.to_string(),
        };
        let store = self.engine.store();
        let id = store.create_bulk(&name, &urls::safe_file_name(&name, 80), q.name(), links, now_ms())?;
        for i in store.bulk_items(id)? {
            let _ = self.queue.send(i.id);
        }
        Ok(id)
    }

    /// The links that failed or weren't found, once more.
    pub fn retry(&self, job: i64) -> Result<()> {
        for mut i in self.engine.store().bulk_items(job)? {
            if matches!(i.status, BulkStatus::Failed | BulkStatus::NotFound) {
                self.retried.lock().unwrap_or_else(|e| e.into_inner()).remove(&i.id);
                (i.status, i.message) = (BulkStatus::Pending, None);
                self.engine.store().save_bulk_item(&i)?;
                let _ = self.queue.send(i.id);
            }
        }
        Ok(())
    }

    fn mark(&self, id: i64, status: BulkStatus, message: Option<String>) -> Result<()> {
        if let Some(i) = self.engine.store().bulk_item(id)? {
            self.engine.store().save_bulk_item(&BulkItem { status, message, ..i })?;
        }
        Ok(())
    }

    async fn process(&self, id: i64) -> Result<()> {
        let store = self.engine.store();
        let Some(mut item) = store.bulk_item(id)?.filter(|i| i.status == BulkStatus::Pending) else { return Ok(()) };
        let Some(job) = store.bulk_job(item.job_id)? else { return Ok(()) };
        item.status = BulkStatus::Checking;
        store.save_bulk_item(&item)?;
        let found = self.engine.0.links.find(&item.link, &[], false).await;
        // Deleted while it was looked up.
        if store.bulk_job(item.job_id)?.is_none() {
            return Ok(());
        }
        item.title = Some(found.title.clone()).filter(|t| !t.trim().is_empty());
        if found.error.is_some() || found.options.is_empty() || found.is_live {
            let live = found.is_live.then(|| "live stream".to_string());
            let (status, message) = problem(live.or(found.error).as_deref().unwrap_or_default(), found.gone);
            // Sites refuse bursts now and then, and connections drop.
            if status == BulkStatus::Failed
                && !found.is_live
                && self.retried.lock().unwrap_or_else(|e| e.into_inner()).insert(id)
            {
                item.status = BulkStatus::Pending;
                store.save_bulk_item(&item)?;
                let (queue, pause) = (self.queue.clone(), self.pause);
                tokio::spawn(async move {
                    tokio::time::sleep(pause).await;
                    let _ = queue.send(id);
                });
                return Ok(());
            }
            (item.status, item.message) = (status, Some(message));
            return Ok(store.save_bulk_item(&item)?);
        }
        let q = BatchQuality::from_name(&job.quality);
        // All of a post's photos and videos, else the format nearest the asked quality.
        let chosen: Vec<_> = if found.items {
            found.options.iter().collect()
        } else {
            let any = || found.options.iter().find(|o| o.kind == FormatKind::Video).or(found.options.first());
            pick(&found.options, q).or_else(any).into_iter().collect()
        };
        let (mut added, mut same) = (0, 0);
        for (n, o) in chosen.iter().enumerate() {
            let mut r = request(
                o,
                &Source {
                    title: if chosen.len() > 1 { format!("{} ({})", found.title, n + 1) } else { found.title.clone() },
                    page_url: Some(if found.page_url.is_empty() { item.link.clone() } else { found.page_url.clone() }),
                    thumbnail: o.thumbnail.clone().or_else(|| found.thumbnail.clone()),
                    duration_sec: found.duration_sec,
                    headers: found.headers.clone(),
                },
            );
            r.folder = Some(job.folder.clone());
            // The items of one post share its page: each is told apart by its file.
            let old = if chosen.len() > 1 {
                self.engine.find_existing(&qt_model::DownloadRequest { page_url: None, ..r.clone() })?
            } else {
                self.engine.find_existing(&r)?
            };
            match old {
                Some(t) => same = t.id,
                None => added = self.engine.enqueue(&r)?,
            }
        }
        (item.status, item.message, item.download_id) = if added != 0 {
            (BulkStatus::Queued, None, added)
        } else {
            (BulkStatus::Skipped, Some("Already downloaded".into()), same)
        };
        Ok(store.save_bulk_item(&item)?)
    }
}

/// A failed look-up as a status and one short line.
pub fn problem(error: &str, gone: bool) -> (BulkStatus, String) {
    let e = error.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| e.contains(w));
    let (status, message) = if e.contains("live") && e.contains("stream") {
        (BulkStatus::Failed, "Live stream: can be downloaded after it ends")
    } else if e.contains("age") && e.contains("restrict") {
        (BulkStatus::NotFound, "Age-restricted: can't be downloaded without signing in")
    } else if e.contains("removed or is private") {
        (BulkStatus::NotFound, "Removed or private: the video can't be downloaded")
    } else if e.contains("private") {
        (BulkStatus::NotFound, "Private video: only its owner can see it")
    } else if gone || re!(r"unavailable|removed|deleted|not found|doesn'?t exist|does not exist|no longer|\b404\b|terminated|not available|copyright|suspended|sign in to confirm|json response is too short|invalid video id|no such video").is_match(&e) {
        (BulkStatus::NotFound, "Not found: the video was deleted or isn't available")
    } else if e.trim().is_empty() {
        (BulkStatus::Failed, "No video in this link")
    } else if has(&["no video found", "couldn't get this video"]) {
        (BulkStatus::Failed, "No video found in this link")
    } else if has(&["timeout", "timed out", "unable to resolve host", "no internet", "network"]) {
        (BulkStatus::Failed, "No connection: try again")
    } else {
        return (BulkStatus::Failed, error.lines().next().unwrap_or_default().chars().take(140).collect());
    };
    (status, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn problems_say_what_happened() {
        for e in ["Video unavailable", "This video has been removed by the uploader", "JSON response is too short"] {
            assert_eq!(problem(e, false).0, BulkStatus::NotFound, "{e}");
        }
        assert_eq!(problem("Private video", false).1, "Private video: only its owner can see it");
        assert_eq!(problem("Unable to resolve host x", false), (BulkStatus::Failed, "No connection: try again".into()));
        assert_eq!(problem("Something odd", false), (BulkStatus::Failed, "Something odd".into()));
        assert_eq!(problem("", false).0, BulkStatus::Failed);
    }
}
