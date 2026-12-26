//! The start page.
use crate::app::{App, icon};
use crate::cards::{CardList, Entry};
use crate::pictures::Shape;
use crate::text::t;
use crate::theme::rgb;
use crate::ui::{Card, Home, SiteTile, ToolTile};
use qt_common::urls;
use qt_model::{DownloadStatus, DownloadTask, MediaItem, PlayHistoryEntry};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;

/// The game the old app also has built in.
pub const GAMES: [(&str, &str, &str, &str); 1] = [(
    "com.edureminder.arrow",
    "Arrow Puzzle: Puzzle Escape",
    "Tap arrows to clear the maze!",
    "https://play-lh.googleusercontent.com/92-fPbbSm080ASr0slQYAkRzoZJe49BHbKsWGAWW-HaWOEK433FVlZjXNywcfg_xuUnMBZQVWsdu6VG2xlKs",
)];

pub fn store_link(package: &str) -> String {
    format!("https://play.google.com/store/apps/details?id={package}")
}
pub fn model<T: Clone + 'static>(l: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(l))
}

/// An entry of the watch history as a card.
pub fn from_history(a: &App, e: &PlayHistoryEntry) -> Entry {
    let item = MediaItem {
        url: e.page_url().unwrap_or(&e.key).to_string(),
        title: e.title.clone(),
        thumbnail: e.thumbnail.clone().or_else(|| e.page_url().is_none().then(|| format!("file:{}", e.key))),
        uploader: e.uploader.clone().unwrap_or_default(),
        duration_sec: e.duration_ms / 1000,
        ..Default::default()
    };
    let mut x = a.entry(item, false);
    x.card.watched = e.progress();
    x.card.has_by_link = false;
    x.key = e.key.clone();
    x
}

pub fn from_task(a: &App, d: &DownloadTask) -> Entry {
    let song = d.mime_type.starts_with("audio/");
    let item = MediaItem {
        url: d.file_path.clone(),
        title: d.title.clone(),
        thumbnail: d
            .thumbnail
            .clone()
            .filter(|t| urls::is_web_link(t))
            .or_else(|| Some(format!("file:{}", d.file_path))),
        duration_sec: d.duration_sec,
        ..Default::default()
    };
    let mut x = a.entry(item, false);
    let kind = if song { t!("Music") } else { d.quality.clone().unwrap_or_default() };
    let size = qt_common::format::bytes(d.total_bytes + d.audio_total_bytes.max(0));
    x.card.by = [kind, size].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ").into();
    x.key = d.id.to_string();
    x
}

impl App {
    pub fn shelf(&self, name: &str, shape: Shape, items: Vec<Entry>) -> ModelRc<Card> {
        let l = CardList::new(&self.pictures, shape, items);
        self.shelves.borrow_mut().insert(name.into(), l.clone());
        l.model()
    }

    pub fn show_home(self: &Rc<Self>) {
        let h = self.ui.global::<Home>();
        h.set_tools(model(self.tool_tiles(&["bulk", "profile", "song-search", "howto"])));
        h.set_first_time(self.store.downloads().is_ok_and(|d| d.is_empty()) && self.watched.borrow().is_empty());
        h.set_games(self.shelf("games", Shape::Square, self.game_cards()));
        self.home_changed();
        self.offer_clipboard();
        let on = self.settings.get().show_trending;
        h.set_show_recommended(on);
        if on && !self.shelves.borrow().contains_key("recommended") {
            let feed = self.feed.clone();
            self.task(async move { feed.load(0).await }, |a, r| {
                if let Ok((items, _)) = r {
                    let l = a.entries(items.into_iter().take(16).collect(), false);
                    a.ui.global::<Home>().set_recommended(a.shelf("recommended", Shape::Tile, l));
                }
            });
        }
    }
    pub fn game_cards(&self) -> Vec<Entry> {
        GAMES
            .iter()
            .map(|(id, name, line, art)| {
                let item = MediaItem {
                    url: store_link(id),
                    title: (*name).into(),
                    thumbnail: Some((*art).into()),
                    ..Default::default()
                };
                let mut e = self.entry(item, false);
                e.card.by = t!("Puzzle").into();
                e.card.info = (*line).into();
                e.card.kind = "game".into();
                e
            })
            .collect()
    }

    /// The rows that follow what the user does.
    pub fn home_changed(self: &Rc<Self>) {
        if !self.on_page("home") {
            return;
        }
        let h = self.ui.global::<Home>();
        let watching: Vec<Entry> = self
            .store
            .play_history()
            .unwrap_or_default()
            .iter()
            .filter(|e| !e.is_music() && (0.02..0.95).contains(&e.progress()))
            .filter(|e| e.page_url().is_some() || std::path::Path::new(&e.key).exists())
            .take(14)
            .map(|e| from_history(self, e))
            .collect();
        h.set_watching(self.shelf("watching", Shape::Tile, watching));
        let recent: Vec<Entry> = self
            .store
            .downloads()
            .unwrap_or_default()
            .iter()
            .filter(|d| d.status == DownloadStatus::Completed && !d.in_vault && d.deleted_at == 0)
            .take(14)
            .map(|d| from_task(self, d))
            .collect();
        h.set_recent(self.shelf("recent", Shape::Tile, recent));
        h.set_sites(model(self.site_tiles(9)));
    }

    pub fn site_tiles(&self, max: usize) -> Vec<SiteTile> {
        let l = self.store.sites().unwrap_or_default();
        l.iter()
            .take(max)
            .map(|s| {
                let host = urls::host(&s.url).unwrap_or_default();
                let is = |d: &str| urls::on_domain(&host, d);
                let (icon, color) = match () {
                    _ if s.url == qt_model::BUILT_IN_YOUTUBE_URL || is("youtube.com") => {
                        (icon!(self, brand_you_tube), 0xFF0033)
                    }
                    _ if is("instagram.com") => (icon!(self, brand_instagram), 0xE1306C),
                    _ if is("facebook.com") => (icon!(self, brand_facebook), 0x1877F2),
                    _ if is("tiktok.com") => (icon!(self, brand_tik_tok), 0x111418),
                    _ if is("x.com") || is("twitter.com") => (icon!(self, brand_x), 0x111418),
                    _ if is("dailymotion.com") => (icon!(self, brand_dailymotion), 0x0A66DC),
                    _ if is("vimeo.com") => (icon!(self, brand_vimeo), 0x1187B8),
                    _ if is("soundcloud.com") => (icon!(self, brand_sound_cloud), 0xE64A00),
                    _ if is("whatsapp.com") => (icon!(self, brand_whats_app), 0x128C4A),
                    _ if is("google.com") => (icon!(self, brand_google), 0x1A6BE0),
                    // Its own steady colour, from the name.
                    _ => {
                        let n: usize = s.name.bytes().map(usize::from).sum();
                        (Default::default(), [0x3E63DD, 0x8145B5, 0xAD3A6A, 0xB3541E, 0x2F7D4F, 0x1F7A8C][n % 6])
                    }
                };
                let letter = s.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                SiteTile {
                    url: s.url.as_str().into(),
                    name: s.name.as_str().into(),
                    icon,
                    color: rgb(color),
                    letter: letter.into(),
                    own: !s.built_in,
                }
            })
            .collect()
    }

    pub fn tool_tiles(&self, which: &[&str]) -> Vec<ToolTile> {
        let tile = |action: &str, arg: &str, title: String, text: String, icon, c: u32| ToolTile {
            action: action.into(),
            arg: arg.into(),
            title: title.into(),
            text: text.into(),
            icon,
            color: rgb(c),
        };
        which
            .iter()
            .filter_map(|w| {
                Some(match *w {
                    "bulk" => tile(
                        "go",
                        "bulk",
                        t!("Bulk download"),
                        t!("Many links at once"),
                        icon!(self, checklist),
                        0x3E63DD,
                    ),
                    "profile" => tile(
                        "profile-ask",
                        "",
                        t!("Profile videos"),
                        t!("Everything one person posted"),
                        icon!(self, person),
                        0xAD3A6A,
                    ),
                    "song-search" => tile(
                        "go",
                        "music",
                        t!("Music to MP3"),
                        t!("Find a song and keep it"),
                        icon!(self, music_note),
                        0x8145B5,
                    ),
                    "howto" => tile(
                        "go",
                        "howto",
                        t!("How to"),
                        t!("Step by step, for each site"),
                        icon!(self, help),
                        0x2F7D4F,
                    ),
                    "subscriptions" => tile(
                        "go",
                        "subscriptions",
                        t!("Subscriptions"),
                        t!("New videos, without an account"),
                        icon!(self, subscriptions),
                        0xC2322D,
                    ),
                    "playlists" => tile(
                        "go",
                        "playlists",
                        t!("Playlists"),
                        t!("Your own lists of videos and songs"),
                        icon!(self, playlist_play),
                        0xB3541E,
                    ),
                    "history" => tile(
                        "go",
                        "history",
                        t!("Watch history"),
                        t!("Go on where you stopped"),
                        icon!(self, history),
                        0x1F7A8C,
                    ),
                    "sites" => tile("go", "sites", t!("Sites"), t!("The sites you use"), icon!(self, public), 0x3E63DD),
                    "vault" => tile("go", "vault", t!("Vault"), t!("Files behind a PIN"), icon!(self, lock), 0x8145B5),
                    "bin" => tile(
                        "go",
                        "bin",
                        t!("Recycle bin"),
                        t!("Deleted files, for 30 days"),
                        icon!(self, delete),
                        0x5C6773,
                    ),
                    "deleted" => tile(
                        "go",
                        "deleted",
                        t!("Deleted downloads"),
                        t!("Download them again"),
                        icon!(self, restore),
                        0x5C6773,
                    ),
                    "storage" => {
                        tile("go", "storage", t!("Storage"), t!("What takes up space"), icon!(self, storage), 0x1F7A8C)
                    }
                    "games" => {
                        tile("go", "games", t!("Our games"), t!("Made by the same people"), icon!(self, bolt), 0x2F7D4F)
                    }
                    "about" => {
                        tile("go", "about", t!("About"), t!("Version, licences, feedback"), icon!(self, info), 0x5C6773)
                    }
                    _ => return None,
                })
            })
            .collect()
    }
}
