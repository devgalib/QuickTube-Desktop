//! One JSON file in the phone app's format. Restoring adds to what is here; nothing is deleted.
use crate::{Error, Result, SettingsStore, Store};
use qt_model::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Backup {
    pub app: String,
    pub version: i32,
    pub created_at: i64,
    pub history: Vec<HistoryRow>,
    pub watch_later: Vec<SavedRow>,
    pub playlists: Vec<PlaylistRow>,
    pub subscriptions: Vec<SubscriptionRow>,
    pub bookmarks: Vec<BookmarkRow>,
    pub sites: Vec<SiteRow>,
    pub searches: Vec<SearchRow>,
    pub settings: BTreeMap<String, String>,
}

impl Default for Backup {
    fn default() -> Self {
        Self {
            // The phone app leaves default values out of its files, so a missing name means "QuickTube" there.
            app: "QuickTube".into(),
            version: 1,
            created_at: 0,
            history: vec![],
            watch_later: vec![],
            playlists: vec![],
            subscriptions: vec![],
            bookmarks: vec![],
            sites: vec![],
            searches: vec![],
            settings: BTreeMap::new(),
        }
    }
}

fn unknown() -> i64 {
    -1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub key: String,
    pub title: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub opened_at: i64,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub uploader: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRow {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub uploader: String,
    #[serde(default = "unknown")]
    pub duration_sec: i64,
    #[serde(default)]
    pub saved_at: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistRow {
    pub name: String,
    pub is_music: bool,
    pub created_at: i64,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub items: Vec<PlaylistItemRow>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItemRow {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub uploader: Option<String>,
    #[serde(default = "unknown")]
    pub duration_sec: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionRow {
    pub url: String,
    pub name: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub subscribed_at: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkRow {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub created_at: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteRow {
    pub name: String,
    pub url: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRow {
    pub query: String,
    pub searched_at: i64,
}

/// How many rows of each kind a restored file held.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Restored {
    pub history: usize,
    pub watch_later: usize,
    pub playlists: usize,
    pub subscriptions: usize,
    pub bookmarks: usize,
    pub sites: usize,
}

impl Backup {
    pub fn decode(text: &str) -> Result<Self> {
        let raw: serde_json::Value = serde_json::from_str(text)?;
        let b: Self = serde_json::from_value(raw)?;
        if b.app != "QuickTube" { Err(Error::NotABackup) } else { Ok(b) }
    }

    pub fn encode(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn counts(&self) -> Restored {
        Restored {
            history: self.history.len(),
            watch_later: self.watch_later.len(),
            playlists: self.playlists.len(),
            subscriptions: self.subscriptions.len(),
            bookmarks: self.bookmarks.len(),
            sites: self.sites.len(),
        }
    }

    pub fn of(store: &Store, settings: &SettingsStore) -> Result<Self> {
        let mut playlists = Vec::new();
        for p in store.playlists()? {
            let items = store.playlist_entries(p.id)?.into_iter().map(|e| PlaylistItemRow {
                url: e.item.url,
                title: e.item.title,
                thumbnail: e.item.thumbnail,
                uploader: (!e.item.uploader.is_empty()).then_some(e.item.uploader),
                duration_sec: e.item.duration_sec,
            });
            playlists.push(PlaylistRow {
                name: p.name,
                is_music: p.is_music,
                created_at: p.created_at,
                source: p.source,
                items: items.collect(),
            });
        }
        Ok(Self {
            created_at: now_ms(),
            history: store
                .play_history()?
                .into_iter()
                .map(|h| HistoryRow {
                    key: h.key,
                    title: h.title,
                    position_ms: h.position_ms,
                    duration_ms: h.duration_ms,
                    opened_at: h.opened_at,
                    thumbnail: h.thumbnail,
                    uploader: h.uploader,
                })
                .collect(),
            watch_later: store
                .saved()?
                .into_iter()
                .map(|s| SavedRow {
                    url: s.url,
                    title: s.title,
                    thumbnail: s.thumbnail,
                    uploader: s.uploader,
                    duration_sec: s.duration_sec,
                    saved_at: s.saved_at,
                })
                .collect(),
            playlists,
            subscriptions: store
                .subscriptions()?
                .into_iter()
                .map(|s| SubscriptionRow { url: s.url, name: s.name, avatar: s.avatar, subscribed_at: s.subscribed_at })
                .collect(),
            bookmarks: store
                .bookmarks()?
                .into_iter()
                .map(|b| BookmarkRow { title: b.title, url: b.url, created_at: b.created_at })
                .collect(),
            sites: store
                .sites()?
                .into_iter()
                .filter(|s| !s.built_in)
                .map(|s| SiteRow { name: s.name, url: s.url })
                .collect(),
            searches: store
                .searches()?
                .into_iter()
                .map(|(query, searched_at)| SearchRow { query, searched_at })
                .collect(),
            settings: settings_of(&settings.get()),
            ..Default::default()
        })
    }

    /// Adds the contents to what is here.
    pub fn restore(&self, store: &Store, settings: &SettingsStore) -> Result<Restored> {
        for h in &self.history {
            let e = PlayHistoryEntry {
                key: h.key.clone(),
                title: h.title.clone(),
                position_ms: h.position_ms,
                duration_ms: h.duration_ms,
                opened_at: h.opened_at,
                thumbnail: h.thumbnail.clone(),
                uploader: h.uploader.clone(),
            };
            store.save_play(&e, true)?;
        }
        for s in &self.watch_later {
            store.save_video(&SavedVideo {
                url: s.url.clone(),
                title: s.title.clone(),
                thumbnail: s.thumbnail.clone(),
                uploader: s.uploader.clone(),
                duration_sec: s.duration_sec,
                saved_at: s.saved_at,
            })?;
        }
        let existing = store.playlists()?;
        for p in &self.playlists {
            // The same name and kind is already here: add what it lacks instead of making a copy.
            let id = match existing.iter().find(|e| e.name == p.name && e.is_music == p.is_music) {
                Some(e) => e.id,
                None => store.create_playlist_at(&p.name, p.is_music, p.source.as_deref(), p.created_at)?,
            };
            let items: Vec<MediaItem> = p
                .items
                .iter()
                .map(|i| MediaItem {
                    url: i.url.clone(),
                    title: i.title.clone(),
                    thumbnail: i.thumbnail.clone(),
                    uploader: i.uploader.clone().unwrap_or_default(),
                    duration_sec: i.duration_sec,
                    ..Default::default()
                })
                .collect();
            store.add_to_playlist(id, &items)?;
        }
        let known: Vec<String> = store.subscriptions()?.into_iter().map(|s| s.url).collect();
        for s in self.subscriptions.iter().filter(|s| !known.contains(&s.url)) {
            store.subscribe_channel(&Subscription {
                url: s.url.clone(),
                name: s.name.clone(),
                avatar: s.avatar.clone(),
                subscribed_at: s.subscribed_at,
                last_video: None,
            })?;
        }
        let marked: Vec<String> = store.bookmarks()?.into_iter().map(|b| b.url).collect();
        for b in self.bookmarks.iter().filter(|b| !marked.contains(&b.url)) {
            store.toggle_bookmark(&b.title, &b.url)?;
        }
        for s in &self.sites {
            store.add_site(&s.name, &s.url)?;
        }
        for s in &self.searches {
            store.add_search(&s.query, s.searched_at)?;
        }
        if !self.settings.is_empty() {
            settings.update(|s| apply_settings(s, &self.settings));
            settings.save()?;
        }
        Ok(self.counts())
    }
}

/// The settings a backup carries: never the folder or the PIN.
fn settings_of(s: &AppSettings) -> BTreeMap<String, String> {
    let mut m = s.phone_only.clone();
    let mut put = |k: &str, v: String| m.insert(k.to_string(), v);
    put("themeMode", s.theme_mode.name().into());
    put("accent", s.accent.name().into());
    put("amoled", s.amoled.to_string());
    put("maxTasksWifi", s.max_tasks.to_string());
    put("speedLimitKbps", s.speed_limit_kbps.to_string());
    put("notifyCompleted", s.notify_completed.to_string());
    put("notifyRecommended", s.notify_new_videos.to_string());
    put("contentRegion", s.content_region.clone());
    put("playbackSpeed", format!("{:?}", s.playback_speed));
    put("seekStepSec", s.seek_step_sec.to_string());
    put("holdSpeed", format!("{:?}", s.hold_speed));
    put("videoEndMode", s.video_end_mode.name().into());
    put("backgroundPlay", s.background_play.to_string());
    put("autoplayNext", s.autoplay_next.to_string());
    put("autoSubtitles", s.auto_subtitles.to_string());
    put("saveSubtitles", s.save_subtitles.to_string());
    put("defaultQuality", s.default_quality.clone());
    put("sponsorBlock", s.sponsor_block.to_string());
    put("downloadExtras", s.download_extras.to_string());
    put("captionStyle", s.caption_style.encode());
    m
}

/// Unknown or broken values leave the setting as it was.
fn apply_settings(s: &mut AppSettings, m: &BTreeMap<String, String>) {
    fn set<T: std::str::FromStr>(m: &BTreeMap<String, String>, k: &str, to: &mut T) {
        if let Some(v) = m.get(k).and_then(|v| v.parse().ok()) {
            *to = v;
        }
    }
    if let Some(v) = m.get("themeMode").and_then(|v| ThemeMode::from_name(v)) {
        s.theme_mode = v;
    }
    if let Some(v) = m.get("accent").and_then(|v| ThemeAccent::from_name(v)) {
        s.accent = v;
    }
    if let Some(v) = m.get("videoEndMode").and_then(|v| VideoEndMode::from_name(v)) {
        s.video_end_mode = v;
    }
    if let Some(v) = m.get("defaultQuality").filter(|v| default_quality::CHOICES.contains(&v.as_str())) {
        s.default_quality = v.clone();
    }
    if let Some(v) = m.get("captionStyle") {
        s.caption_style = CaptionStyle::decode(v);
    }
    set(m, "amoled", &mut s.amoled);
    set(m, "maxTasksWifi", &mut s.max_tasks);
    s.max_tasks = s.max_tasks.clamp(1, 8);
    set(m, "speedLimitKbps", &mut s.speed_limit_kbps);
    set(m, "notifyCompleted", &mut s.notify_completed);
    set(m, "notifyRecommended", &mut s.notify_new_videos);
    set(m, "contentRegion", &mut s.content_region);
    set(m, "playbackSpeed", &mut s.playback_speed);
    s.playback_speed = s.playback_speed.clamp(0.25, 4.0);
    set(m, "seekStepSec", &mut s.seek_step_sec);
    s.seek_step_sec = s.seek_step_sec.clamp(1, 120);
    set(m, "holdSpeed", &mut s.hold_speed);
    s.hold_speed = s.hold_speed.clamp(0.25, 4.0);
    set(m, "backgroundPlay", &mut s.background_play);
    set(m, "autoplayNext", &mut s.autoplay_next);
    set(m, "autoSubtitles", &mut s.auto_subtitles);
    set(m, "saveSubtitles", &mut s.save_subtitles);
    set(m, "sponsorBlock", &mut s.sponsor_block);
    set(m, "downloadExtras", &mut s.download_extras);
    for k in ["dynamicColor", "maxTasksMobile", "allowMobileData", "keepScreenOn", "autoPip"] {
        if let Some(v) = m.get(k) {
            s.phone_only.insert(k.into(), v.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> (tempfile::TempDir, SettingsStore) {
        let d = tempfile::tempdir().unwrap();
        let s = SettingsStore::open(&d.path().join("s.json"));
        (d, s)
    }

    /// Written by the phone app (kotlinx.serialization, defaults left out).
    const PHONE: &str = r#"{"createdAt":5,
      "history":[{"key":"web:https://youtu.be/a","title":"A","positionMs":10,"durationMs":100,"openedAt":1}],
      "watchLater":[{"url":"https://youtu.be/w","title":"W"}],
      "playlists":[{"name":"Mix","isMusic":true,"createdAt":2,"items":[{"url":"https://youtu.be/b","title":"B"}]}],
      "subscriptions":[{"url":"https://youtube.com/channel/x","name":"X"}],
      "sites":[{"name":"Mine","url":"https://m.example/"}],
      "searches":[{"query":"q","searchedAt":3}],
      "settings":{"themeMode":"DARK","playbackSpeed":"1.25","videoEndMode":"nonsense","sponsorBlock":"false","autoPip":"true"},
      "future":1}"#;

    #[test]
    fn a_phone_backup_restores_and_round_trips() {
        let (_d, set) = settings();
        let s = Store::in_memory().unwrap();
        let b = Backup::decode(PHONE).unwrap();
        let r = b.restore(&s, &set).unwrap();
        assert_eq!((r.history, r.watch_later, r.playlists, r.subscriptions, r.sites), (1, 1, 1, 1, 1));
        let now = set.get();
        assert_eq!((now.theme_mode, now.playback_speed, now.sponsor_block), (ThemeMode::Dark, 1.25, false));
        assert_eq!(now.video_end_mode, VideoEndMode::RepeatOne);
        // Restoring twice adds nothing twice.
        b.restore(&s, &set).unwrap();
        let back = Backup::of(&s, &set).unwrap();
        assert_eq!(back.playlists, b.playlists);
        assert_eq!(back.history, b.history);
        assert_eq!((back.sites.len(), back.settings["autoPip"].as_str()), (1, "true"));
        assert_eq!(Backup::decode(&back.encode().unwrap()).unwrap(), back);
    }

    #[test]
    fn never_the_pin_or_the_folder() {
        let (_d, set) = settings();
        set.update(|s| {
            s.vault_pin = Some("$argon2id$secret".into());
            s.download_dir = "/home/me/private".into();
        });
        let text = Backup::of(&Store::in_memory().unwrap(), &set).unwrap().encode().unwrap();
        assert!(!text.contains("secret") && !text.contains("private"));
    }

    #[test]
    fn other_files_are_refused() {
        assert!(matches!(Backup::decode(r#"{"app":"SomethingElse"}"#), Err(Error::NotABackup)));
        assert!(Backup::decode("not json").is_err());
    }
}
