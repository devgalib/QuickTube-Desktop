use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ItemKind {
    #[default]
    Video,
    Channel,
    Playlist,
}

/// A list entry from search, trending, related, channel or playlist pages. Unknown numbers are -1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaItem {
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub uploader: String,
    pub uploader_url: Option<String>,
    pub uploader_avatar: Option<String>,
    pub duration_sec: i64,
    pub view_count: i64,
    pub upload_date: Option<String>,
    pub is_live: bool,
    pub is_short: bool,
    pub kind: ItemKind,
    pub subscriber_count: i64,
    pub stream_count: i64,
    pub description: Option<String>,
    /// When it was published (epoch ms), 0 when unknown.
    pub published_at: i64,
}

impl Default for MediaItem {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: String::new(),
            thumbnail: None,
            uploader: String::new(),
            uploader_url: None,
            uploader_avatar: None,
            duration_sec: -1,
            view_count: -1,
            upload_date: None,
            is_live: false,
            is_short: false,
            kind: ItemKind::Video,
            subscriber_count: -1,
            stream_count: -1,
            description: None,
            published_at: 0,
        }
    }
}

/// A channel followed in the app (no account).
#[derive(Debug, Clone, PartialEq)]
pub struct Subscription {
    pub url: String,
    pub name: String,
    pub avatar: Option<String>,
    pub subscribed_at: i64,
    /// The newest upload already seen, for "new video" notifications.
    pub last_video: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaSection {
    pub title: String,
    pub items: Vec<MediaItem>,
}

/// One page of a list; `next` is an opaque cursor that only the service that made it reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self { items: Vec::new(), next: None }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Comment {
    pub author: String,
    pub author_avatar: Option<String>,
    pub text: String,
    pub like_count: i64,
    pub date: Option<String>,
    pub reply_count: i64,
    /// Cursor of this comment's replies.
    pub replies: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormatKind {
    Audio,
    Video,
    Image,
}

/// How a stream is fetched: a plain file, or an HLS (.m3u8) playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StreamProtocol {
    #[default]
    Http,
    Hls,
}

impl StreamProtocol {
    pub fn name(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Hls => "HLS",
        }
    }
    pub fn from_name(s: &str) -> Self {
        if s == "HLS" { Self::Hls } else { Self::Http }
    }
}

/// One downloadable choice shown in the download window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadOption {
    pub id: String,
    pub kind: FormatKind,
    pub title: String,
    pub info: String,
    pub ext: String,
    pub mime_type: String,
    pub url: String,
    /// Set when the video has no sound and is merged with this stream.
    pub audio_url: Option<String>,
    pub size_bytes: i64,
    pub audio_size_bytes: i64,
    pub bitrate: i32,
    pub height: i32,
    pub label: Option<String>,
    pub protocol: StreamProtocol,
    /// Download the video, then keep only its sound.
    pub extract_audio: bool,
    /// This item's own picture, when the options are a post's items.
    pub thumbnail: Option<String>,
    /// A photo post with music made into a video: its pictures over `url` (the music).
    pub images: Vec<String>,
    pub audio_language: Option<String>,
    /// "H.264", "VP9", "AV1", "AAC"… for the format list; empty when unknown.
    #[serde(default)]
    pub codec: String,
    #[serde(default)]
    pub fps: i32,
}

impl Default for DownloadOption {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: FormatKind::Video,
            title: String::new(),
            info: String::new(),
            ext: "mp4".into(),
            mime_type: "video/mp4".into(),
            url: String::new(),
            audio_url: None,
            size_bytes: -1,
            audio_size_bytes: -1,
            bitrate: 0,
            height: 0,
            label: None,
            protocol: StreamProtocol::Http,
            extract_audio: false,
            thumbnail: None,
            images: Vec::new(),
            audio_language: None,
            codec: String::new(),
            fps: 0,
        }
    }
}

impl DownloadOption {
    pub fn total_size(&self) -> i64 {
        if self.size_bytes < 0 { -1 } else { self.size_bytes + self.audio_size_bytes.max(0) }
    }
}

/// A stream the player can open; `audio_url` is played beside it when the video is silent.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayStream {
    pub height: i32,
    pub fps: i32,
    pub url: String,
    pub audio_url: Option<String>,
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VideoDetails {
    pub item: MediaItem,
    pub description: String,
    pub like_count: i64,
    pub subscriber_count: i64,
    pub upload_date: Option<String>,
    pub hls_url: Option<String>,
    pub audio_playback_url: Option<String>,
    pub options: Vec<DownloadOption>,
    pub related: Vec<MediaItem>,
    /// Cursor of the first comments page.
    pub comments: Option<String>,
    pub subtitles: Vec<SubtitleTrack>,
    pub chapters: Vec<Chapter>,
    pub audio_languages: Vec<AudioLanguage>,
    /// Headers the streams must be fetched with.
    pub headers: Vec<(String, String)>,
    /// Set when the page loaded but no stream could be found; the rest of the page still works.
    pub stream_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioLanguage {
    pub id: String,
    pub language: String,
    pub label: String,
    pub original: bool,
    pub url: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start_ms: i64,
}

/// A part of a video SponsorBlock users marked, to skip.
#[derive(Debug, Clone, PartialEq)]
pub struct SkipSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub category: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SubtitleTrack {
    pub language: String,
    pub label: String,
    pub url: String,
    pub auto_generated: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChannelDetails {
    pub item: MediaItem,
    pub banner: Option<String>,
    pub description: Option<String>,
    pub videos: Page<MediaItem>,
    pub tabs: Vec<ChannelTab>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelTab {
    Videos,
    Shorts,
    Live,
    Playlists,
    Releases,
}

impl ChannelTab {
    pub const ALL: [Self; 5] = [Self::Videos, Self::Shorts, Self::Live, Self::Playlists, Self::Releases];
    pub fn label(self) -> &'static str {
        match self {
            Self::Videos => "Videos",
            Self::Shorts => "Shorts",
            Self::Live => "Live",
            Self::Playlists => "Playlists",
            Self::Releases => "Releases",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaylistDetails {
    pub item: MediaItem,
    pub videos: Page<MediaItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchFilter {
    #[default]
    All,
    Videos,
    Shorts,
    Playlists,
    Channels,
    Music,
    MusicArtists,
}

/// A playlist made in the app: videos or songs.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalPlaylist {
    pub id: i64,
    pub name: String,
    pub is_music: bool,
    pub count: i64,
    pub covers: Vec<String>,
    pub source: Option<String>,
    pub created_at: i64,
}

/// One entry; `id` is its row in that playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalPlaylistEntry {
    pub id: i64,
    pub item: MediaItem,
}

/// Everything needed to download a video from an arbitrary web page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExtractedPage {
    pub title: String,
    pub thumbnail: Option<String>,
    pub duration_sec: Option<f64>,
    pub options: Vec<DownloadOption>,
    pub headers: Vec<(String, String)>,
}

/// One video or photo post a profile lists.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileEntry {
    pub url: String,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
}
