//! Links, formatting, file names, folders and messages. No network.
pub mod branding;
pub mod dirs;
pub mod errors;
pub mod format;
pub mod pin;
pub mod sidecars;
pub mod urls;

/// A regex compiled once, on first use.
#[macro_export]
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($p).expect("valid pattern"));
        &*R
    }};
}
