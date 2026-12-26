use crate::StreamProtocol;
use chrono::{Local, TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContentType {
    Video,
    Audio,
    Image,
    #[default]
    Other,
}

impl ContentType {
    pub fn from_mime(mime: &str) -> Self {
        match mime.split('/').next() {
            Some("video") => Self::Video,
            Some("audio") => Self::Audio,
            Some("image") => Self::Image,
            _ => Self::Other,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Video => "VIDEO",
            Self::Audio => "AUDIO",
            Self::Image => "IMAGE",
            Self::Other => "OTHER",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "VIDEO" => Self::Video,
            "AUDIO" => Self::Audio,
            "IMAGE" => Self::Image,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DownloadStatus {
    #[default]
    Queued,
    Running,
    Paused,
    WaitingNetwork,
    Merging,
    Completed,
    Failed,
}

impl DownloadStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Merging | Self::WaitingNetwork)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Running => "RUNNING",
            Self::Paused => "PAUSED",
            Self::WaitingNetwork => "WAITING_NETWORK",
            Self::Merging => "MERGING",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
        }
    }
    pub fn from_name(s: &str) -> Self {
        match s {
            "RUNNING" => Self::Running,
            "PAUSED" => Self::Paused,
            "WAITING_NETWORK" => Self::WaitingNetwork,
            "MERGING" => Self::Merging,
            "COMPLETED" => Self::Completed,
            "FAILED" => Self::Failed,
            _ => Self::Queued,
        }
    }
}

/// One row of the `downloads` table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DownloadTask {
    pub id: i64,
    pub title: String,
    pub page_url: Option<String>,
    pub source_host: Option<String>,
    pub thumbnail: Option<String>,
    pub url: String,
    pub audio_url: Option<String>,
    pub file_path: String,
    pub mime_type: String,
    pub content: ContentType,
    pub quality: Option<String>,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub audio_total_bytes: i64,
    pub audio_downloaded_bytes: i64,
    pub status: DownloadStatus,
    pub error: Option<String>,
    pub duration_sec: i64,
    pub created_at: i64,
    pub completed_at: i64,
    pub in_vault: bool,
    pub deleted_at: i64,
    pub last_played_position_ms: i64,
    pub headers: Vec<(String, String)>,
    pub protocol: StreamProtocol,
    pub extract_audio: bool,
    pub clip_start_ms: i64,
    pub clip_end_ms: i64,
    pub slide_images: Vec<String>,
    pub start_after: i64,
    pub wifi_only: bool,
    pub extras: Option<DownloadExtras>,
}

impl DownloadTask {
    pub fn is_clip(&self) -> bool {
        self.clip_end_ms > self.clip_start_ms
    }
    pub fn progress(&self) -> f32 {
        if self.total_bytes <= 0 {
            return 0.0;
        }
        let total = self.total_bytes + self.audio_total_bytes.max(0);
        ((self.downloaded_bytes + self.audio_downloaded_bytes) as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
    pub fn file_name(&self) -> &str {
        self.file_path.rsplit(['/', '\\']).next().unwrap_or(&self.file_path)
    }
}

/// What a screen asks the download engine to fetch.
#[derive(Debug, Clone, PartialEq)]
pub struct DownloadRequest {
    pub title: String,
    pub url: String,
    pub audio_url: Option<String>,
    pub ext: String,
    pub mime_type: String,
    pub page_url: Option<String>,
    pub thumbnail: Option<String>,
    pub quality: Option<String>,
    pub size_bytes: i64,
    pub audio_size_bytes: i64,
    pub duration_sec: i64,
    pub headers: Vec<(String, String)>,
    pub protocol: StreamProtocol,
    pub extract_audio: bool,
    /// Only this part (both 0 = all of it).
    pub clip_start_ms: i64,
    pub clip_end_ms: i64,
    pub images: Vec<String>,
    /// A folder inside the download folder (a bulk download's name).
    pub folder: Option<String>,
    /// "Download later": not before this time (epoch ms), 0 = now.
    pub start_after: i64,
    pub extras: Option<DownloadExtras>,
}

impl Default for DownloadRequest {
    fn default() -> Self {
        Self {
            title: String::new(),
            url: String::new(),
            audio_url: None,
            ext: "mp4".into(),
            mime_type: "video/mp4".into(),
            page_url: None,
            thumbnail: None,
            quality: None,
            size_bytes: -1,
            audio_size_bytes: -1,
            duration_sec: -1,
            headers: Vec::new(),
            protocol: StreamProtocol::Http,
            extract_audio: false,
            clip_start_ms: 0,
            clip_end_ms: 0,
            images: Vec::new(),
            folder: None,
            start_after: 0,
            extras: None,
        }
    }
}

/// What goes into a video besides its picture and sound. Stored as JSON.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadExtras {
    pub main_language: Option<String>,
    /// Other languages put in the same file as extra sound tracks.
    pub audio: Vec<ExtraAudio>,
    pub save_thumbnail: bool,
    pub embed_subtitles: bool,
}

impl DownloadExtras {
    pub fn is_empty(&self) -> bool {
        self.main_language.is_none() && self.audio.is_empty() && !self.save_thumbnail && !self.embed_subtitles
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtraAudio {
    pub url: String,
    pub language: String,
    pub label: String,
    pub size_bytes: i64,
}

/// When a "Later" choice starts the download.
pub mod download_later {
    use super::*;

    /// The next `hour:minute` after `now`, in the local time zone.
    pub fn at(hour: u32, minute: u32, now: i64) -> i64 {
        at_in(&Local, hour, minute, now)
    }

    /// The next 1:00 at night.
    pub fn tonight(now: i64) -> i64 {
        at(1, 0, now)
    }

    pub fn at_in<Z: TimeZone>(zone: &Z, hour: u32, minute: u32, now: i64) -> i64 {
        let Some(today) = zone.timestamp_millis_opt(now).single() else {
            return now;
        };
        for days in 0..3 {
            let date = today.date_naive() + chrono::Days::new(days);
            // A clock change can remove a time of day; the next day then has it.
            if let Some(t) = date.and_hms_opt(hour, minute, 0).and_then(|t| zone.from_local_datetime(&t).earliest()) {
                let ms = t.timestamp_millis();
                if ms > now {
                    return ms;
                }
            }
        }
        now
    }

    pub fn waiting(start_after: i64, now: i64) -> bool {
        start_after > now
    }
}

/// A download deleted for good; kept so it can be downloaded again.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeletedDownload {
    pub id: i64,
    pub title: String,
    pub page_url: Option<String>,
    pub url: String,
    pub thumbnail: Option<String>,
    pub mime_type: String,
    pub quality: Option<String>,
    pub size_bytes: i64,
    pub duration_sec: i64,
    pub deleted_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn later_times_are_the_next_ones() {
        let zone = FixedOffset::east_opt(6 * 3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 9, 17, 23, 30, 0).unwrap().timestamp_millis();
        let one = zone.with_ymd_and_hms(2026, 9, 18, 1, 0, 0).unwrap().timestamp_millis();
        assert_eq!(download_later::at_in(&zone, 1, 0, now), one);
        let evening = zone.with_ymd_and_hms(2026, 9, 17, 23, 45, 0).unwrap().timestamp_millis();
        assert_eq!(download_later::at_in(&zone, 23, 45, now), evening);
        // Exactly now means tomorrow.
        assert_eq!(download_later::at_in(&zone, 23, 30, now), now + 86_400_000);
        assert!(download_later::waiting(now + 1, now));
        assert!(!download_later::waiting(0, now));
    }

    #[test]
    fn progress_counts_both_parts() {
        let t = DownloadTask {
            total_bytes: 80,
            audio_total_bytes: 20,
            downloaded_bytes: 40,
            audio_downloaded_bytes: 10,
            ..Default::default()
        };
        assert_eq!(t.progress(), 0.5);
        assert_eq!(DownloadTask { total_bytes: -1, ..Default::default() }.progress(), 0.0);
    }
}
