//! The database, the settings file, backups and the import from the old app.
mod backup;
mod bulk;
mod collections;
mod downloads;
pub mod import;
mod schema;
mod settings;

pub use backup::{Backup, Restored};
pub use bulk::{BulkItem, BulkJob, BulkStatus};
pub use downloads::SameAs;
pub use import::{ImportSummary, old_app_database};
pub use settings::{SettingsStore, write_atomic};

use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::broadcast;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("not readable: {0}")]
    Json(#[from] serde_json::Error),
    #[error("This isn't a QuickTube backup")]
    NotABackup,
    #[error("This database was made by a newer version of the app")]
    Newer,
}
pub type Result<T> = std::result::Result<T, Error>;

/// What changed, so pages showing it can read it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    Downloads,
    /// Only progress counters moved.
    Progress,
    DeletedHistory,
    Bulk,
    Playlists,
    Sites,
    BrowserHistory,
    Bookmarks,
    Searches,
    PlayHistory,
    Saved,
    Subscriptions,
}

/// The app's database. Calls are short but do touch the disk: never from the UI thread.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    changes: broadcast::Sender<Topic>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Download rows can hold a site's cookies.
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        // First of all: another program may be using the file this moment.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::with(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::with(Connection::open_in_memory()?)
    }

    fn with(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        schema::migrate(&mut conn)?;
        Ok(Self { conn: Arc::new(Mutex::new(conn)), changes: broadcast::channel(256).0 })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Topic> {
        self.changes.subscribe()
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        // A panic elsewhere can't leave SQLite half-written (transactions roll back), so the lock stays usable.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(&self, t: Topic) {
        let _ = self.changes.send(t);
    }
}

/// "?,?,?" for an IN list.
fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}
