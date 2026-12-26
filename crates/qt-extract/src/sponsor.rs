//! SponsorBlock: parts of videos other viewers marked. Asked by the first 4 characters of the id's hash, so the server
//! never learns which video is watched.
use qt_model::SkipSegment;
use qt_net::{Http, headers, json::Jx};
use serde_json::Value;
use sha2::{Digest, Sha256};

const CATEGORIES: &str =
    "%5B%22sponsor%22%2C%22selfpromo%22%2C%22interaction%22%2C%22intro%22%2C%22outro%22%2C%22music_offtopic%22%5D";

pub fn hash_prefix(id: &str) -> String {
    Sha256::digest(id.as_bytes()).iter().take(2).map(|b| format!("{b:02x}")).collect()
}

/// Empty when there are none, or on any failure.
pub async fn segments(http: &Http, id: &str) -> Vec<SkipSegment> {
    let url = format!("https://sponsor.ajay.app/api/skipSegments/{}?categories={CATEGORIES}", hash_prefix(id));
    let h = headers(&[("User-Agent", "QuickTube")]);
    let ask = http.get_text(&url, &h);
    match tokio::time::timeout(std::time::Duration::from_secs(8), ask).await {
        Ok(Ok(t)) => parse(&t, id),
        _ => Vec::new(),
    }
}

pub fn parse(text: &str, id: &str) -> Vec<SkipSegment> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let ours = v.as_array().and_then(|a| a.iter().find(|x| x.text("videoID").as_deref() == Some(id)));
    let mut out: Vec<SkipSegment> = ours
        .map(|x| x.list("segments"))
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            let (a, b) = (s.num("segment/0")?, s.num("segment/1")?);
            let category = s.text("category").unwrap_or("sponsor".into());
            (b - a >= 1.0).then_some(SkipSegment {
                start_ms: (a * 1000.0) as i64,
                end_ms: (b * 1000.0) as i64,
                category,
            })
        })
        .collect();
    out.sort_by_key(|s| s.start_ms);
    out
}

pub fn label(category: &str) -> String {
    let what = match category {
        "selfpromo" => "self-promotion",
        "interaction" => "subscribe reminder",
        "music_offtopic" => "non-music part",
        c => c,
    };
    format!("Skipped {what}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_this_videos_parts() {
        assert_eq!(hash_prefix("dQw4w9WgXcQ").len(), 4);
        let json = r#"[{"videoID":"other","segments":[{"segment":[1,9],"category":"sponsor"}]},
            {"videoID":"abc","segments":[{"segment":[30.5,60.0],"category":"selfpromo"},{"segment":[0,12],"category":"intro"},{"segment":[5,5.2],"category":"sponsor"}]}]"#;
        let got: Vec<_> = parse(json, "abc").into_iter().map(|s| (s.start_ms, s.end_ms, s.category)).collect();
        assert_eq!(got, [(0, 12_000, "intro".into()), (30_500, 60_000, "selfpromo".to_string())]);
        assert!(parse("not json", "abc").is_empty());
        assert_eq!(label("selfpromo"), "Skipped self-promotion");
    }
}
