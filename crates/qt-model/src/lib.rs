//! Plain data types shared by every crate. No I/O here.
mod download;
mod media;
mod settings;
pub use download::*;
pub use media::*;
pub use settings::*;

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
