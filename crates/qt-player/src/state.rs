//! What the player is doing, as the screens show it.
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Video,
    Audio,
    Caption,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: i64,
    pub kind: TrackKind,
    pub title: String,
    pub language: String,
    pub codec: String,
    pub selected: bool,
    /// From a file or address of its own.
    pub external: bool,
}

/// A change of the picture's stream while playing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Swap {
    #[default]
    None,
    Going,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    /// Something is loaded or loading.
    pub active: bool,
    pub loaded: bool,
    pub paused: bool,
    pub buffering: bool,
    /// It waits for the network (`buffering` is also true while it moves to another place).
    pub starved: bool,
    pub swap: Swap,
    pub ended: bool,
    pub error: Option<String>,
    pub position_ms: i64,
    pub duration_ms: i64,
    /// Until where it could play without the network.
    pub buffered_ms: i64,
    pub width: i32,
    pub height: i32,
    pub tracks: Vec<Track>,
    pub chapters: Vec<Chapter>,
    /// The caption line to show now.
    pub caption: String,
    /// Live streams and some files can't be moved in.
    pub seekable: bool,
    /// Pictures left out since it was opened, because the window or the decoder was too slow; and how many a second it has.
    pub drawn_late: i64,
    pub decoded_late: i64,
    pub fps: f64,
    /// Which `load` this is about, whether mpv took it in, and whether it has started it.
    pub(crate) load: u64,
    pub(crate) taken: bool,
    pub(crate) ours: bool,
}

impl State {
    pub fn playing(&self) -> bool {
        self.loaded && !self.paused && !self.ended
    }
    pub fn tracks_of(&self, k: TrackKind) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.kind == k)
    }
    pub fn has_video(&self) -> bool {
        self.width > 0 && self.height > 0
    }
}

pub(crate) fn tracks(json: &str) -> Vec<Track> {
    let l: Value = serde_json::from_str(json).unwrap_or_default();
    let text = |t: &Value, k: &str| t[k].as_str().unwrap_or_default().to_string();
    l.as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            Some(Track {
                id: t["id"].as_i64()?,
                kind: match t["type"].as_str()? {
                    // A cover picture isn't a video.
                    "video" if t["albumart"] != true && t["image"] != true => TrackKind::Video,
                    "audio" => TrackKind::Audio,
                    "sub" => TrackKind::Caption,
                    _ => return None,
                },
                title: text(t, "title"),
                language: text(t, "lang"),
                codec: text(t, "codec"),
                selected: t["selected"] == true,
                external: t["external"] == true,
            })
        })
        .collect()
}

pub(crate) fn chapters(json: &str) -> Vec<Chapter> {
    let l: Value = serde_json::from_str(json).unwrap_or_default();
    l.as_array()
        .into_iter()
        .flatten()
        .map(|c| Chapter {
            title: c["title"].as_str().unwrap_or_default().into(),
            start_ms: (c["time"].as_f64().unwrap_or(0.0) * 1000.0) as i64,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covers_are_not_videos() {
        let t = tracks(
            r#"[{"id":1,"type":"video","albumart":true},{"id":1,"type":"audio","lang":"hi","selected":true,"codec":"aac"},{"id":2,"type":"sub","external":true}]"#,
        );
        assert_eq!(t.len(), 2);
        assert!(t[0].kind == TrackKind::Audio && t[0].selected && t[0].language == "hi" && t[1].external);
        assert_eq!(chapters(r#"[{"title":"Intro","time":1.5}]"#), [Chapter { title: "Intro".into(), start_ms: 1500 }]);
        assert!(tracks("nonsense").is_empty());
    }
}
