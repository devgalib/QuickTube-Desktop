use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

macro_rules! named_enum {
    ($(#[$m:meta])* $name:ident { $($var:ident = $key:literal, $label:literal;)+ }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $key)] $var,)+ }
        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$var,)+];
            /// The name in backups and the settings file (the phone app's).
            pub fn name(self) -> &'static str { match self { $(Self::$var => $key,)+ } }
            pub fn label(self) -> &'static str { match self { $(Self::$var => $label,)+ } }
            pub fn from_name(s: &str) -> Option<Self> { match s { $($key => Some(Self::$var),)+ _ => None } }
        }
    };
}

named_enum!(ThemeMode { System = "SYSTEM", "System"; Light = "LIGHT", "Light"; Dark = "DARK", "Dark"; });
named_enum!(ThemeAccent {
    Mint = "MINT", "Mint"; Ocean = "OCEAN", "Ocean"; Violet = "VIOLET", "Violet"; Sunset = "SUNSET", "Sunset";
    Rose = "ROSE", "Rose"; Lime = "LIME", "Lime"; Gold = "GOLD", "Gold";
});
named_enum!(
    /// What the player does when a video ends.
    VideoEndMode {
        RepeatAll = "REPEAT_ALL", "Play the next video"; AutoplayOff = "AUTOPLAY_OFF", "Stop";
        RepeatOne = "REPEAT_ONE", "Repeat the video"; Shuffle = "SHUFFLE", "Play a random video";
    }
);
named_enum!(CaptionBackground { None = "NONE", "None"; Box = "BOX", "Box"; Gradient = "GRADIENT", "Gradient"; });

/// Caption look: `size` scales the base text; `position` 0 = top … 1 = bottom. Colours are ARGB.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptionStyle {
    pub size: f32,
    pub text_color: u32,
    pub bold: bool,
    pub outline: bool,
    pub background: CaptionBackground,
    pub background_color: u32,
    pub background_opacity: f32,
    pub position: f32,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            size: 1.0,
            text_color: 0xFFFF_FFFF,
            bold: false,
            outline: false,
            background: CaptionBackground::Box,
            background_color: 0xFF00_0000,
            background_opacity: 0.6,
            position: 1.0,
        }
    }
}

impl CaptionStyle {
    /// "size|text|bold|outline|bg|bgColor|opacity|position", the phone app's form.
    pub fn encode(&self) -> String {
        format!(
            "{:?}|{}|{}|{}|{}|{}|{:?}|{:?}",
            self.size,
            self.text_color,
            self.bold,
            self.outline,
            self.background.name(),
            self.background_color,
            self.background_opacity,
            self.position
        )
    }

    pub fn decode(s: &str) -> Self {
        let p: Vec<&str> = s.split('|').collect();
        let d = Self::default();
        fn at<T: std::str::FromStr>(p: &[&str], i: usize, d: T) -> T {
            p.get(i).and_then(|v| v.parse().ok()).unwrap_or(d)
        }
        Self {
            size: at(&p, 0, d.size),
            text_color: at(&p, 1, d.text_color),
            bold: at(&p, 2, d.bold),
            outline: at(&p, 3, d.outline),
            background: p.get(4).and_then(|v| CaptionBackground::from_name(v)).unwrap_or(d.background),
            background_color: at(&p, 5, d.background_color),
            background_opacity: at(&p, 6, d.background_opacity),
            position: at(&p, 7, d.position),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub width: f32,
    pub height: f32,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub maximized: bool,
    pub sidebar_collapsed: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self { width: 1280.0, height: 820.0, x: None, y: None, maximized: false, sidebar_collapsed: false }
    }
}

/// All settings, with the phone app's names and defaults where both have them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme_mode: ThemeMode,
    pub accent: ThemeAccent,
    /// Pure black backgrounds in dark mode.
    pub amoled: bool,
    /// Empty = the system's Downloads folder + QuickTube.
    pub download_dir: String,
    pub max_tasks: u32,
    /// KB/s, 0 = unlimited.
    pub speed_limit_kbps: u32,
    pub notify_completed: bool,
    /// New videos of followed channels.
    pub notify_new_videos: bool,
    /// Argon2id hash, never the digits.
    pub vault_pin: Option<String>,
    pub language: String,
    pub content_region: String,
    pub playback_speed: f32,
    pub play_history: bool,
    pub resume_playback: bool,
    /// What this computer turned out to need for smooth video: how much is left out, and until when (Unix
    /// seconds) that is believed without trying again.
    pub easy_level: u8,
    pub easy_until: i64,
    pub seek_step_sec: u32,
    pub hold_speed: f32,
    pub video_end_mode: VideoEndMode,
    pub auto_subtitles: bool,
    pub save_subtitles: bool,
    /// The height videos play in: the last one chosen by hand.
    pub play_height: i32,
    /// For downloads: "P144" … "P2160", "BEST", "AUDIO" or "MP3".
    pub default_quality: String,
    pub download_extras: bool,
    /// Off until asked for: a jump nobody expects looks like a fault. (It was on under its old name.)
    #[serde(rename = "skip_sponsors")]
    pub sponsor_block: bool,
    /// Keep playing while the window is minimised.
    pub background_play: bool,
    pub autoplay_next: bool,
    pub show_trending: bool,
    pub onboarded: bool,
    pub caption_style: CaptionStyle,
    pub volume: u32,
    /// Ten bands in dB, low to high; empty = off.
    pub equalizer: Vec<f32>,
    /// Interface text size, 1.0 to 1.5.
    pub text_scale: f32,
    pub reduce_motion: bool,
    pub check_updates: bool,
    /// Anonymous usage counts and crash places, from official releases only.
    pub usage_reports: bool,
    pub window: WindowState,
    /// Settings a phone backup carried that have no meaning here; kept so a new backup returns them.
    pub phone_only: BTreeMap<String, String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            accent: ThemeAccent::Mint,
            amoled: false,
            download_dir: String::new(),
            max_tasks: 4,
            speed_limit_kbps: 0,
            notify_completed: true,
            notify_new_videos: true,
            vault_pin: None,
            language: "en".into(),
            content_region: String::new(),
            playback_speed: 1.0,
            play_history: true,
            resume_playback: true,
            easy_level: 0,
            easy_until: 0,
            seek_step_sec: 10,
            hold_speed: 2.0,
            video_end_mode: VideoEndMode::RepeatOne,
            auto_subtitles: true,
            save_subtitles: true,
            play_height: 1080,
            default_quality: "P1080".into(),
            download_extras: false,
            sponsor_block: false,
            background_play: true,
            autoplay_next: true,
            show_trending: false,
            onboarded: false,
            caption_style: CaptionStyle::default(),
            volume: 100,
            equalizer: Vec::new(),
            text_scale: 1.0,
            reduce_motion: false,
            check_updates: true,
            usage_reports: true,
            window: WindowState::default(),
            phone_only: BTreeMap::new(),
        }
    }
}

/// Settings → Downloads → Default format.
pub mod default_quality {
    pub const HEIGHTS: [i32; 8] = [144, 240, 360, 480, 720, 1080, 1440, 2160];
    pub const CHOICES: [&str; 11] =
        ["P144", "P240", "P360", "P480", "P720", "P1080", "P1440", "P2160", "BEST", "AUDIO", "MP3"];

    pub fn label(q: &str) -> String {
        match q {
            "BEST" => "Best available (up to 4K / 8K)".into(),
            "AUDIO" => "Audio only (M4A)".into(),
            "MP3" => "MP3".into(),
            "P1440" => "2K (1440p)".into(),
            "P2160" => "4K (2160p)".into(),
            "P1080" => "Full HD (1080p)".into(),
            "P720" => "HD (720p)".into(),
            _ => height_of(q).map_or_else(|| q.to_string(), |h| format!("{h}p")),
        }
    }

    /// "P720" → 720.
    pub fn height_of(q: &str) -> Option<i32> {
        q.strip_prefix('P')?.parse().ok()
    }

    /// The usual height nearest to one a video has (some have 1088 or 476 lines).
    pub fn usual(height: i32) -> i32 {
        HEIGHTS.into_iter().min_by_key(|h| (h - height).abs()).unwrap_or(1080)
    }

    /// `wanted` itself, else the highest below it. Only a video that has nothing below gives its lowest.
    pub fn pick(available: &[i32], wanted: i32) -> Option<i32> {
        let real = || available.iter().copied().filter(|h| *h > 0);
        real().filter(|h| *h <= wanted).max().or_else(|| real().min())
    }
}

/// The Sites entry for the app's own YouTube page.
pub const BUILT_IN_YOUTUBE_URL: &str = "quicktube://youtube";

#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub built_in: bool,
    pub position: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub visited_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub created_at: i64,
}

/// Where a played video was left. `key` is the file path, `web:<url>` or `music:<url>`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayHistoryEntry {
    pub key: String,
    pub title: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub opened_at: i64,
    pub thumbnail: Option<String>,
    pub uploader: Option<String>,
}

impl PlayHistoryEntry {
    /// The online video this entry is about; `None` for files.
    pub fn page_url(&self) -> Option<&str> {
        let k = self.key.strip_prefix("web:").or_else(|| self.key.strip_prefix("music:")).unwrap_or(&self.key);
        k.starts_with("http").then_some(k)
    }
    pub fn is_music(&self) -> bool {
        self.key.starts_with("music:")
    }
    pub fn progress(&self) -> f32 {
        if self.duration_ms > 0 { (self.position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0) } else { 0.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SavedVideo {
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    pub uploader: String,
    pub duration_sec: i64,
    pub saved_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_height_or_the_nearest_below() {
        let have = [360, 720, 1080];
        assert_eq!(default_quality::pick(&have, 720), Some(720));
        assert_eq!(default_quality::pick(&have, 480), Some(360));
        assert_eq!(default_quality::pick(&[720, 1440], 1080), Some(720));
        assert_eq!(default_quality::pick(&[720, 1080, 1440], 1080), Some(1080));
        assert_eq!(default_quality::pick(&[1440, 2160], 1080), Some(1440));
        assert_eq!(default_quality::pick(&have, 2160), Some(1080));
        assert_eq!(default_quality::pick(&[0], 720), None);
        assert_eq!(default_quality::height_of("P1440"), Some(1440));
        assert_eq!(default_quality::height_of("BEST"), None);
        assert_eq!([1088, 476, 4320, 1080].map(default_quality::usual), [1080, 480, 2160, 1080]);
    }

    #[test]
    fn caption_style_round_trips_and_survives_nonsense() {
        let s = CaptionStyle {
            size: 1.4,
            bold: true,
            background: CaptionBackground::Gradient,
            position: 0.2,
            ..Default::default()
        };
        assert_eq!(CaptionStyle::decode(&s.encode()), s);
        assert_eq!(CaptionStyle::decode("x|y|z"), CaptionStyle::default());
        // Written by the phone app.
        let phone = CaptionStyle::decode("1.0|4294967295|false|false|BOX|4278190080|0.6|1.0");
        assert_eq!(phone, CaptionStyle::default());
    }

    #[test]
    fn history_keys() {
        let e = |k: &str| PlayHistoryEntry { key: k.into(), ..Default::default() };
        assert_eq!(e("music:https://x.y/a").page_url(), Some("https://x.y/a"));
        assert_eq!(e("/home/a.mp4").page_url(), None);
    }

    #[test]
    fn old_or_partial_settings_files_load() {
        let s: AppSettings = serde_json::from_str(r#"{"accent":"ROSE","max_tasks":2,"unknown":1}"#).unwrap();
        assert_eq!((s.accent, s.max_tasks, s.seek_step_sec), (ThemeAccent::Rose, 2, 10));
    }
}
