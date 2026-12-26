//! One short sentence that says what to do, instead of a raw error.

pub fn friendly(raw: &str) -> String {
    let has = |s: &str| raw.contains(s);
    let lower = raw.to_lowercase();
    let msg = if raw.trim().is_empty() {
        "Download failed"
    } else if raw.starts_with("ffmpeg isn't installed") {
        return raw.to_string();
    } else if has("ENOSPC")
        || has("No space")
        || lower.contains("not enough space")
        || lower.contains("not enough storage")
    {
        "Not enough storage"
    } else if has("ENAMETOOLONG") || has("File name too long") {
        "Name too long. Click retry"
    } else if has("Link expired") || has("HTTP 403") || has("HTTP 410") {
        "Link expired. Click retry"
    } else if lower.contains("login") || lower.contains("http 401") {
        "Needs sign-in on this site"
    } else if has("HTTP 404") || has("File not found") {
        "Video was removed"
    } else if has("No internet") || has("UnknownHost") || lower.contains("resolve host") || lower.contains("dns error")
    {
        "No internet connection"
    } else if lower.contains("timed out") || lower.contains("timeout") {
        "Connection timed out. Click retry"
    } else if has("can't be saved") || has("Unsupported") {
        "Format not supported. Click retry"
    } else if has("DRM") {
        "Protected video (DRM)"
    } else if has("Live") {
        "Live streams can't be downloaded"
    } else if has("Could not save") || has("EACCES") || has("ENOENT") || lower.contains("permission denied") {
        "Couldn't save the file. Click retry"
    } else if raw.chars().count() <= 40 && !raw.contains('/') && !raw.contains(':') {
        return raw.to_string();
    } else {
        "Download failed. Click retry"
    };
    msg.to_string()
}

#[cfg(test)]
mod tests {
    use super::friendly;
    #[test]
    fn raw_errors_become_one_short_line() {
        let cases = [
            (
                "/a/350K views … .mp4.part.chunks.tmp: open failed: ENAMETOOLONG (File name too long)",
                "Name too long. Click retry",
            ),
            ("Could not save file: /storage/x.mp4: open failed: ENOENT", "Couldn't save the file. Click retry"),
            ("Link expired or login required", "Link expired. Click retry"),
            ("write failed: ENOSPC (No space left on device)", "Not enough storage"),
            ("No space left on device (os error 28)", "Not enough storage"),
            ("java.lang.IllegalStateException: something: odd", "Download failed. Click retry"),
            ("", "Download failed"),
            ("HTTP 404", "Video was removed"),
        ];
        for (raw, want) in cases {
            assert_eq!(friendly(raw), want, "{raw}");
        }
    }
}
