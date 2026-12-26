//! Downloads: the queue, fetching in pieces, ffmpeg, captions, tags, format choices, bulk and the files afterwards.
pub mod bulk;
pub mod captions;
pub mod choices;
pub mod chunks;
mod engine;
pub mod fetch;
pub mod ffmpeg;
mod finish;
pub mod library;
pub mod tags;

pub use engine::{Config, Engine, Links};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Net(#[from] qt_net::Error),
    #[error("Not enough storage")]
    Full,
    #[error("Could not save the file: {0}")]
    Io(std::io::Error),
    /// The connection or the answer broke off: worth another try.
    #[error("{0}")]
    Broken(String),
    #[error("The file changed on the server. Click retry")]
    Changed,
    /// A web page came instead of the file.
    #[error("Link expired")]
    Expired,
    #[error("Live streams can't be downloaded")]
    Live,
    #[error("Protected video (DRM)")]
    Drm,
    #[error("{0}")]
    Ffmpeg(String),
    /// Two programs working on one list would write into the same files.
    #[error("Another QuickTube is using this download list")]
    Busy,
    #[error("Could not save: {0}")]
    Store(#[from] qt_store::Error),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::StorageFull { Self::Full } else { Self::Io(e) }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

/// Room kept free, so a full disk never breaks the rest of the computer.
const SPARE: u64 = 50 * 1024 * 1024;

/// Fails early when `need` more bytes don't fit where `file` goes.
pub(crate) fn check_space(file: &std::path::Path, need: u64) -> Result<()> {
    let dir = file.ancestors().find(|d| d.is_dir()).unwrap_or(std::path::Path::new("."));
    match fs4::available_space(dir) {
        Ok(free) if free < need.saturating_add(SPARE) => Err(Error::Full),
        _ => Ok(()),
    }
}
