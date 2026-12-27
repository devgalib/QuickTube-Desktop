//! Settings, the first start, backup, storage and the check for a newer version.
use crate::app::{App, Route};
use crate::home::model;
use crate::playback::{PRESETS, speed_text};
use crate::popups::{Line, Question, line};
use crate::text::{LANGUAGES, t, tr};
use crate::ui::{Setting, Setup};
use qt_common::{branding, dirs, format};
use qt_model::{AppSettings, CaptionBackground, ThemeAccent, ThemeMode, VideoEndMode, default_quality};
use qt_store::Backup;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Where new versions of this program are published.
const RELEASES: &str = "https://api.github.com/repos/devgalib/QuickTube-Desktop/releases?per_page=30";
const DOWNLOADS: &str = "https://github.com/devgalib/QuickTube-Desktop/releases/latest";
const REPAIR: &str =
    "https://github.com/devgalib/QuickTube-Desktop/releases/latest/download/QuickTube-Desktop-Windows-x64-Setup.exe";
const TAG: &str = "v";
const SECTIONS: [&str; 10] =
    ["Appearance", "Downloads", "Player", "Captions", "Equalizer", "General", "Storage", "Backup", "Tools", "About"];
const LIMITS: [u32; 9] = [0, 256, 512, 1024, 2048, 3072, 5120, 10_240, 20_480];
const BANDS: [&str; 10] =
    ["31 Hz", "62 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz", "16 kHz"];
const COLORS: [(&str, u32); 7] = [
    ("White", 0xFFFF_FFFF),
    ("Yellow", 0xFFFF_EB3B),
    ("Cyan", 0xFF4D_D0E1),
    ("Green", 0xFF81_C784),
    ("Orange", 0xFFFF_B74D),
    ("Pink", 0xFFF4_8FB1),
    ("Black", 0xFF00_0000),
];
/// Where YouTube has its own trending and music.
const COUNTRIES: &str = "DZ Algeria|AR Argentina|AU Australia|AT Austria|AZ Azerbaijan|BH Bahrain|BD Bangladesh|BY Belarus|BE Belgium|BO Bolivia|BA Bosnia and Herzegovina|BR Brazil|BG Bulgaria|KH Cambodia|CA Canada|CL Chile|CO Colombia|CR Costa Rica|HR Croatia|CY Cyprus|CZ Czechia|DK Denmark|DO Dominican Republic|EC Ecuador|EG Egypt|SV El Salvador|EE Estonia|FI Finland|FR France|GE Georgia|DE Germany|GH Ghana|GR Greece|GT Guatemala|HN Honduras|HK Hong Kong|HU Hungary|IS Iceland|IN India|ID Indonesia|IQ Iraq|IE Ireland|IL Israel|IT Italy|JM Jamaica|JP Japan|JO Jordan|KZ Kazakhstan|KE Kenya|KW Kuwait|LA Laos|LV Latvia|LB Lebanon|LY Libya|LI Liechtenstein|LT Lithuania|LU Luxembourg|MY Malaysia|MT Malta|MX Mexico|MD Moldova|ME Montenegro|MA Morocco|NP Nepal|NL Netherlands|NZ New Zealand|NI Nicaragua|NG Nigeria|MK North Macedonia|NO Norway|OM Oman|PK Pakistan|PA Panama|PG Papua New Guinea|PY Paraguay|PE Peru|PH Philippines|PL Poland|PT Portugal|PR Puerto Rico|QA Qatar|RO Romania|RU Russia|SA Saudi Arabia|SN Senegal|RS Serbia|SG Singapore|SK Slovakia|SI Slovenia|ZA South Africa|KR South Korea|ES Spain|LK Sri Lanka|SE Sweden|CH Switzerland|TW Taiwan|TZ Tanzania|TH Thailand|TN Tunisia|TR Türkiye|UG Uganda|UA Ukraine|AE United Arab Emirates|GB United Kingdom|US United States|UY Uruguay|VE Venezuela|VN Vietnam|YE Yemen|ZW Zimbabwe";

#[derive(Default)]
pub struct SetupState {
    find: RefCell<String>,
    section: Cell<usize>,
    tools: RefCell<Tools>,
    sizes: Cell<Option<(u64, u64)>>,
    busy: RefCell<Option<&'static str>>,
}
#[derive(Default, Clone)]
struct Tools {
    looked: bool,
    ytdlp: Option<String>,
    ffmpeg: Option<String>,
    js: Option<String>,
    player: Option<String>,
    /// Why the player library can't be used.
    player_error: Option<String>,
}

fn country(code: &str) -> String {
    COUNTRIES.split('|').find_map(|c| c.strip_prefix(code)?.strip_prefix(' ')).map_or_else(|| t!("Automatic"), tr)
}
fn folder_size(d: &Path) -> u64 {
    std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => folder_size(&e.path()),
            Ok(m) => m.len(),
            _ => 0,
        })
        .sum()
}
fn limit_text(k: u32) -> String {
    if k == 0 { t!("No limit") } else { format::speed(i64::from(k) * 1024) }
}
/// "1.2.0" is newer than "1.1.9".
fn newer(a: &str, b: &str) -> bool {
    let n = |s: &str| s.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    n(a) > n(b)
}

struct Rows {
    list: Vec<(usize, Setting)>,
    section: usize,
}
impl Rows {
    fn put(&mut self, kind: &str, key: &str, title: String, hint: String) -> &mut Setting {
        self.list.push((
            self.section,
            Setting {
                kind: kind.into(),
                key: key.into(),
                title: title.into(),
                hint: hint.into(),
                ..Default::default()
            },
        ));
        &mut self.list.last_mut().expect("just added").1
    }
    fn toggle(&mut self, key: &str, title: String, hint: String, on: bool) -> &mut Setting {
        let s = self.put("toggle", key, title, hint);
        s.on = on;
        s
    }
    fn choice(&mut self, key: &str, title: String, hint: String, value: String) -> &mut Setting {
        let s = self.put("choice", key, title, hint);
        s.value = value.into();
        s
    }
    fn slider(&mut self, key: &str, title: String, at: f32, value: String) {
        let s = self.put("slider", key, title, String::new());
        (s.at, s.value) = (at, value.into());
    }
    fn button(&mut self, key: &str, title: String, hint: String, value: String) -> &mut Setting {
        let s = self.put("button", key, title, hint);
        s.value = value.into();
        s
    }
    /// Linux gets these parts from the system; elsewhere they come with the app, so the app's own file brings them back.
    fn part_missing(&mut self, title: String, hint: String) {
        if cfg!(target_os = "linux") {
            self.put("info", "", title, hint).bad = true;
        } else {
            self.button("repair", title, hint, t!("Repair")).bad = true;
        }
    }
}

fn no_player(x: &Tools) -> String {
    if cfg!(target_os = "linux") {
        return t!("Missing. Install “mpv-libs” (Fedora) or “libmpv2” (Debian, Ubuntu).");
    }
    let text = t!("Videos can't play. Click Repair, then install the file it downloads.");
    x.player_error.as_ref().map_or(text.clone(), |e| format!("{text}  ·  {e}"))
}
fn no_ffmpeg() -> String {
    if cfg!(target_os = "linux") {
        t!("Missing. HD videos, MP3 and cutting need it: install “ffmpeg”.")
    } else {
        t!("Missing. HD videos, MP3 and cutting need it. Click Repair, then install the file it downloads.")
    }
}

/// Opens the whole app's file for this computer; installing it over this one keeps everything of the user's.
pub fn repair() {
    crate::system::open_web(if cfg!(windows) { REPAIR } else { DOWNLOADS });
}

impl App {
    pub fn wire_settings(self: &Rc<Self>) {
        let g = self.ui.global::<Setup>();
        g.set_sections(model(SECTIONS.iter().map(|s| tr(s).into()).collect()));
        let me = Rc::downgrade(self);
        g.on_pick(move |i| {
            let Some(a) = me.upgrade() else { return };
            a.setup.section.set(i as usize);
            a.setup.find.borrow_mut().clear();
            a.ui.global::<Setup>().set_find("".into());
            a.set_scroll("settings", 0.0);
            a.look_at_section();
            a.fill_settings();
        });
        let me = Rc::downgrade(self);
        g.on_search(move |t| {
            let Some(a) = me.upgrade() else { return };
            *a.setup.find.borrow_mut() = t.trim().to_lowercase();
            a.set_scroll("settings", 0.0);
            a.look_at_section();
            a.fill_settings();
        });
        let me = Rc::downgrade(self);
        g.on_toggle(move |k, on| {
            if let Some(a) = me.upgrade() {
                a.setting_toggled(&k, on);
            }
        });
        let me = Rc::downgrade(self);
        g.on_choose(move |k, x, y| {
            if let Some(a) = me.upgrade() {
                let (title, l) = a.setting_choices(&k);
                a.menu_at(x, y, &title, l);
            }
        });
        let me = Rc::downgrade(self);
        g.on_slide(move |k, x, end| {
            if let Some(a) = me.upgrade() {
                a.setting_slid(&k, x, end);
            }
        });
        let me = Rc::downgrade(self);
        g.on_press(move |k| {
            if let Some(a) = me.upgrade() {
                a.setting_pressed(&k);
            }
        });
        let me = Rc::downgrade(self);
        g.on_accent(move |i| {
            if let (Some(a), Some(c)) = (me.upgrade(), ThemeAccent::ALL.get(i as usize)) {
                a.set(|s| s.accent = *c);
                a.apply_theme(&a.settings.get());
            }
        });
    }

    pub fn open_settings(self: &Rc<Self>, section: &str) {
        self.go("settings", section);
    }
    pub fn show_settings(self: &Rc<Self>, r: &Rc<Route>) {
        if let Some(i) = SECTIONS.iter().position(|s| s.eq_ignore_ascii_case(&r.arg)) {
            self.setup.section.set(i);
        }
        let g = self.ui.global::<Setup>();
        g.set_welcome(false);
        self.setup.find.borrow_mut().clear();
        g.set_find("".into());
        self.look_at_section();
        self.fill_settings();
    }
    /// Asks for what a section shows only when it is seen.
    fn look_at_section(self: &Rc<Self>) {
        let all = !self.setup.find.borrow().is_empty();
        let name = SECTIONS[self.setup.section.get()];
        if (all || name == "Tools" || self.ui.global::<Setup>().get_welcome()) && !self.setup.tools.borrow().looked {
            self.look_for_tools();
        }
        if all || name == "Storage" {
            self.blocking(
                || (folder_size(&dirs::cache()), folder_size(&dirs::parts())),
                |a, s| {
                    a.setup.sizes.set(Some(s));
                    a.fill_settings();
                },
            );
        }
    }
    fn look_for_tools(self: &Rc<Self>) {
        let y = self.links.ytdlp.clone();
        self.task(
            async move {
                let js = tokio::task::spawn_blocking(qt_extract::ytdlp::js_runtime);
                let player = tokio::task::spawn_blocking(qt_player::library_version);
                let player = player.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
                if let Err(e) = &player {
                    log::warn!("no player: {e}");
                }
                Tools {
                    looked: true,
                    ytdlp: y.version().await,
                    ffmpeg: qt_download::ffmpeg::version().await,
                    js: js.await.ok().flatten(),
                    player_error: player.as_ref().err().cloned(),
                    player: player.ok(),
                }
            },
            |a, t| {
                *a.setup.tools.borrow_mut() = t;
                a.fill_settings();
            },
        );
    }

    pub fn fill_settings(self: &Rc<Self>) {
        let g = self.ui.global::<Setup>();
        if g.get_welcome() {
            return self.fill_welcome();
        }
        let s = self.settings.get();
        let find = self.setup.find.borrow().clone();
        let mut r = Rows { list: Vec::new(), section: 0 };
        for (i, name) in SECTIONS.iter().enumerate() {
            r.section = i;
            let hint = match *name {
                "Equalizer" => t!("Changes the sound of everything you play here."),
                "Backup" => t!(
                    "Playlists, subscriptions, history, saved videos, sites and settings in one file. The phone app's backups work too."
                ),
                _ => String::new(),
            };
            r.put("head", "", tr(name), hint);
            self.section(name, &s, &mut r);
        }
        let now = self.setup.section.get();
        let rows: Vec<Setting> = if find.is_empty() {
            r.list.into_iter().filter(|x| x.0 == now).map(|x| x.1).collect()
        } else {
            let fits = |x: &Setting| format!("{} {} {}", x.title, x.hint, x.value).to_lowercase().contains(&find);
            r.list.into_iter().map(|x| x.1).filter(|x| x.kind != "head" && fits(x)).collect()
        };
        g.set_section(now as i32);
        self.put_rows(rows);
    }
    /// Rows that stay keep their place, so a slider can be dragged while its number changes.
    fn put_rows(&self, rows: Vec<Setting>) {
        use slint::{Model, VecModel};
        let g = self.ui.global::<Setup>();
        let old = g.get_rows();
        if let Some(m) = old.as_any().downcast_ref::<VecModel<Setting>>()
            && m.row_count() == rows.len()
            && m.iter().zip(&rows).all(|(a, b)| a.key == b.key && a.kind == b.kind)
        {
            for (i, r) in rows.into_iter().enumerate() {
                if m.row_data(i).as_ref() != Some(&r) {
                    m.set_row_data(i, r);
                }
            }
            return;
        }
        g.set_rows(model(rows));
    }

    fn section(&self, name: &str, s: &AppSettings, r: &mut Rows) {
        let none = String::new;
        let percent = |x: f32| format!("{} %", (x * 100.0).round() as i32);
        let busy = *self.setup.busy.borrow();
        match name {
            "Appearance" => {
                r.choice("theme", t!("Theme"), none(), tr(s.theme_mode.label()));
                r.put("accents", "accents", t!("Colour"), none());
                r.toggle("amoled", t!("Pure black"), t!("Black backgrounds in the dark theme"), s.amoled);
                r.slider("text", t!("Text size"), (s.text_scale - 1.0) * 2.0, percent(s.text_scale));
                r.toggle("calm", t!("Less movement"), t!("No sliding and fading"), s.reduce_motion);
                r.choice(
                    "language",
                    t!("Language"),
                    none(),
                    LANGUAGES.iter().find(|l| l.0 == s.language).map_or("English", |l| l.1).into(),
                );
            }
            "Downloads" => {
                r.button(
                    "folder",
                    t!("Download folder"),
                    self.download_folder().to_string_lossy().into_owned(),
                    t!("Change"),
                );
                r.choice("tasks", t!("Downloads at the same time"), none(), s.max_tasks.to_string());
                r.choice("limit", t!("Speed limit"), t!("For all downloads together"), limit_text(s.speed_limit_kbps));
                r.choice(
                    "quality",
                    t!("Usual quality"),
                    t!("Chosen for you when the download window opens"),
                    tr(&default_quality::label(&s.default_quality)),
                );
                r.toggle("captions-save", t!("Save captions"), t!("As a file beside each video"), s.save_subtitles);
                r.toggle(
                    "extras",
                    t!("More choices in the download window"),
                    t!("Captions and pictures inside the file, a picture beside it"),
                    s.download_extras,
                );
            }
            "Player" => {
                r.toggle("resume", t!("Go on where you stopped"), none(), s.resume_playback);
                r.toggle("autoplay", t!("Play the next video by itself"), t!("Online videos"), s.autoplay_next);
                r.choice(
                    "play-quality",
                    t!("Picture quality"),
                    t!("A video that doesn't have it plays in the nearest lower one"),
                    format!("{}p", s.play_height),
                );
                r.choice("end", t!("When a downloaded video ends"), none(), tr(s.video_end_mode.label()));
                r.choice("step", t!("Arrow keys jump"), none(), t!("{} seconds", s.seek_step_sec));
                r.choice(
                    "hold",
                    t!("Speed while holding"),
                    t!("Hold the mouse button on the video, or the space bar"),
                    speed_text(s.hold_speed),
                );
                r.toggle("sponsor", t!("Skip sponsored parts"), t!("Asks SponsorBlock which parts of a YouTube video are advertising. It gets the first letters of the video's scrambled id only."), s.sponsor_block);
                r.toggle("background", t!("Keep playing when minimised"), none(), s.background_play);
                r.toggle("history", t!("Remember what I watch"), t!("Only on this computer"), s.play_history);
                r.button("history-clear", t!("Watch history"), none(), t!("Clear")).bad = true;
            }
            "Captions" => {
                let c = &s.caption_style;
                r.put("preview", "", none(), none());
                r.toggle(
                    "captions-auto",
                    t!("Show captions by themselves"),
                    t!("When a file has them in your language"),
                    s.auto_subtitles,
                );
                r.slider("cap-size", t!("Size"), (c.size - 0.5) / 2.0, percent(c.size));
                r.choice(
                    "cap-color",
                    t!("Colour"),
                    none(),
                    COLORS.iter().find(|x| x.1 == c.text_color).map_or_else(|| t!("Own colour"), |x| tr(x.0)),
                );
                r.toggle("cap-bold", t!("Bold"), none(), c.bold);
                r.toggle("cap-outline", t!("Outline"), none(), c.outline);
                r.choice("cap-back", t!("Background"), none(), tr(c.background.label()));
                if c.background != CaptionBackground::None {
                    r.choice(
                        "cap-back-color",
                        t!("Background colour"),
                        none(),
                        COLORS.iter().find(|x| x.1 == c.background_color).map_or_else(|| t!("Own colour"), |x| tr(x.0)),
                    );
                    r.slider(
                        "cap-opacity",
                        t!("How solid the background is"),
                        c.background_opacity,
                        percent(c.background_opacity),
                    );
                }
                r.slider("cap-place", t!("Height on the screen"), 1.0 - c.position, percent(1.0 - c.position));
            }
            "Equalizer" => {
                let g: [f32; 10] = s.equalizer.clone().try_into().unwrap_or_default();
                r.choice(
                    "eq",
                    t!("Preset"),
                    none(),
                    PRESETS.iter().find(|p| p.1 == g).map_or_else(|| t!("Your own"), |p| tr(p.0)),
                );
                for (i, b) in BANDS.iter().enumerate() {
                    r.slider(
                        &format!("eq-{i}"),
                        (*b).into(),
                        (g[i] + 12.0) / 24.0,
                        format!("{:+.0} dB", g[i]).replace("+0", "0").replace("-0", "0"),
                    );
                }
            }
            "General" => {
                r.choice(
                    "region",
                    t!("Country for suggestions"),
                    t!("Trending videos and music come from there"),
                    if s.content_region.is_empty() { t!("Automatic") } else { country(&s.content_region) },
                );
                r.toggle("trending", t!("Suggestions on the home page"), none(), s.show_trending);
                r.toggle(
                    "notify",
                    t!("Tell me when a download ends"),
                    t!("When the window isn't in front"),
                    s.notify_completed,
                );
                r.toggle(
                    "notify-new",
                    t!("Tell me about new videos"),
                    t!("From channels you subscribed to, looked up while the app is open"),
                    s.notify_new_videos,
                );
                r.button(
                    "vault-pin",
                    t!("Vault PIN"),
                    if s.vault_pin.is_some() { t!("A PIN is set") } else { t!("No PIN yet") },
                    if s.vault_pin.is_some() { t!("Change") } else { t!("Choose") },
                );
            }
            "Storage" => {
                let (cache, parts) =
                    self.setup.sizes.get().map_or((String::from("…"), String::from("…")), |(c, p)| {
                        (format::bytes(c as i64), format::bytes(p as i64))
                    });
                r.button("cache", t!("Pictures and page data"), cache, t!("Clear"));
                r.put(
                    "info",
                    "",
                    t!("Unfinished downloads"),
                    t!("They go away when a download is finished or cancelled"),
                )
                .value = parts.into();
                r.button(
                    "cookies",
                    t!("Sign-ins of the browser"),
                    t!("Kept on this computer only, and sent only to the site they belong to"),
                    t!("Delete"),
                );
                r.button("large", t!("Largest files"), t!("See what takes the most space"), t!("Show"));
                r.button("bin", t!("Recycle bin"), t!("Files are kept for 30 days"), t!("Open"));
                r.button("data", t!("App data"), dirs::data().to_string_lossy().into_owned(), t!("Open folder"));
            }
            "Backup" => {
                r.button("backup", t!("Save a backup"), none(), t!("Save…")).busy = busy == Some("backup");
                r.button(
                    "restore",
                    t!("Restore a backup"),
                    t!("Adds what is missing. Nothing you have is removed."),
                    t!("Open…"),
                )
                .busy = busy == Some("restore");
                if qt_store::import::old_app_database().is_some() {
                    r.button("import", t!("Bring everything from the earlier QuickTube"), t!("Copies its downloads list, playlists, history and subscriptions. The earlier app isn't changed."), t!("Copy")).busy = busy == Some("import");
                }
            }
            "Tools" => {
                let x = self.setup.tools.borrow();
                let wait = || if x.looked { String::new() } else { t!("Looking…") };
                let version = |v: &Option<String>, what: String, missing: String| match v {
                    Some(v) => (format!("{v}  ·  {what}"), false),
                    None if !x.looked => (wait(), false),
                    None => (missing, true),
                };
                let (h, bad) = version(&x.player, t!("plays videos and music"), String::new());
                if bad {
                    r.part_missing(t!("Player (libmpv)"), no_player(&x));
                } else {
                    r.put("info", "", t!("Player (libmpv)"), h);
                }
                let (h, bad) = version(&x.ffmpeg, t!("joins, converts and cuts files"), String::new());
                if bad {
                    r.part_missing("ffmpeg".into(), no_ffmpeg());
                } else {
                    r.put("info", "", "ffmpeg".into(), h);
                }
                let (h, _) =
                    version(&x.ytdlp, t!("knows more than a thousand sites"), t!("Fetched when it is first needed"));
                r.button("ytdlp", "yt-dlp".into(), h, if x.ytdlp.is_some() { t!("Update") } else { t!("Get it") })
                    .busy = busy == Some("ytdlp");
                let (h, bad) = match &x.js {
                    Some(v) => (
                        v.split(':').next().unwrap_or_default().to_string()
                            + "  ·  "
                            + &t!("yt-dlp needs it for YouTube"),
                        false,
                    ),
                    None if !x.looked => (wait(), false),
                    None => (t!("Missing. YouTube videos need it."), true),
                };
                if bad {
                    r.button("js", t!("JavaScript engine"), h, t!("Get it")).busy = busy == Some("js");
                } else {
                    r.put("info", "", t!("JavaScript engine"), h);
                }
            }
            _ => {
                r.put("info", "", "QuickTube Desktop".into(), t!("Free software under the GPL-3.0 licence")).value =
                    env!("CARGO_PKG_VERSION").into();
                r.toggle("updates", t!("Look for new versions"), t!("Once a day, on GitHub"), s.check_updates);
                if crate::usage::built_in() {
                    r.toggle(
                        "usage",
                        t!("Anonymous usage and crash reports"),
                        t!("Helps to fix what breaks. Never links, titles, searches or file names."),
                        s.usage_reports,
                    );
                }
                r.button("update", t!("Newest version"), none(), t!("Look now")).busy = busy == Some("update");
                r.button("about", t!("About this app"), none(), t!("Open"));
                r.button("licences", t!("Licences"), t!("Everything this app is built from"), t!("Open"));
                r.button("website", t!("Website"), branding::URL.into(), t!("Open"));
            }
        }
    }

    fn setting_toggled(self: &Rc<Self>, key: &str, on: bool) {
        self.set(|s| match key {
            "amoled" => s.amoled = on,
            "calm" => s.reduce_motion = on,
            "captions-save" => s.save_subtitles = on,
            "extras" => s.download_extras = on,
            "resume" => s.resume_playback = on,
            "autoplay" => s.autoplay_next = on,
            "sponsor" => s.sponsor_block = on,
            "background" => s.background_play = on,
            "history" => s.play_history = on,
            "captions-auto" => s.auto_subtitles = on,
            "cap-bold" => s.caption_style.bold = on,
            "cap-outline" => s.caption_style.outline = on,
            "trending" => s.show_trending = on,
            "notify" => s.notify_completed = on,
            "notify-new" => s.notify_new_videos = on,
            "updates" => s.check_updates = on,
            "usage" => s.usage_reports = on,
            other => log::warn!("no switch {other}"),
        });
        self.settings_changed(key);
    }
    /// Everything that follows a setting.
    fn settings_changed(self: &Rc<Self>, key: &str) {
        let s = self.settings.get();
        match key {
            "amoled" | "calm" | "theme" | "text" | "restore" => self.apply_theme(&s),
            "autoplay" => self.ui.global::<crate::ui::Watch>().set_autoplay(s.autoplay_next),
            _ => {}
        }
        if key.starts_with("cap-") || key == "restore" {
            self.caption_look();
        }
        if matches!(key, "tasks" | "limit" | "restore")
            && let Some(w) = self.works.get()
        {
            w.engine.settings_changed();
        }
        self.fill_settings();
    }

    fn setting_choices(self: &Rc<Self>, key: &str) -> (String, Vec<Line>) {
        let s = self.settings.get();
        let tick = slint::Image::default;
        fn pick(key: &'static str, f: impl Fn(&mut AppSettings) + 'static) -> impl Fn(&Rc<App>) + 'static {
            move |a| {
                a.set(&f);
                a.settings_changed(key);
            }
        }
        match key {
            "theme" => (
                t!("Theme"),
                ThemeMode::ALL
                    .iter()
                    .map(|m| {
                        line(tr(m.label()), tick(), pick("theme", move |s| s.theme_mode = *m)).on(*m == s.theme_mode)
                    })
                    .collect(),
            ),
            "language" => (
                t!("Language"),
                LANGUAGES
                    .iter()
                    .map(|(c, n)| {
                        line(*n, tick(), move |a| {
                            a.set(|s| s.language = (*c).into());
                            crate::text::set_language(c);
                            a.language_changed();
                        })
                        .on(s.language == *c)
                    })
                    .collect(),
            ),
            "tasks" => (
                t!("Downloads at the same time"),
                (1..=8)
                    .map(|n| line(n.to_string(), tick(), pick("tasks", move |s| s.max_tasks = n)).on(n == s.max_tasks))
                    .collect(),
            ),
            "limit" => (
                t!("Speed limit"),
                LIMITS
                    .iter()
                    .map(|n| {
                        line(limit_text(*n), tick(), pick("limit", move |s| s.speed_limit_kbps = *n))
                            .on(*n == s.speed_limit_kbps)
                    })
                    .collect(),
            ),
            "quality" => (
                t!("Usual quality"),
                default_quality::CHOICES
                    .iter()
                    .map(|q| {
                        line(
                            tr(&default_quality::label(q)),
                            tick(),
                            pick("quality", move |s| s.default_quality = (*q).into()),
                        )
                        .on(*q == s.default_quality)
                    })
                    .collect(),
            ),
            "play-quality" => (
                t!("Picture quality"),
                default_quality::HEIGHTS
                    .iter()
                    .rev()
                    .map(|h| {
                        line(format!("{h}p"), tick(), pick("play-quality", move |s| s.play_height = *h))
                            .on(*h == s.play_height)
                    })
                    .collect(),
            ),
            "end" => (
                t!("When a video ends"),
                VideoEndMode::ALL
                    .iter()
                    .map(|m| {
                        line(tr(m.label()), tick(), pick("end", move |s| s.video_end_mode = *m))
                            .on(*m == s.video_end_mode)
                    })
                    .collect(),
            ),
            "step" => (
                t!("Arrow keys jump"),
                [3, 5, 10, 15, 30, 60]
                    .into_iter()
                    .map(|n| {
                        line(t!("{} seconds", n), tick(), pick("step", move |s| s.seek_step_sec = n))
                            .on(n == s.seek_step_sec)
                    })
                    .collect(),
            ),
            "hold" => (
                t!("Speed while holding"),
                [1.25f32, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0]
                    .into_iter()
                    .map(|n| {
                        line(speed_text(n), tick(), pick("hold", move |s| s.hold_speed = n))
                            .on((n - s.hold_speed).abs() < 0.01)
                    })
                    .collect(),
            ),
            "cap-color" => (
                t!("Colour"),
                COLORS
                    .iter()
                    .map(|(n, c)| {
                        line(tr(n), tick(), pick("cap-color", move |s| s.caption_style.text_color = *c))
                            .on(*c == s.caption_style.text_color)
                    })
                    .collect(),
            ),
            "cap-back-color" => (
                t!("Background colour"),
                COLORS
                    .iter()
                    .rev()
                    .map(|(n, c)| {
                        line(tr(n), tick(), pick("cap-back-color", move |s| s.caption_style.background_color = *c))
                            .on(*c == s.caption_style.background_color)
                    })
                    .collect(),
            ),
            "cap-back" => (
                t!("Background"),
                CaptionBackground::ALL
                    .iter()
                    .map(|b| {
                        line(tr(b.label()), tick(), pick("cap-back", move |s| s.caption_style.background = *b))
                            .on(*b == s.caption_style.background)
                    })
                    .collect(),
            ),
            "eq" => {
                let now: [f32; 10] = s.equalizer.try_into().unwrap_or_default();
                let l = PRESETS
                    .iter()
                    .map(|(n, g)| {
                        line(tr(n), tick(), move |a| {
                            a.set_equalizer(*g);
                            a.fill_settings();
                        })
                        .on(now == *g)
                    })
                    .collect();
                (t!("Preset"), l)
            }
            "region" => {
                let set = |c: String| {
                    move |a: &Rc<App>| {
                        a.set(|s| s.content_region = c.clone());
                        a.links.youtube.set_country(if c.is_empty() { "US" } else { &c });
                        a.shelves.borrow_mut().remove("recommended");
                        a.settings_changed("region");
                    }
                };
                let mut l = vec![line(t!("Automatic"), tick(), set(String::new())).on(s.content_region.is_empty())];
                l.extend(
                    COUNTRIES
                        .split('|')
                        .filter_map(|c| c.split_once(' '))
                        .map(|(c, n)| line(tr(n), tick(), set(c.into())).on(c == s.content_region)),
                );
                (t!("Country for suggestions"), l)
            }
            other => {
                log::warn!("no choice {other}");
                (String::new(), Vec::new())
            }
        }
    }

    fn setting_slid(self: &Rc<Self>, key: &str, x: f32, _end: bool) {
        let step = |v: f32, by: f32| (v / by).round() * by;
        if let Some(i) = key.strip_prefix("eq-").and_then(|i| i.parse::<usize>().ok()).filter(|i| *i < 10) {
            let mut g: [f32; 10] = self.settings.get().equalizer.try_into().unwrap_or_default();
            g[i] = step(x * 24.0 - 12.0, 1.0) + 0.0;
            self.set_equalizer(g);
            return self.fill_settings();
        }
        self.set(|s| match key {
            "text" => s.text_scale = step(1.0 + x / 2.0, 0.05),
            "cap-size" => s.caption_style.size = step(0.5 + x * 2.0, 0.05),
            "cap-opacity" => s.caption_style.background_opacity = step(x, 0.05),
            "cap-place" => s.caption_style.position = step(1.0 - x, 0.02),
            other => log::warn!("no slider {other}"),
        });
        self.settings_changed(key);
    }

    fn setting_pressed(self: &Rc<Self>, key: &str) {
        match key {
            "folder" => {
                let now = self.download_folder();
                self.task(crate::system::choose_folder(t!("Where downloads are saved"), now), |a, p| {
                    let Some(p) = p else { return };
                    // Asking the disk is surer than reading its permissions.
                    match tempfile_in(&p) {
                        Ok(()) => {
                            a.set(|s| s.download_dir = p.to_string_lossy().into_owned());
                            a.settings_changed("folder");
                        }
                        Err(_) => a.toast(t!("Files can't be saved in that folder.")),
                    }
                });
            }
            "history-clear" => {
                let mut q = Question::new(
                    t!("Clear the watch history?"),
                    t!("Places where you stopped are forgotten too."),
                    t!("Clear"),
                );
                q.danger = true;
                self.ask(q, |a, _| {
                    a.store.clear_history().map_err(|e| e.to_string())?;
                    a.toast(t!("The history is empty now"));
                    Ok(())
                });
            }
            "vault-pin" => {
                self.run("vault-pin", "");
            }
            "cookies" => self.blocking(qt_bridge::cookies::forget_all, |a, r| match r {
                Ok(()) => a.toast(t!("Deleted. The browser's own menu has “Sign out everywhere” for its pages.")),
                Err(e) => a.toast(tr(&qt_common::errors::friendly(&e.to_string()))),
            }),
            "cache" => {
                self.pictures.forget_all();
                self.links.youtube.forget_all();
                self.blocking(
                    || {
                        crate::pictures::tidy(0);
                        (folder_size(&dirs::cache()), folder_size(&dirs::parts()))
                    },
                    |a, s| {
                        a.setup.sizes.set(Some(s));
                        a.fill_settings();
                        a.toast(t!("Cleared"));
                    },
                );
            }
            "large" => self.go("storage", ""),
            "bin" => self.go("bin", ""),
            "data" => {
                crate::system::open_path(&dirs::data());
            }
            "backup" => self.save_backup(),
            "restore" => self.open_backup(),
            "import" => self.import_old(),
            "ytdlp" => {
                self.busy(Some("ytdlp"));
                let y = self.links.ytdlp.clone();
                self.task(async move { y.update().await }, |a, r| a.tool_came(r.map(|v| t!("yt-dlp {} is ready", v))));
            }
            "repair" => repair(),
            "js" => {
                self.busy(Some("js"));
                let y = self.links.ytdlp.clone();
                self.task(async move { y.need_js().await }, |a, r| {
                    a.tool_came(r.map(|_| t!("The JavaScript engine is ready")))
                });
            }
            "update" => self.check_for_update(true),
            "about" => self.go("about", ""),
            "licences" => self.go("licences", ""),
            "website" => {
                crate::system::open_web(branding::URL);
            }
            "welcome-done" => self.welcome_done(),
            other => log::warn!("no button {other}"),
        }
    }
    fn busy(self: &Rc<Self>, what: Option<&'static str>) {
        *self.setup.busy.borrow_mut() = what;
        self.fill_settings();
    }
    fn tool_came(self: &Rc<Self>, r: Result<String, String>) {
        self.busy(None);
        self.toast(match r {
            Ok(t) => t,
            Err(e) => tr(&qt_common::errors::friendly(&e)),
        });
        self.look_for_tools();
    }

    // Backup.

    fn save_backup(self: &Rc<Self>) {
        let name = format!("QuickTube backup {}.json", chrono::Local::now().format("%Y-%m-%d"));
        self.task(crate::system::save_file(t!("Save a backup"), name), |a, p| {
            if let Some(p) = p {
                a.write_backup(p);
            }
        });
    }
    pub fn write_backup(self: &Rc<Self>, p: std::path::PathBuf) {
        self.busy(Some("backup"));
        let (store, settings) = (self.store.clone(), self.settings.clone());
        self.blocking(
            move || {
                Backup::of(&store, &settings)
                    .and_then(|b| b.encode())
                    .and_then(|t| qt_store::write_atomic(&p, t.as_bytes()))
                    .map_err(|e| e.to_string())
            },
            |a, r| {
                a.busy(None);
                a.toast(match r {
                    Ok(()) => t!("The backup is saved"),
                    Err(e) => tr(&qt_common::errors::friendly(&e)),
                });
            },
        );
    }
    fn open_backup(self: &Rc<Self>) {
        let pick = crate::system::choose_files(t!("Restore a backup"), t!("Backups"), vec!["json".into()]);
        self.task(pick, |a, l| {
            if let Some(p) = l.into_iter().next() {
                a.read_backup(p);
            }
        });
    }
    pub fn read_backup(self: &Rc<Self>, p: std::path::PathBuf) {
        self.busy(Some("restore"));
        self.blocking(
            move || {
                if std::fs::metadata(&p).map_err(|e| e.to_string())?.len() > 200 << 20 {
                    return Err(t!("This file is too large for a backup."));
                }
                let text = std::fs::read_to_string(&p).map_err(|_| t!("This isn't a QuickTube backup."))?;
                Backup::decode(&text).map(Box::new).map_err(|_| t!("This isn't a QuickTube backup."))
            },
            |a, r| {
                a.busy(None);
                match r {
                    Err(e) => a.toast(e),
                    Ok(b) => {
                        let c = b.counts();
                        let parts = [
                            (t!("Playlists"), c.playlists),
                            (t!("Subscriptions"), c.subscriptions),
                            (t!("Watch history"), c.history),
                            (t!("Watch later"), c.watch_later),
                            (t!("Bookmarks"), c.bookmarks),
                            (t!("Sites"), c.sites),
                        ];
                        let text = parts
                            .iter()
                            .filter(|p| p.1 > 0)
                            .map(|(name, n)| format!("{name}: {n}"))
                            .chain([t!("Settings")])
                            .collect::<Vec<_>>()
                            .join("  ·  ");
                        let b = Rc::new(b);
                        a.ask(Question::new(t!("Restore this backup?"), text, t!("Restore")), move |a, _| {
                            b.restore(&a.store, &a.settings).map_err(|e| e.to_string())?;
                            a.set(|_| ());
                            crate::text::set_language(&a.settings.get().language);
                            a.settings_changed("restore");
                            a.language_changed();
                            a.toast(t!("Everything is restored"));
                            Ok(())
                        });
                    }
                }
            },
        );
    }
    fn import_old(self: &Rc<Self>) {
        let Some(db) = qt_store::import::old_app_database() else { return };
        self.busy(Some("import"));
        let store = self.store.clone();
        self.blocking(
            move || store.import_old(&db).map_err(|e| e.to_string()),
            |a, r| {
                a.busy(None);
                match r {
                    Ok(s) => {
                        let n = s.downloads + s.playlists + s.history + s.subscriptions + s.saved;
                        a.toast(match n {
                            0 => t!("Nothing new in the earlier app"),
                            _ => t!("Everything from the earlier app is here now"),
                        });
                        a.refresh_downloads();
                    }
                    Err(e) => {
                        log::warn!("import: {e}");
                        a.toast(t!("The earlier app's list couldn't be read."));
                    }
                }
            },
        );
    }

    /// Everything written by Rust is filled in again; the interface's own words change by themselves.
    fn language_changed(self: &Rc<Self>) {
        self.ui.global::<Setup>().set_sections(model(SECTIONS.iter().map(|s| tr(s).into()).collect()));
        self.apply_theme(&self.settings.get());
        self.shelves.borrow_mut().clear();
        if self.ui.global::<Setup>().get_welcome() {
            return self.fill_welcome();
        }
        for r in self.nav.stack.borrow().iter() {
            r.list.borrow_mut().take();
        }
        self.show_route(true);
    }

    // New versions.

    pub fn check_for_update(self: &Rc<Self>, ask: bool) {
        let mark = dirs::data().join("update-check");
        if !ask {
            let fresh = std::fs::metadata(&mark)
                .and_then(|m| m.modified())
                .is_ok_and(|m| m.elapsed().is_ok_and(|e| e.as_secs() < 86_400));
            if !self.settings.get().check_updates || fresh || std::env::var_os("QT_START").is_some() {
                return;
            }
        } else {
            self.busy(Some("update"));
        }
        let http = self.http.clone();
        self.task(
            async move {
                let v = http
                    .get_json(RELEASES, &[("Accept".into(), "application/vnd.github+json".into())])
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = std::fs::write(&mark, "");
                Ok::<_, String>(newest(&v))
            },
            move |a, r| {
                if ask {
                    a.busy(None);
                }
                match r {
                    Ok(Some((v, url))) if newer(&v, env!("CARGO_PKG_VERSION")) => {
                        a.toast_with(t!("QuickTube Desktop {} is out", v), &t!("Open"), move |_| {
                            crate::system::open_web(&url);
                        })
                    }
                    Ok(_) if ask => a.toast(t!("You have the newest version")),
                    Err(e) if ask => a.toast(tr(&qt_common::errors::friendly(&e))),
                    _ => {}
                }
            },
        );
    }

    // First start.

    pub fn welcome(self: &Rc<Self>) {
        self.ui.global::<Setup>().set_welcome(true);
        self.ui.global::<crate::ui::App>().set_page("welcome".into());
        self.look_at_section();
        self.fill_welcome();
    }
    fn fill_welcome(self: &Rc<Self>) {
        let s = self.settings.get();
        let mut r = Rows { list: Vec::new(), section: 0 };
        r.button(
            "folder",
            t!("Downloads are saved here"),
            self.download_folder().to_string_lossy().into_owned(),
            t!("Change"),
        );
        r.choice("theme", t!("Theme"), String::new(), tr(s.theme_mode.label()));
        r.put("accents", "accents", t!("Colour"), String::new());
        r.choice(
            "language",
            t!("Language"),
            String::new(),
            LANGUAGES.iter().find(|l| l.0 == s.language).map_or("English", |l| l.1).into(),
        );
        if qt_store::import::old_app_database().is_some() {
            r.button(
                "import",
                t!("Bring everything from the earlier QuickTube"),
                t!("Copies its downloads list, playlists, history and subscriptions. The earlier app isn't changed."),
                t!("Copy"),
            )
            .busy = *self.setup.busy.borrow() == Some("import");
        }
        if crate::usage::built_in() {
            r.toggle(
                "usage",
                t!("Anonymous usage and crash reports"),
                t!("Helps to fix what breaks. Never links, titles, searches or file names."),
                s.usage_reports,
            );
        }
        // Only what is missing is worth a line here.
        let x = self.setup.tools.borrow().clone();
        if x.looked && x.player.is_none() {
            r.part_missing(t!("Player (libmpv)"), no_player(&x));
        }
        if x.looked && x.ffmpeg.is_none() {
            r.part_missing("ffmpeg".into(), no_ffmpeg());
        }
        self.put_rows(r.list.into_iter().map(|x| x.1).collect());
    }
    pub fn welcome_done(self: &Rc<Self>) {
        self.ui.global::<Setup>().set_welcome(false);
        self.set(|s| s.onboarded = true);
        self.count("app_start", serde_json::json!({"first": "yes"}));
        self.go("home", "");
    }
}

/// The newest release of this program among all of the project's.
fn newest(v: &serde_json::Value) -> Option<(String, String)> {
    let l = v.as_array()?.iter().filter(|r| r["draft"] != true && r["prerelease"] != true);
    let l = l.filter_map(|r| {
        Some((r["tag_name"].as_str()?.strip_prefix(TAG)?.to_string(), r["html_url"].as_str()?.to_string()))
    });
    l.filter(|r| r.1.starts_with("https://github.com/")).reduce(|a, b| if newer(&b.0, &a.0) { b } else { a })
}

fn tempfile_in(d: &Path) -> std::io::Result<()> {
    let p: PathBuf = d.join(format!(".quicktube-{}", std::process::id()));
    std::fs::OpenOptions::new().write(true).create_new(true).open(&p)?;
    std::fs::remove_file(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_the_newest_version() {
        assert!(newer("1.10.0", "1.9.9") && !newer("1.0.0", "1.0.0"));
        let v = serde_json::json!([
            {"tag_name": "tools-9.0", "html_url": "https://github.com/a/b/releases/9"},
            {"tag_name": "v0.2.0", "html_url": "https://github.com/a/b/releases/2"},
            {"tag_name": "v0.10.0", "html_url": "https://github.com/a/b/releases/10"},
            {"tag_name": "v3.0.0", "html_url": "https://evil.example/", "draft": false},
            {"tag_name": "v4.0.0", "html_url": "https://github.com/a/b/releases/4", "prerelease": true}
        ]);
        assert_eq!(newest(&v).unwrap().0, "0.10.0");
    }
    #[test]
    fn countries_have_names() {
        assert_eq!(country("BD"), "Bangladesh");
        assert!(COUNTRIES.split('|').all(|c| c.split_once(' ').is_some_and(|x| x.0.len() == 2)));
    }
}
