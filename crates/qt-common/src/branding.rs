//! What QuickTube writes into saved files.
pub const APP: &str = "QuickTube";
pub const DOMAIN: &str = "edureminder.com";
pub const URL: &str = "https://edureminder.com";
/// Added to every file name, before the extension; valid on every file system.
pub const FILE_SUFFIX: &str = " - QuickTube edureminder.com";
pub const DESCRIPTION: &str = "Downloaded with QuickTube by edureminder · https://edureminder.com";
pub const ENCODER: &str = "QuickTube (edureminder.com)";

/// "Song (720p)" → "Song (720p) - QuickTube edureminder.com"; added once.
pub fn file_name(base: &str) -> String {
    if base.ends_with(FILE_SUFFIX) { base.to_string() } else { format!("{base}{FILE_SUFFIX}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suffix_is_added_once_and_safe_everywhere() {
        assert_eq!(file_name("Song(720p)"), "Song(720p) - QuickTube edureminder.com");
        assert_eq!(file_name(&file_name("Song")), "Song - QuickTube edureminder.com");
        assert!(!FILE_SUFFIX.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 32));
    }
}
