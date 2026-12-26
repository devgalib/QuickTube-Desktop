use crate::{Result, Store, Topic};
use rusqlite::{OptionalExtension, Row, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BulkStatus {
    Pending,
    Checking,
    Queued,
    Skipped,
    Failed,
    NotFound,
}

impl BulkStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Checking => "CHECKING",
            Self::Queued => "QUEUED",
            Self::Skipped => "SKIPPED",
            Self::Failed => "FAILED",
            Self::NotFound => "NOT_FOUND",
        }
    }
    fn from_name(s: &str) -> Self {
        match s {
            "PENDING" => Self::Pending,
            "CHECKING" => Self::Checking,
            "QUEUED" => Self::Queued,
            "SKIPPED" => Self::Skipped,
            "NOT_FOUND" => Self::NotFound,
            _ => Self::Failed,
        }
    }
}

/// Many links saved into one folder.
#[derive(Debug, Clone, PartialEq)]
pub struct BulkJob {
    pub id: i64,
    pub name: String,
    pub folder: String,
    pub created_at: i64,
    pub quality: String,
}

/// One link; `download_id` is the download it became, or the earlier one it matched.
#[derive(Debug, Clone, PartialEq)]
pub struct BulkItem {
    pub id: i64,
    pub job_id: i64,
    pub position: i64,
    pub link: String,
    pub title: Option<String>,
    pub status: BulkStatus,
    pub message: Option<String>,
    pub download_id: i64,
}

fn job(r: &Row) -> rusqlite::Result<BulkJob> {
    Ok(BulkJob { id: r.get(0)?, name: r.get(1)?, folder: r.get(2)?, created_at: r.get(3)?, quality: r.get(4)? })
}
fn item(r: &Row) -> rusqlite::Result<BulkItem> {
    Ok(BulkItem {
        id: r.get(0)?,
        job_id: r.get(1)?,
        position: r.get(2)?,
        link: r.get(3)?,
        title: r.get(4)?,
        status: BulkStatus::from_name(&r.get::<_, String>(5)?),
        message: r.get(6)?,
        download_id: r.get(7)?,
    })
}
const JOB: &str = "SELECT id,name,folder,createdAt,quality FROM bulk_jobs";
const ITEM: &str = "SELECT id,jobId,position,link,title,status,message,downloadId FROM bulk_items";

impl Store {
    pub fn bulk_jobs(&self) -> Result<Vec<BulkJob>> {
        let db = self.db();
        let mut s = db.prepare_cached(&format!("{JOB} ORDER BY createdAt DESC, id DESC"))?;
        Ok(s.query_map([], job)?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn bulk_job(&self, id: i64) -> Result<Option<BulkJob>> {
        Ok(self.db().query_row(&format!("{JOB} WHERE id = ?"), [id], job).optional()?)
    }
    pub fn bulk_items(&self, job: i64) -> Result<Vec<BulkItem>> {
        self.bulk_where("WHERE jobId = ? ORDER BY position", [job])
    }
    pub fn bulk_item(&self, id: i64) -> Result<Option<BulkItem>> {
        Ok(self.bulk_where("WHERE id = ?", [id])?.pop())
    }
    /// Links not finished when the app was closed.
    pub fn bulk_unfinished(&self) -> Result<Vec<BulkItem>> {
        self.bulk_where("WHERE status IN ('PENDING','CHECKING') ORDER BY jobId, position", [])
    }
    fn bulk_where(&self, rest: &str, p: impl rusqlite::Params) -> Result<Vec<BulkItem>> {
        let db = self.db();
        let mut s = db.prepare_cached(&format!("{ITEM} {rest}"))?;
        Ok(s.query_map(p, item)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_bulk(&self, name: &str, folder: &str, quality: &str, links: &[String], now: i64) -> Result<i64> {
        let id = {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute(
                "INSERT INTO bulk_jobs(name,folder,createdAt,quality) VALUES(?,?,?,?)",
                params![name, folder, now, quality],
            )?;
            let id = tx.last_insert_rowid();
            for (i, l) in links.iter().enumerate() {
                tx.execute(
                    "INSERT INTO bulk_items(jobId,position,link,status,downloadId) VALUES(?,?,?,'PENDING',0)",
                    params![id, i as i64, l],
                )?;
            }
            tx.commit()?;
            id
        };
        self.changed(Topic::Bulk);
        Ok(id)
    }

    pub fn save_bulk_item(&self, i: &BulkItem) -> Result<()> {
        self.db().execute(
            "UPDATE bulk_items SET title=?, status=?, message=?, downloadId=? WHERE id=?",
            params![i.title, i.status.name(), i.message, i.download_id, i.id],
        )?;
        self.changed(Topic::Bulk);
        Ok(())
    }

    /// Forgets the bulk; its files stay.
    pub fn delete_bulk(&self, job: i64) -> Result<()> {
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            tx.execute("DELETE FROM bulk_items WHERE jobId = ?", [job])?;
            tx.execute("DELETE FROM bulk_jobs WHERE id = ?", [job])?;
            tx.commit()?;
        }
        self.changed(Topic::Bulk);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unfinished_links_are_found_after_a_restart() {
        let s = Store::in_memory().unwrap();
        let links: Vec<String> = (0..3).map(|i| format!("https://a/{i}")).collect();
        let id = s.create_bulk("My list", "My list", "P720", &links, 1).unwrap();
        let mut items = s.bulk_items(id).unwrap();
        items[0].status = BulkStatus::Queued;
        items[1].status = BulkStatus::Checking;
        s.save_bulk_item(&items[0]).unwrap();
        s.save_bulk_item(&items[1]).unwrap();
        assert_eq!(s.bulk_unfinished().unwrap().iter().map(|i| i.position).collect::<Vec<_>>(), [1, 2]);
        s.delete_bulk(id).unwrap();
        assert!(s.bulk_jobs().unwrap().is_empty() && s.bulk_items(id).unwrap().is_empty());
    }
}
