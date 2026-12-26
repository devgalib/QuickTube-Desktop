//! Pages of tiles, words and simple rows: tools, sites, bulk downloads, help, About, licences, largest files.
use crate::app::{App, Route, icon};
use crate::home::model;
use crate::popups::{Line, Question, line};
use crate::text::{many, t, tr};
use crate::ui::{ChipData, HeadButton, Plain, PlainEntry};
use qt_common::{branding, format, urls};
use qt_download::choices::BatchQuality;
use qt_model::{DownloadStatus as S, DownloadTask};
use qt_store::{BulkItem, BulkStatus};
use slint::ComponentHandle;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

pub struct PlainState {
    quality: Cell<BatchQuality>,
    job: Cell<i64>,
    filter: Cell<usize>,
    help: Cell<usize>,
}
impl Default for PlainState {
    fn default() -> Self {
        Self { quality: Cell::new(BatchQuality::P1080), job: Cell::new(0), filter: Cell::new(0), help: Cell::new(0) }
    }
}

const SOURCE: &str = "https://github.com/devgalib/QuickTube-Desktop";
const HELP: [&str; 7] = ["YouTube", "Facebook", "Instagram", "TikTok", "X", "Other sites", "Many at once"];
const FILTERS: [&str; 5] = ["All", "Downloaded", "On the way", "Skipped", "Not downloaded"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Done,
    Going,
    Skipped,
    Failed,
}
/// Where one link of a bulk download is.
fn step(i: &BulkItem, d: Option<&DownloadTask>) -> (Step, String, f32) {
    let why = |m: &Option<String>, or: String| m.as_deref().map_or(or, tr);
    match i.status {
        BulkStatus::Pending => (Step::Going, t!("Waiting…"), -1.0),
        BulkStatus::Checking => (Step::Going, t!("Looking at the link…"), -1.0),
        BulkStatus::Skipped => (Step::Skipped, why(&i.message, t!("Already downloaded")), -1.0),
        BulkStatus::NotFound | BulkStatus::Failed => (Step::Failed, why(&i.message, t!("Not downloaded")), -1.0),
        BulkStatus::Queued => match d.map(|d| d.status) {
            Some(S::Completed) => (Step::Done, t!("Downloaded"), 1.0),
            Some(S::Failed) => (
                Step::Failed,
                tr(&qt_common::errors::friendly(d.and_then(|d| d.error.as_deref()).unwrap_or_default())),
                -1.0,
            ),
            Some(S::Paused) => (Step::Going, t!("Paused"), -1.0),
            Some(S::Running | S::Merging) => {
                let p = d.map_or(0.0, DownloadTask::progress);
                (Step::Going, t!("Downloading  ·  {} %", (p * 100.0) as i32), p)
            }
            Some(_) => (Step::Going, t!("Waiting…"), -1.0),
            None => (Step::Skipped, t!("Deleted"), -1.0),
        },
    }
}
fn short(link: &str) -> String {
    link.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.").to_string()
}
/// "youtube.com 12 · tiktok.com 3", the most first.
fn per_site(links: &[String]) -> String {
    let mut n: HashMap<String, usize> = HashMap::new();
    for l in links {
        let h = urls::host(l).unwrap_or_default();
        let h = h.trim_start_matches("www.").trim_start_matches("m.").replace("youtu.be", "youtube.com");
        *n.entry(h).or_default() += 1;
    }
    let mut l: Vec<_> = n.into_iter().collect();
    l.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    l.into_iter().take(5).map(|(h, n)| format!("{h} {n}")).collect::<Vec<_>>().join("  ·  ")
}

fn help(which: usize) -> Vec<(String, String)> {
    let copy = |site: &str, how: String| {
        vec![
            (t!("Open {} and find the video", site), t!("In your browser or on your phone")),
            (t!("Copy its link"), how),
            (
                t!("Come back here"),
                t!("QuickTube offers the copied link by itself. Or paste it at the top with Ctrl+V."),
            ),
            (t!("Choose the quality and press Download"), t!("The file is in Downloads as soon as it is finished.")),
        ]
    };
    match which {
        0 => vec![
            (t!("Search at the top, or paste a link"), t!("Videos, shorts, playlists, channels and music work.")),
            (t!("Click a video to watch it"), t!("There is no advertising. Subscribe to channels without an account.")),
            (t!("Press Download"), t!("Choose a quality, only the sound, or only a part of the video.")),
            (t!("Find it in Downloads"), t!("It plays there without the internet.")),
        ],
        1 => copy("Facebook", t!("Press Share under the video, then “Copy link”.")),
        2 => copy(
            "Instagram",
            t!("Press the three dots on the post, then “Copy link”. Private posts need the browser of this app."),
        ),
        3 => copy(
            "TikTok",
            t!(
                "Press the arrow beside the video, then “Copy link”. The video comes without the watermark where TikTok offers it."
            ),
        ),
        4 => copy("X", t!("Press Share under the post, then “Copy link”.")),
        5 => copy(
            &t!("any site with a video"),
            t!(
                "Copy the address of the page. More than a thousand sites work: Vimeo, Dailymotion, SoundCloud, Reddit, Twitch and others."
            ),
        ),
        _ => vec![
            (t!("Open Tools, then Bulk download"), t!("Paste hundreds of links, one per line, or open a text file.")),
            (t!("Choose one quality for all of them"), t!("They are saved in a folder of their own.")),
            (
                t!("Press Download"),
                t!("Links you have already are left out. It goes on where it stopped when you close the app."),
            ),
            (t!("For everything one person posted"), t!("Use Profile videos and paste the link of their profile.")),
        ],
    }
}

fn entry(id: impl Into<String>, title: impl Into<String>, text: impl Into<String>, icon: slint::Image) -> PlainEntry {
    PlainEntry {
        id: id.into().into(),
        title: title.into().into(),
        text: text.into().into(),
        icon,
        value: -1.0,
        ..Default::default()
    }
}

impl App {
    pub fn wire_plain(self: &Rc<Self>) {
        let g = self.ui.global::<Plain>();
        let me = Rc::downgrade(self);
        g.on_chip(move |i| {
            let Some(a) = me.upgrade() else { return };
            if a.on_page("howto") {
                a.plain.help.set(i as usize)
            } else {
                a.plain.filter.set(i as usize)
            }
            a.fill_plain();
        });
        let me = Rc::downgrade(self);
        g.on_quality(move |i| {
            let Some(a) = me.upgrade() else { return };
            if let Some(q) = BatchQuality::ALL.get(i as usize) {
                a.plain.quality.set(*q);
            }
            a.bulk_form();
        });
        let me = Rc::downgrade(self);
        g.on_bulk_edited(move |_| {
            if let Some(a) = me.upgrade() {
                a.bulk_form();
            }
        });
        let me = Rc::downgrade(self);
        g.on_open(move |id| {
            if let Some(a) = me.upgrade() {
                a.plain_open(&id);
            }
        });
        let me = Rc::downgrade(self);
        g.on_menu(move |id, x, y| {
            if let Some(a) = me.upgrade() {
                a.plain_menu(&id, x, y);
            }
        });
        let me = Rc::downgrade(self);
        g.on_site_menu(move |i, x, y| {
            if let Some(a) = me.upgrade() {
                a.site_menu(i as usize, x, y);
            }
        });
    }

    pub fn show_plain(self: &Rc<Self>, r: &Rc<Route>) {
        if r.page == "job" {
            let id = r.arg.parse().unwrap_or(0);
            if self.plain.job.replace(id) != id {
                self.plain.filter.set(0);
            }
        }
        self.fill_plain();
    }

    fn fill_plain(self: &Rc<Self>) {
        let Some(page) = self.route().map(|r| r.page.clone()) else { return };
        let g = self.ui.global::<Plain>();
        g.set_buttons(Default::default());
        g.set_tools(Default::default());
        g.set_sites(Default::default());
        g.set_chips(Default::default());
        g.set_line("".into());
        g.set_body("".into());
        g.set_rows_title("".into());
        g.set_progress(-1.0);
        g.set_bulk(page == "bulk");
        g.set_state("ready".into());
        let b = |action: &str, text: String, icon, main| HeadButton {
            action: action.into(),
            text: text.into(),
            icon,
            main,
            on: false,
        };
        let mut rows = Vec::new();
        match page.as_str() {
            "tools" => {
                g.set_title(t!("Tools").into());
                g.set_tools(model(self.tool_tiles(&[
                    "bulk",
                    "profile",
                    "song-search",
                    "subscriptions",
                    "playlists",
                    "history",
                    "sites",
                    "vault",
                    "bin",
                    "deleted",
                    "storage",
                    "howto",
                    "games",
                    "about",
                ])));
            }
            "sites" => {
                g.set_title(t!("Sites").into());
                g.set_line(t!("Your own shortcuts. Paste a link from any of them at the top to download.").into());
                g.set_sites(model(self.site_tiles(500)));
                g.set_buttons(model(vec![b("site-add", t!("Add a site"), icon!(self, add), true)]));
            }
            "bulk" => {
                g.set_title(t!("Bulk download").into());
                g.set_line(t!("Many links at once, saved in one folder").into());
                self.bulk_form();
                let jobs = self.store.bulk_jobs().unwrap_or_default();
                let tasks = self.tasks_by_id();
                for j in jobs {
                    let l = self.store.bulk_items(j.id).unwrap_or_default();
                    let steps: Vec<Step> = l.iter().map(|i| step(i, tasks.get(&i.download_id)).0).collect();
                    let n = |s: Step| steps.iter().filter(|x| **x == s).count();
                    let (going, failed) = (n(Step::Going), n(Step::Failed));
                    let mut e = entry(
                        j.id.to_string(),
                        &*j.name,
                        t!("{} of {} done", l.len() - going, l.len())
                            + "  ·  "
                            + &tr(BatchQuality::from_name(&j.quality).label()),
                        icon!(self, checklist),
                    );
                    e.state = if going > 0 {
                        "busy"
                    } else if failed > 0 {
                        "bad"
                    } else {
                        "good"
                    }
                    .into();
                    e.value = (l.len() - going) as f32 / l.len().max(1) as f32;
                    e.side = if failed > 0 { t!("{} failed", failed) } else { String::new() }.into();
                    rows.push(e);
                }
                g.set_rows_title(t!("Your bulk downloads").into());
            }
            "job" => rows = self.job_rows(),
            "howto" => {
                let at = self.plain.help.get();
                g.set_title(t!("How to download").into());
                g.set_chips(model(
                    HELP.iter().enumerate().map(|(i, h)| ChipData { text: tr(h).into(), on: i == at }).collect(),
                ));
                rows = help(at)
                    .into_iter()
                    .enumerate()
                    .map(|(i, (a, b))| PlainEntry {
                        number: (i + 1).to_string().into(),
                        ..entry("", a, b, Default::default())
                    })
                    .collect();
            }
            "about" => {
                g.set_title("QuickTube Desktop".into());
                g.set_line(t!("Version {}  ·  {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS).into());
                g.set_body(t!("Watch, listen and download, without an account and without advertising. What you watch, search and download stays on this computer.\n\nDownload only what you may keep: your own videos, free works, or with the permission of whoever made them.").into());
                g.set_buttons(model(vec![
                    b("feedback", t!("Give feedback"), icon!(self, feedback), false),
                    b("website", t!("Website"), icon!(self, public), false),
                ]));
                rows = vec![
                    entry(
                        "licences",
                        t!("Licences"),
                        t!("GPL-3.0, and everything this app is built from"),
                        icon!(self, copyright),
                    ),
                    entry("source", t!("Source code"), short(SOURCE), icon!(self, open_in_new)),
                    entry("data", t!("App data"), qt_common::dirs::data().to_string_lossy(), icon!(self, folder)),
                    entry(
                        "log",
                        t!("Log file"),
                        t!("Send it along when something doesn't work. It holds no links or titles."),
                        icon!(self, info),
                    ),
                ];
            }
            "licences" => {
                g.set_title(t!("Licences").into());
                g.set_body(t!("QuickTube Desktop is free software under the GNU General Public License, version 3 or later. It comes without any warranty. You may share and change it under the same terms.").into());
                rows.push(entry("gpl", "GNU GPL 3.0", t!("Read the whole licence"), icon!(self, copyright)));
                let own = [
                    ("Slint", "GPL-3.0", "https://slint.dev"),
                    ("mpv (libmpv)", "GPL-2.0+ / LGPL-2.1+", "https://mpv.io"),
                    ("FFmpeg", "LGPL-2.1+ / GPL-2.0+", "https://ffmpeg.org"),
                    ("yt-dlp", "Unlicense", "https://github.com/yt-dlp/yt-dlp"),
                    ("QuickJS-ng", "MIT", "https://github.com/quickjs-ng/quickjs"),
                    ("NewPipe Extractor", "GPL-3.0", "https://github.com/TeamNewPipe/NewPipeExtractor"),
                    ("Plus Jakarta Sans", "OFL-1.1", "https://github.com/tokotype/PlusJakartaSans"),
                    ("Material Symbols", "Apache-2.0", "https://fonts.google.com/icons"),
                ];
                rows.extend(own.iter().map(|(n, l, u)| entry(*u, *n, *l, icon!(self, open_in_new))));
                for l in include_str!("../../../assets/licences.txt").lines() {
                    let mut p = l.split('\t');
                    if let (Some(n), Some(v), Some(l)) = (p.next(), p.next(), p.next()) {
                        rows.push(entry(
                            format!("https://crates.io/crates/{n}/{v}"),
                            format!("{n} {v}"),
                            l,
                            icon!(self, open_in_new),
                        ));
                    }
                }
            }
            "storage" => {
                g.set_title(t!("Largest files").into());
                let mut l: Vec<DownloadTask> = self.store.downloads().unwrap_or_default();
                l.retain(|d| d.status == S::Completed && !d.in_vault && d.deleted_at == 0);
                let size = |d: &DownloadTask| std::fs::metadata(&d.file_path).map_or(0, |m| m.len() as i64);
                let mut l: Vec<(i64, DownloadTask)> =
                    l.into_iter().map(|d| (size(&d), d)).filter(|x| x.0 > 0).collect();
                l.sort_by_key(|x| -x.0);
                let all: i64 = l.iter().map(|x| x.0).sum();
                g.set_line(format!("{} · {}", many!(l.len(), "1 file", "{} files"), format::bytes(all)).into());
                if l.is_empty() {
                    g.set_state("empty".into());
                    g.set_note_title(t!("Nothing downloaded yet").into());
                    g.set_note_text("".into());
                }
                for (n, d) in l.into_iter().take(200) {
                    let song = d.mime_type.starts_with("audio/");
                    let mut e = entry(
                        d.id.to_string(),
                        &*d.title,
                        short(&Path::new(&d.file_path).parent().unwrap_or(Path::new("")).to_string_lossy()),
                        if song { icon!(self, music_note) } else { icon!(self, movie) },
                    );
                    e.side = format::bytes(n).into();
                    rows.push(e);
                }
            }
            other => log::warn!("no page {other}"),
        }
        g.set_rows(model(rows));
    }
    fn tasks_by_id(&self) -> HashMap<i64, DownloadTask> {
        self.store.downloads().unwrap_or_default().into_iter().map(|d| (d.id, d)).collect()
    }

    // Bulk.

    pub fn bulk_with(self: &Rc<Self>, text: &str) {
        let links = urls::extract_urls(text);
        if links.is_empty() {
            return self.toast(t!("No links in that file"));
        }
        let g = self.ui.global::<Plain>();
        let old = g.get_bulk_links();
        let all =
            if old.trim().is_empty() { links.join("\n") } else { format!("{}\n{}", old.trim_end(), links.join("\n")) };
        g.set_bulk_links(all.into());
        if self.on_page("bulk") {
            self.bulk_form()
        } else {
            self.go("bulk", "")
        }
        self.toast(if links.len() == 1 { t!("1 link added") } else { t!("{} links added", links.len()) });
    }
    fn bulk_links(&self) -> Vec<String> {
        urls::extract_urls(&self.ui.global::<Plain>().get_bulk_links())
    }
    fn bulk_form(&self) {
        let g = self.ui.global::<Plain>();
        let l = self.bulk_links();
        let count = match l.len() {
            0 => t!("No links yet"),
            1 => t!("1 link"),
            n => t!("{} links", n),
        };
        g.set_bulk_count(if l.is_empty() { count } else { format!("{count}  ·  {}", per_site(&l)) }.into());
        g.set_bulk_button(
            match l.len() {
                0 => t!("Add links to start"),
                1 => t!("Download 1 link"),
                n => t!("Download {} links", n),
            }
            .into(),
        );
        g.set_qualities(model(
            BatchQuality::ALL
                .iter()
                .map(|q| ChipData { text: tr(q.label()).into(), on: *q == self.plain.quality.get() })
                .collect(),
        ));
    }
    pub fn bulk_changed(self: &Rc<Self>) {
        if self.on_page("bulk") || self.on_page("job") {
            self.fill_plain();
        }
    }
    /// The downloads of the open bulk page moved on.
    pub fn job_progress(self: &Rc<Self>) {
        self.bulk_changed();
    }
    fn job_rows(self: &Rc<Self>) -> Vec<PlainEntry> {
        let g = self.ui.global::<Plain>();
        let id = self.plain.job.get();
        let Some(j) = self.store.bulk_job(id).ok().flatten() else {
            g.set_title(t!("Bulk download").into());
            g.set_state("empty".into());
            g.set_note_title(t!("This list was removed").into());
            return Vec::new();
        };
        let tasks = self.tasks_by_id();
        let all: Vec<(BulkItem, (Step, String, f32))> = self
            .store
            .bulk_items(id)
            .unwrap_or_default()
            .into_iter()
            .map(|i| {
                let s = step(&i, tasks.get(&i.download_id));
                (i, s)
            })
            .collect();
        let n = |s: Step| all.iter().filter(|x| x.1.0 == s).count();
        let counts = [all.len(), n(Step::Done), n(Step::Going), n(Step::Skipped), n(Step::Failed)];
        let done = all.len() - counts[2];
        g.set_title(j.name.as_str().into());
        g.set_line((t!("{} of {} done", done, all.len()) + "  ·  " + &t!("folder “{}”", j.folder)).into());
        if counts[2] > 0 {
            g.set_progress(done as f32 / all.len().max(1) as f32);
        }
        let mut b = Vec::new();
        if counts[4] > 0 {
            b.push(HeadButton {
                action: "bulk-retry".into(),
                text: t!("Try {} again", counts[4]).into(),
                icon: icon!(self, refresh),
                main: true,
                on: false,
            });
        }
        b.push(HeadButton {
            action: "bulk-folder".into(),
            text: t!("Open folder").into(),
            icon: icon!(self, folder),
            main: false,
            on: false,
        });
        b.push(HeadButton {
            action: "bulk-remove".into(),
            text: t!("Remove").into(),
            icon: icon!(self, delete),
            main: false,
            on: false,
        });
        g.set_buttons(model(b));
        let at = self.plain.filter.get();
        g.set_chips(model(
            FILTERS
                .iter()
                .zip(counts)
                .enumerate()
                .map(|(i, (f, n))| ChipData { text: format!("{} {n}", tr(f)).into(), on: i == at })
                .collect(),
        ));
        let want = [None, Some(Step::Done), Some(Step::Going), Some(Step::Skipped), Some(Step::Failed)][at.min(4)];
        let rows: Vec<PlainEntry> = all
            .into_iter()
            .filter(|x| want.is_none_or(|w| x.1.0 == w))
            .map(|(i, (s, text, value))| {
                let title = i
                    .title
                    .clone()
                    .or_else(|| tasks.get(&i.download_id).map(|d| d.title.clone()))
                    .unwrap_or_else(|| short(&i.link));
                let pic = match s {
                    Step::Done => icon!(self, check_circle),
                    Step::Going => icon!(self, schedule),
                    Step::Skipped => icon!(self, download_done),
                    Step::Failed => icon!(self, error),
                };
                let mut e = entry(i.id.to_string(), title, text, pic);
                e.state = match s {
                    Step::Done => "good",
                    Step::Going => "busy",
                    Step::Failed => "bad",
                    Step::Skipped => "",
                }
                .into();
                e.value = value;
                e.side = urls::host(&i.link).unwrap_or_default().trim_start_matches("www.").into();
                e
            })
            .collect();
        if rows.is_empty() {
            g.set_state("empty".into());
            g.set_note_title(t!("No links with this status").into());
            g.set_note_text("".into());
        }
        rows
    }

    fn plain_open(self: &Rc<Self>, id: &str) {
        let Some(page) = self.route().map(|r| r.page.clone()) else { return };
        match (page.as_str(), id) {
            (_, "") => {}
            ("bulk", id) => self.go("job", id),
            ("job", id) => {
                let i = id.parse().ok().and_then(|i| self.store.bulk_item(i).ok().flatten());
                let Some(i) = i else { return };
                match self.store.download(i.download_id).ok().flatten() {
                    Some(d) => self.open_download(&d),
                    None => self.open_link(&i.link),
                }
            }
            ("storage", id) => {
                if let Some(d) = id.parse().ok().and_then(|i| self.store.download(i).ok().flatten()) {
                    self.open_download(&d);
                }
            }
            (_, "licences") => self.go("licences", ""),
            (_, "source") => {
                crate::system::open_web(SOURCE);
            }
            (_, "gpl") => {
                crate::system::open_web("https://www.gnu.org/licenses/gpl-3.0.html");
            }
            (_, "data") => {
                crate::system::open_path(&qt_common::dirs::data());
            }
            (_, "log") => {
                crate::system::show_in_folder(&qt_common::dirs::data().join("log.txt"));
            }
            (_, link) => {
                crate::system::open_web(link);
            }
        }
    }
    fn plain_menu(self: &Rc<Self>, id: &str, x: f32, y: f32) {
        let Some(page) = self.route().map(|r| r.page.clone()) else { return };
        let me = id.to_string();
        let mut m: Vec<Line> = vec![line(t!("Open"), icon!(self, open_in_new), {
            let me = me.clone();
            move |a| a.plain_open(&me)
        })];
        match page.as_str() {
            "bulk" => {
                let j = me.parse().unwrap_or(0);
                m.push(line(t!("Remove this list"), icon!(self, delete), move |a| a.remove_job(j)).bad().apart());
            }
            "job" => {
                let Some(i) = me.parse().ok().and_then(|i| self.store.bulk_item(i).ok().flatten()) else { return };
                let l = i.link.clone();
                m.push(line(t!("Copy link"), icon!(self, content_copy), move |a| a.share(&l)));
                m.push(line(t!("Open in the browser"), icon!(self, public), move |a| a.browse(Some(&i.link))));
            }
            "storage" => {
                let Some(d) = me.parse().ok().and_then(|i| self.store.download(i).ok().flatten()) else { return };
                m.push(line(t!("Show in folder"), icon!(self, folder), move |a| a.show_file(&d.file_path)));
                m.push(
                    line(t!("Move to the recycle bin"), icon!(self, delete), move |a| {
                        let (Some(w), Ok(i)) = (a.works.get(), me.parse()) else { return };
                        let e = w.engine.clone();
                        a.task(async move { e.delete(&[i]).await.is_ok() }, |a, _| a.fill_plain());
                    })
                    .bad()
                    .apart(),
                );
            }
            _ if id.is_empty() => return,
            _ => {}
        }
        self.menu_at(x, y, "", m);
    }
    fn remove_job(self: &Rc<Self>, id: i64) {
        let mut q =
            Question::new(t!("Remove this list?"), t!("Files already downloaded stay in the folder."), t!("Remove"));
        q.danger = true;
        self.ask(q, move |a, _| {
            a.store.delete_bulk(id).map_err(|e| e.to_string())?;
            if a.on_page("job") {
                a.back();
            }
            Ok(())
        });
    }

    // Sites.

    pub fn sites_changed(self: &Rc<Self>) {
        if self.on_page("sites") {
            self.fill_plain();
        }
    }
    pub fn open_site(self: &Rc<Self>, url: &str) {
        if url == qt_model::BUILT_IN_YOUTUBE_URL {
            self.go("youtube", "");
        } else {
            self.browse(Some(url));
        }
    }
    fn site_menu(self: &Rc<Self>, i: usize, x: f32, y: f32) {
        let l = self.store.sites().unwrap_or_default();
        let Some(s) = l.get(i) else { return };
        let (u, u2, id) = (s.url.clone(), s.url.clone(), s.id);
        let mut m = vec![line(t!("Open"), icon!(self, open_in_new), move |a| a.open_site(&u))];
        if s.url != qt_model::BUILT_IN_YOUTUBE_URL {
            m.push(line(t!("Copy link"), icon!(self, content_copy), move |a| a.share(&u2)));
        }
        let ids: Vec<i64> = l.iter().map(|s| s.id).collect();
        let swap = |to: usize| {
            let mut ids = ids.clone();
            let x = ids.remove(i);
            ids.insert(to, x);
            move |a: &Rc<App>| {
                let _ = a.store.order_sites(&ids);
            }
        };
        if i > 0 {
            m.push(line(t!("Move left"), icon!(self, arrow_back), swap(i - 1)).apart());
        }
        if i + 1 < l.len() {
            let x = line(t!("Move right"), icon!(self, arrow_forward), swap(i + 1));
            m.push(if i > 0 { x } else { x.apart() });
        }
        if !s.built_in {
            m.push(
                line(t!("Remove"), icon!(self, delete), move |a| {
                    let _ = a.store.delete_sites(&[id]);
                })
                .bad()
                .apart(),
            );
        }
        self.menu_at(x, y, &s.name, m);
    }
    fn add_site(self: &Rc<Self>) {
        let mut q = Question::new(t!("Add a site"), "", t!("Add"));
        q.field = Some((t!("Address, like vimeo.com"), String::new()));
        q.field_2 = Some(t!("Name (you may leave it empty)"));
        self.ask(q, |a, r| {
            let u = if r.value.contains("://") { r.value.clone() } else { format!("https://{}", r.value) };
            let host = urls::host(&u)
                .filter(|h| h.contains('.') && urls::is_web_link(&u))
                .ok_or_else(|| t!("That's not a web address."))?;
            let name = if r.value_2.trim().is_empty() {
                let h = host.trim_start_matches("www.").split('.').next().unwrap_or_default().to_string();
                h[..1].to_uppercase() + &h[1..]
            } else {
                r.value_2.trim().to_string()
            };
            match a.store.add_site(&name, &u) {
                Ok(true) => Ok(()),
                Ok(false) => Err(t!("This site is there already.")),
                Err(e) => Err(e.to_string()),
            }
        });
    }

    pub fn run_plain(self: &Rc<Self>, name: &str, _arg: &str) -> bool {
        let g = self.ui.global::<Plain>();
        match name {
            "site-add" => self.add_site(),
            "bulk-file" => {
                let pick = crate::system::choose_files(
                    t!("Open a list of links"),
                    t!("Text files"),
                    vec!["txt".into(), "csv".into()],
                );
                self.task(pick, |a, l| {
                    if let Some(p) = l.first() {
                        match std::fs::metadata(p)
                            .is_ok_and(|m| m.len() < 5 << 20)
                            .then(|| std::fs::read(p).ok())
                            .flatten()
                        {
                            Some(b) => a.bulk_with(&String::from_utf8_lossy(&b)),
                            None => a.toast(t!("This file can't be read.")),
                        }
                    }
                });
            }
            "bulk-clear" => {
                g.set_bulk_links("".into());
                self.bulk_form();
            }
            "bulk-start" => {
                let l = self.bulk_links();
                let Some(w) = self.works.get() else { return true };
                if l.is_empty() {
                    self.toast(t!("Paste some links first."));
                    return true;
                }
                match w.bulk.add(&g.get_bulk_name(), &l, self.plain.quality.get()) {
                    Ok(id) => {
                        g.set_bulk_links("".into());
                        g.set_bulk_name("".into());
                        self.go("job", &id.to_string());
                    }
                    Err(e) => self.toast(tr(&qt_common::errors::friendly(&e.to_string()))),
                }
            }
            "bulk-retry" => {
                let id = self.plain.job.get();
                if let Some(w) = self.works.get() {
                    // Links that were found but whose download failed are downloads now.
                    for i in self.store.bulk_items(id).unwrap_or_default() {
                        if self.store.download(i.download_id).ok().flatten().is_some_and(|d| d.status == S::Failed) {
                            let _ = w.engine.resume(i.download_id);
                        }
                    }
                    let _ = w.bulk.retry(id);
                }
            }
            "bulk-folder" => {
                if let Some(j) = self.store.bulk_job(self.plain.job.get()).ok().flatten() {
                    let d = self.download_folder().join(j.folder);
                    crate::system::open_path(if d.is_dir() { &d } else { d.parent().unwrap_or(&d) });
                }
            }
            "bulk-remove" => self.remove_job(self.plain.job.get()),
            "feedback" => {
                crate::system::open_web(&format!("{SOURCE}/issues"));
            }
            "website" => {
                crate::system::open_web(branding::URL);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_the_links_of_each_site() {
        let l = ["https://youtu.be/a", "https://www.youtube.com/watch?v=b", "https://www.tiktok.com/@a/video/1"]
            .map(String::from);
        assert_eq!(per_site(&l), "youtube.com 2  ·  tiktok.com 1");
    }
    #[test]
    fn every_help_page_has_steps() {
        assert!((0..HELP.len()).all(|i| help(i).len() == 4));
    }
}
