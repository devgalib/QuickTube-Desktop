//! Caption files saved beside a video: "Title(720p).srt" or "Title(720p).en.srt" (also .vtt).
use std::path::{Path, PathBuf};

/// Each caption file of `video` with its language tag (empty when the name has none), by name.
pub fn find(video: &Path) -> Vec<(String, PathBuf)> {
    let (Some(dir), Some(base)) = (video.parent(), video.file_stem().and_then(|s| s.to_str())) else {
        return Vec::new();
    };
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let ext = p.extension()?.to_str()?.to_lowercase();
            let stem = p.file_stem()?.to_str()?;
            let tag = stem.strip_prefix(base)?;
            ((ext == "srt" || ext == "vtt") && (tag.is_empty() || tag.starts_with('.')))
                .then(|| (tag.trim_start_matches('.').to_string(), p.clone()))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Which one to show first: the user's language, then English, then the first.
pub fn preferred(tags: &[&str], language: &str) -> Option<usize> {
    let at = |l: &str| tags.iter().position(|t| t.split('-').next().unwrap_or("").eq_ignore_ascii_case(l));
    at(language).or_else(|| at("en")).or(if tags.is_empty() { None } else { Some(0) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_only_this_videos_captions() {
        let d = tempfile::tempdir().unwrap();
        for n in ["A.mp4", "A.srt", "A.en.vtt", "A.bn.srt", "AB.srt", "A.txt"] {
            std::fs::write(d.path().join(n), "x").unwrap();
        }
        let found = find(&d.path().join("A.mp4"));
        let tags: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(tags, ["bn", "en", ""]);
        assert_eq!(preferred(&tags, "bn"), Some(0));
        assert_eq!(preferred(&tags, "fr"), Some(1));
        assert_eq!(preferred(&[], "fr"), None);
    }
}
