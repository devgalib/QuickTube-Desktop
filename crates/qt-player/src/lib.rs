//! Playing video and music through libmpv, loaded while the app runs: without it everything else still works.
mod ffi;
pub mod memory;
mod mpv;
mod render;
mod state;

pub use mpv::{Mpv, library_version};
#[cfg(feature = "slint")]
pub use render::picture;
pub use render::{Display, Renderer};
pub use state::{Chapter, State, Swap, Track, TrackKind};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The library isn't on this computer.
    #[error("The video player library (libmpv) isn't installed")]
    Missing,
    /// It is there, but the system refuses to load it.
    #[error("The video player library (libmpv) doesn't load: {0}")]
    Broken(String),
    #[error("The video player doesn't start: {0}")]
    Start(String),
}
pub type Result<T> = std::result::Result<T, Error>;

/// What to play.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Media {
    /// A file's path or an http(s) address.
    pub url: String,
    /// Sound that comes as a stream of its own.
    pub audio: Option<String>,
    pub headers: Vec<(String, String)>,
    pub start_ms: i64,
    /// Start at the key picture before that moment: at once, where the exact one may take seconds on a weak computer.
    pub rough: bool,
    /// Music, or "listen as audio": the picture isn't even decoded.
    pub sound_only: bool,
    pub paused: bool,
    /// Caption files or addresses: address, title, language.
    pub captions: Vec<(String, String, String)>,
    /// Which of them is shown from the start.
    pub caption: Option<usize>,
}

/// How the picture fills its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    #[default]
    Whole,
    Stretch,
    Crop,
}

/// The ten bands of the equalizer, in Hz.
pub const BANDS: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
