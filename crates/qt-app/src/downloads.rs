//! The downloads page, its panel, the recycle bin, deleted downloads and the vault.
use crate::app::{self, App, Route, icon};
use crate::home::model;
use crate::pictures::{Pictures, Shape};
use crate::popups::{Line, Question, line};
use crate::text::{many, t, tr};
use crate::ui::{ChipData, Dl, HeadButton, Item};
use qt_common::{format, pin, urls};
use qt_download::choices::{BatchQuality, pick};
use qt_model::{ContentType, DeletedDownload, DownloadStatus as S, DownloadTask, download_later, now_ms};
use slint::{ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Rows whose pictures are only asked for when seen.
pub struct Items {
    list: RefCell<Vec<(Item, String)>>,
    notify: ModelNotify,
    pictures: Rc<Pictures>,
    me: Weak<Self>,
}
impl Items {
    fn new(p: &Rc<Pictures>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            list: RefCell::default(),
            notify: ModelNotify::default(),
            pictures: p.clone(),
            me: me.clone(),
        })
    }
    /// Only rows that changed are drawn again.
    fn set(&self, new: Vec<(Item, String)>) {
        let same = {
            let old = self.list.borrow();
            old.len() == new.len() && old.iter().zip(&new).all(|(a, b)| a.0.id == b.0.id)
        };
        if !same {
            *self.list.borrow_mut() = new;
            return self.notify.reset();
        }
        let changed: Vec<usize> =
            self.list.borrow().iter().zip(&new).enumerate().filter(|(_, (a, b))| a.0 != b.0).map(|(i, _)| i).collect();
        *self.list.borrow_mut() = new;
        changed.into_iter().for_each(|i| self.notify.row_changed(i));
    }
}
impl Model for Items {
    type Data = Item;
    fn row_count(&self) -> usize {
        self.list.borrow().len()
    }
    fn row_data(&self, i: usize) -> Option<Item> {
        let (mut x, pic) = self.list.borrow().get(i)?.clone();
        let me = self.me.clone();
        let got = self.pictures.get(&pic, if x.song { Shape::SmallSquare } else { Shape::Tile }, move || {
            if let Some(m) = me.upgrade() {
                m.notify.row_changed(i);
            }
        });
        x.picture = got.unwrap_or_default();
        Some(x)
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

#[derive(Default)]
pub struct DlState {
    items: RefCell<Option<Rc<Items>>>,
    active: RefCell<Option<Rc<Items>>>,
    filter: Cell<usize>,
    find: RefCell<String>,
    picked: RefCell<BTreeSet<String>>,
    last: RefCell<String>,
    /// The vault stays open until its page is left.
    open: Cell<bool>,
    tick: slint::Timer,
    order: RefCell<(String, bool)>,
}
const FILTERS: [&str; 5] = ["All", "Videos", "Music", "Downloading", "Failed"];

fn is_song(d: &DownloadTask) -> bool {
    d.content == ContentType::Audio
}
fn size_of(d: &DownloadTask) -> i64 {
    d.total_bytes.max(0) + d.audio_total_bytes.max(0)
}
/// "3:20 left".
fn time_left(d: &DownloadTask, speed: i64) -> Option<String> {
    let left = size_of(d) - d.downloaded_bytes - d.audio_downloaded_bytes;
    (speed > 0 && left > 0 && d.total_bytes > 0).then(|| t!("{} left", format::duration((left / speed).max(1))))
}

impl App {
    pub fn wire_downloads(self: &Rc<Self>) {
        let g = self.ui.global::<Dl>();
        let (items, active) = (Items::new(&self.pictures), Items::new(&self.pictures));
        g.set_items(ModelRc::from(items.clone() as Rc<dyn Model<Data = Item>>));
        g.set_active(ModelRc::from(active.clone() as Rc<dyn Model<Data = Item>>));
        *self.dl.items.borrow_mut() = Some(items);
        *self.dl.active.borrow_mut() = Some(active);
        *self.dl.order.borrow_mut() = ("date".into(), true);
        let me = Rc::downgrade(self);
        g.on_chip(move |i| {
            let Some(a) = me.upgrade() else { return };
            a.dl.filter.set(i as usize);
            if let Some(r) = a.route() {
                r.chip.set(i as usize);
            }
            a.set_scroll("downloads", 0.0);
            a.fill_downloads();
        });
        let me = Rc::downgrade(self);
        g.on_search(move |t| {
            let Some(a) = me.upgrade() else { return };
            *a.dl.find.borrow_mut() = t.to_lowercase();
            a.set_scroll("downloads", 0.0);
            a.fill_downloads();
        });
        let me = Rc::downgrade(self);
        g.on_order(move |k| {
            let Some(a) = me.upgrade() else { return };
            {
                let mut o = a.dl.order.borrow_mut();
                let down = if o.0 == k.as_str() { !o.1 } else { k != "name" };
                *o = (k.to_string(), down);
                let g = a.ui.global::<Dl>();
                g.set_sort(k);
                g.set_down(down);
            }
            a.fill_downloads();
        });
        let me = Rc::downgrade(self);
        g.on_open(move |id| {
            if let Some(a) = me.upgrade() {
                a.open_row(&id);
            }
        });
        let me = Rc::downgrade(self);
        g.on_act(move |w, id| {
            if let Some(a) = me.upgrade() {
                a.dl_act(&w, &id);
            }
        });
        let me = Rc::downgrade(self);
        g.on_menu(move |id, x, y| {
            if let Some(a) = me.upgrade() {
                a.dl_menu(&id, x, y);
            }
        });
        let me = Rc::downgrade(self);
        g.on_pick(move |id, range| {
            if let Some(a) = me.upgrade() {
                a.dl_pick(&id, range);
            }
        });
    }

    pub fn show_downloads(self: &Rc<Self>, r: &Rc<Route>) {
        let g = self.ui.global::<Dl>();
        self.dl.picked.borrow_mut().clear();
        g.set_kind(r.page.as_str().into());
        self.dl.filter.set(r.chip.get());
        self.dl.find.borrow_mut().clear();
        g.set_find("".into());
        if r.page == "vault" && !self.dl.open.get() {
            self.unlock_vault();
        }
        self.fill_downloads();
    }

    /// Something changed in the list or its progress.
    pub fn refresh_downloads(self: &Rc<Self>) {
        let active =
            self.store.downloads_by_status(&[S::Queued, S::Running, S::Merging, S::WaitingNetwork]).unwrap_or_default();
        let now = now_ms();
        let going: Vec<&DownloadTask> = active
            .iter()
            .filter(|d| {
                matches!(d.status, S::Running | S::Merging)
                    || d.status == S::Queued && !download_later::waiting(d.start_after, now)
            })
            .collect();
        let g = self.ui.global::<Dl>();
        g.set_running(going.len() as i32);
        let (done, all) = going
            .iter()
            .filter(|d| d.total_bytes > 0)
            .fold((0, 0), |(a, b), d| (a + d.downloaded_bytes + d.audio_downloaded_bytes, b + size_of(d)));
        g.set_total(if all > 0 { (done as f32 / all as f32).clamp(0.0, 1.0) } else { 0.0 });
        let speed: i64 = self.works.get().map_or(0, |w| going.iter().map(|d| w.engine.speed(d.id)).sum());
        g.set_speed(if speed > 0 { format::speed(speed) } else { String::new() }.into());
        if g.get_panel() {
            let mut l = self.store.downloads().unwrap_or_default();
            l.retain(|d| !d.in_vault && d.deleted_at == 0);
            l.sort_by_key(|d| (d.status == S::Completed, -d.created_at.max(d.completed_at)));
            l.truncate(40);
            let rows = l.iter().map(|d| self.row(d)).collect();
            if let Some(m) = &*self.dl.active.borrow() {
                m.set(rows);
            }
        }
        if self.route().is_some_and(|r| matches!(r.page.as_str(), "downloads" | "bin" | "deleted" | "vault")) {
            self.fill_downloads();
        }
        self.home_changed();
        self.job_progress();
        // Speed and time left also change when nothing is written to the list.
        if going.is_empty() {
            self.dl.tick.stop();
        } else if !self.dl.tick.running() {
            let me = Rc::downgrade(self);
            self.dl.tick.start(slint::TimerMode::Repeated, Duration::from_millis(900), move || {
                if let Some(a) = me.upgrade() {
                    a.refresh_downloads();
                }
            });
        }
    }

    fn row(&self, d: &DownloadTask) -> (Item, String) {
        let speed = self.works.get().map_or(0, |w| w.engine.speed(d.id));
        let gone = d.status == S::Completed && !Path::new(&d.file_path).exists();
        let percent = |p: f32| format!("{} %", (p * 100.0) as i32);
        let part = d.progress();
        let done_bytes = || format::bytes(d.downloaded_bytes + d.audio_downloaded_bytes);
        let kind = if is_song(d) {
            t!("Music")
        } else if d.content == ContentType::Image {
            t!("Photo")
        } else if d.content == ContentType::Other {
            Path::new(&d.file_path).extension().map_or_else(|| t!("File"), |e| e.to_string_lossy().to_uppercase())
        } else {
            d.quality.clone().unwrap_or_else(|| t!("Video"))
        };
        let (state, status, main) = match d.status {
            S::Completed if gone => ("failed", t!("The file is gone"), "again"),
            S::Completed => ("done", kind.clone(), "play"),
            S::Running if d.total_bytes > 0 => (
                "running",
                [Some(percent(part)), time_left(d, speed)].into_iter().flatten().collect::<Vec<_>>().join("  ·  "),
                "pause",
            ),
            S::Running => ("running", t!("{} so far", done_bytes()), "pause"),
            S::Merging => ("finishing", t!("Finishing…"), "pause"),
            S::Queued if download_later::waiting(d.start_after, now_ms()) => {
                ("waiting", t!("Starts at {}", clock(d.start_after)), "pause")
            }
            S::Queued => ("waiting", t!("Waiting…"), "pause"),
            S::WaitingNetwork => ("waiting", t!("Waiting for the internet"), "pause"),
            S::Paused => ("paused", t!("Paused  ·  {}", percent(part)), "resume"),
            S::Failed => {
                ("failed", tr(&qt_common::errors::friendly(d.error.as_deref().unwrap_or("Download failed"))), "retry")
            }
        };
        let id = d.id.to_string();
        let main = if d.deleted_at > 0 { "restore" } else { main };
        let when = if d.deleted_at > 0 {
            d.deleted_at
        } else if d.completed_at > 0 {
            d.completed_at
        } else {
            d.created_at
        };
        let status = if d.deleted_at > 0 {
            let left = qt_download::library::BIN_DAYS - (now_ms() - d.deleted_at) / 86_400_000;
            many!(left.max(0), "Gone for good in 1 day", "Gone for good in {} days")
        } else {
            status
        };
        let picture = d.thumbnail.clone().filter(|t| urls::is_web_link(t)).unwrap_or_else(|| {
            if d.status == S::Completed && !gone { format!("file:{}", d.file_path) } else { String::new() }
        });
        let picture = if d.in_vault { String::new() } else { picture };
        let item = Item {
            picked: self.dl.picked.borrow().contains(&id),
            id: id.into(),
            title: d.title.as_str().into(),
            status: status.into(),
            state: state.into(),
            progress: part,
            speed: if d.status == S::Running && speed > 0 { format::speed(speed) } else { String::new() }.into(),
            size: if size_of(d) > 0 { format::bytes(size_of(d)) } else { String::new() }.into(),
            date: crate::lists::day_name(when).into(),
            badge: if d.duration_sec > 0 && !is_song(d) { format::duration(d.duration_sec) } else { String::new() }
                .into(),
            song: is_song(d),
            picture: Default::default(),
            main: main.into(),
        };
        (item, picture)
    }
    fn deleted_row(&self, d: &DeletedDownload) -> (Item, String) {
        let id = d.id.to_string();
        let song = d.mime_type.starts_with("audio/");
        let item = Item {
            picked: self.dl.picked.borrow().contains(&id),
            id: id.into(),
            title: d.title.as_str().into(),
            status: if song { t!("Music") } else { d.quality.clone().unwrap_or_else(|| t!("Video")) }.into(),
            state: "missing".into(),
            size: if d.size_bytes > 0 { format::bytes(d.size_bytes) } else { String::new() }.into(),
            date: crate::lists::day_name(d.deleted_at).into(),
            song,
            main: "again".into(),
            ..Default::default()
        };
        (item, d.thumbnail.clone().unwrap_or_default())
    }

    fn fill_downloads(self: &Rc<Self>) {
        let Some(page) = self.route().map(|r| r.page.clone()) else { return };
        let g = self.ui.global::<Dl>();
        let find = self.dl.find.borrow().clone();
        let fits = |t: &str| find.is_empty() || t.to_lowercase().contains(&find);
        let (sort, down) = self.dl.order.borrow().clone();
        let b = |action: &str, text: String, icon, main| HeadButton {
            action: action.into(),
            text: text.into(),
            icon,
            main,
            on: false,
        };
        let mut buttons = Vec::new();
        let (title, mut line);

        let rows: Vec<(Item, String)> = if page == "deleted" {
            let mut l = self.store.deleted_history().unwrap_or_default();
            l.retain(|d| fits(&d.title));
            match sort.as_str() {
                "name" => l.sort_by_key(|d| d.title.to_lowercase()),
                "size" => l.sort_by_key(|d| d.size_bytes),
                _ => l.sort_by_key(|d| d.deleted_at),
            }
            if down {
                l.reverse();
            }
            title = t!("Deleted downloads");
            line = t!("Files that are gone. “Download again” gets them with fresh links.");
            if !l.is_empty() {
                buttons.push(b("deleted-clear", t!("Clear list"), icon!(self, delete_sweep), false));
            }
            l.iter().map(|d| self.deleted_row(d)).collect()
        } else {
            let mut l = if page == "bin" { self.store.trash() } else { self.store.downloads() }.unwrap_or_default();
            l.retain(|d| {
                fits(&d.title)
                    && match page.as_str() {
                        "vault" => d.in_vault && self.dl.open.get(),
                        "bin" => true,
                        _ => !d.in_vault && d.deleted_at == 0,
                    }
            });
            let whole = l.len();
            let total: i64 = l.iter().filter(|d| d.status == S::Completed).map(size_of).sum();
            if page == "downloads" {
                let f = self.dl.filter.get();
                l.retain(|d| match f {
                    1 => d.content == ContentType::Video && d.status == S::Completed,
                    2 => is_song(d) && d.status == S::Completed,
                    3 => d.status.is_active() || d.status == S::Paused,
                    4 => d.status == S::Failed,
                    _ => true,
                });
            }
            match sort.as_str() {
                "name" => l.sort_by_key(|d| d.title.to_lowercase()),
                "size" => l.sort_by_key(size_of),
                _ => l.sort_by_key(|d| d.deleted_at.max(d.completed_at).max(d.created_at)),
            }
            if down {
                l.reverse();
            }
            // What is still on its way comes first.
            l.sort_by_key(|d| d.status == S::Completed);
            line = if whole == 0 {
                String::new()
            } else {
                format!("{} · {}", many!(whole, "1 file", "{} files"), format::bytes(total))
            };
            match page.as_str() {
                "bin" => {
                    title = t!("Recycle bin");
                    line = t!("Files stay here for 30 days.");
                    if whole > 0 {
                        buttons.push(b("bin-empty", t!("Empty"), icon!(self, delete_sweep), false));
                    }
                }
                "vault" => {
                    title = t!("Vault");
                    line = t!("Hidden from file managers and galleries, not encrypted.");
                    if self.dl.open.get() {
                        buttons.push(b("vault-pin", t!("Change PIN"), icon!(self, edit), false));
                        buttons.push(b("vault-lock", t!("Lock"), icon!(self, lock), false));
                    }
                }
                _ => {
                    title = t!("Downloads");
                    if l.iter().any(|d| d.status.is_active()) {
                        buttons.push(b("pause-all", t!("Pause all"), icon!(self, pause), false));
                    } else if l.iter().any(|d| d.status == S::Paused) {
                        buttons.push(b("resume-all", t!("Continue all"), icon!(self, download), false));
                    }
                    buttons.push(b("open-folder", t!("Open folder"), icon!(self, folder), false));
                    buttons.push(b("dl-more", t!("More"), icon!(self, more_horiz), false));
                }
            }
            l.iter().map(|d| self.row(d)).collect()
        };
        g.set_title(title.into());
        g.set_line(line.into());
        g.set_buttons(model(buttons));
        let f = self.dl.filter.get();
        g.set_chips(model(if page == "downloads" {
            FILTERS.iter().enumerate().map(|(i, x)| ChipData { text: tr(x).into(), on: i == f }).collect()
        } else {
            Vec::new()
        }));
        self.dl_note(&page, &find);
        g.set_picked(self.dl.picked.borrow().len() as i32);
        let n = rows.len();
        if let Some(m) = &*self.dl.items.borrow() {
            m.set(rows);
        }
        g.set_count(n as i32);
    }
    fn dl_note(&self, page: &str, find: &str) {
        let g = self.ui.global::<Dl>();
        let (i, a, b, c) = match page {
            _ if !find.is_empty() => (icon!(self, search), t!("Nothing with that name"), String::new(), String::new()),
            "bin" => (
                icon!(self, delete),
                t!("The recycle bin is empty"),
                t!("Files you delete wait here for 30 days."),
                String::new(),
            ),
            "deleted" => (
                icon!(self, restore),
                t!("Nothing here"),
                t!("Files deleted for good, or outside the app, are listed here so you can get them again."),
                String::new(),
            ),
            "vault" if !self.dl.open.get() => {
                (icon!(self, lock), t!("The vault is locked"), t!("Your PIN opens it."), t!("Open"))
            }
            "vault" => (
                icon!(self, lock_open),
                t!("Nothing hidden"),
                t!(
                    "Right-click a download and choose “Hide in vault”. The file moves into the app's own folder. It is hidden, not encrypted."
                ),
                String::new(),
            ),
            _ if self.dl.filter.get() == 4 => {
                (icon!(self, check_circle), t!("Nothing failed"), String::new(), String::new())
            }
            _ if self.dl.filter.get() == 3 => {
                (icon!(self, download_done), t!("Nothing is downloading"), String::new(), String::new())
            }
            _ => (
                icon!(self, download),
                t!("Nothing downloaded yet"),
                t!("Paste a video's link at the top, or press Download on any video."),
                t!("Find videos"),
            ),
        };
        g.set_note_icon(i);
        g.set_note_title(a.into());
        g.set_note_text(b.into());
        g.set_note_button(c.into());
    }

    fn ids(&self, id: &str) -> Vec<i64> {
        if id == "*" {
            self.dl.picked.borrow().iter().filter_map(|i| i.parse().ok()).collect()
        } else {
            id.parse().into_iter().collect()
        }
    }
    fn dl_pick(self: &Rc<Self>, id: &str, range: bool) {
        {
            let mut p = self.dl.picked.borrow_mut();
            let last = self.dl.last.replace(id.to_string());
            if range && !last.is_empty() {
                let all: Vec<String> = self
                    .dl
                    .items
                    .borrow()
                    .as_ref()
                    .map(|m| m.list.borrow().iter().map(|x| x.0.id.to_string()).collect())
                    .unwrap_or_default();
                if let (Some(a), Some(b)) = (all.iter().position(|x| *x == last), all.iter().position(|x| x == id)) {
                    p.extend(all[a.min(b)..=a.max(b)].iter().cloned());
                }
            } else if !p.remove(id) {
                p.insert(id.to_string());
            }
        }
        self.fill_downloads();
    }

    fn open_row(self: &Rc<Self>, id: &str) {
        if self.on_page("deleted") {
            return self.dl_act("again", id);
        }
        let Some(d) = id.parse().ok().and_then(|i| self.store.download(i).ok().flatten()) else { return };
        if d.deleted_at > 0 {
            return self.toast(t!("Put it back first, then it can be played."));
        }
        self.open_download(&d);
    }
    pub fn open_download(self: &Rc<Self>, d: &DownloadTask) {
        match d.status {
            S::Completed if !Path::new(&d.file_path).exists() => self.toast(t!("This file is gone.")),
            S::Completed if d.content == ContentType::Image => {
                crate::system::open_path(Path::new(&d.file_path));
            }
            // It could be a program: only shown, never started from here.
            S::Completed if d.content == ContentType::Other => self.show_file(&d.file_path),
            S::Completed => self.play_file(Path::new(&d.file_path)),
            S::Failed => self.dl_act("retry", &d.id.to_string()),
            _ => {
                if let Some(u) = &d.page_url {
                    self.open_link(u);
                }
            }
        }
    }

    fn dl_act(self: &Rc<Self>, what: &str, id: &str) {
        let Some(w) = self.works.get() else { return };
        let e = w.engine.clone();
        let ids = self.ids(id);
        let mut keep = false;
        match what {
            "play" => {
                let l: Vec<_> = ids
                    .iter()
                    .filter_map(|i| self.store.download(*i).ok().flatten())
                    .filter(|d| d.status == S::Completed)
                    .collect();
                if let Some(d) = l.first() {
                    self.open_download(d);
                }
            }
            "pause" => ids.iter().for_each(|i| {
                let _ = e.pause(*i);
            }),
            "resume" | "retry" => {
                ids.iter().for_each(|i| {
                    let _ = e.resume(*i);
                });
                self.check_online();
            }
            "cancel" => {
                self.task(
                    async move {
                        for i in ids {
                            let _ = e.cancel(i).await;
                        }
                    },
                    |a, ()| a.refresh_downloads(),
                );
            }
            "delete" => match self.route().map(|r| r.page.clone()).as_deref() {
                Some("bin") => {
                    let mut q = Question::new(
                        t!("Delete for good?"),
                        many!(
                            ids.len(),
                            "1 file is removed from the disk. This can't be undone.",
                            "{} files are removed from the disk. This can't be undone."
                        ),
                        t!("Delete"),
                    );
                    q.danger = true;
                    self.ask(q, move |a, _| {
                        let (e, ids) = (e.clone(), ids.clone());
                        a.task(async move { e.delete_for_good(&ids).await.err().map(|e| e.to_string()) }, |a, r| {
                            a.after_files(r)
                        });
                        Ok(())
                    });
                }
                Some("deleted") => {
                    let _ = self.store.remove_deleted_history(&ids);
                }
                _ => {
                    // A file that plays can't be moved on every system.
                    let playing = self.play.file();
                    if let Some(p) = playing
                        && ids
                            .iter()
                            .filter_map(|i| self.store.download(*i).ok().flatten())
                            .any(|d| Path::new(&d.file_path) == p)
                    {
                        self.player_run("stop");
                    }
                    let back = ids.clone();
                    let n = ids.len();
                    let unfinished: Vec<i64> = ids
                        .iter()
                        .copied()
                        .filter(|i| self.store.download(*i).ok().flatten().is_some_and(|d| d.status != S::Completed))
                        .collect();
                    let e2 = e.clone();
                    self.task(
                        async move {
                            for i in &unfinished {
                                let _ = e.cancel(*i).await;
                            }
                            let done: Vec<i64> = ids.into_iter().filter(|i| !unfinished.contains(i)).collect();
                            let r = if done.is_empty() { Ok(()) } else { e.delete(&done).await };
                            (r.err().map(|e| e.to_string()), done.len())
                        },
                        move |a, (r, done)| {
                            if r.is_none() && done > 0 {
                                a.toast_with(
                                    if n == 1 {
                                        t!("Moved to the recycle bin")
                                    } else {
                                        t!("{} moved to the recycle bin", n)
                                    },
                                    &t!("Undo"),
                                    move |a| {
                                        let (e, back) = (e2.clone(), back.clone());
                                        a.task(
                                            async move { e.restore(&back).await.err().map(|e| e.to_string()) },
                                            |a, r| a.after_files(r),
                                        );
                                    },
                                );
                                a.refresh_downloads();
                            } else {
                                a.after_files(r);
                            }
                        },
                    );
                }
            },
            "restore" => {
                self.task(async move { e.restore(&ids).await.err().map(|e| e.to_string()) }, |a, r| {
                    if r.is_none() {
                        a.toast(t!("Put back"));
                    }
                    a.after_files(r);
                });
            }
            "hide" | "unhide" => {
                let hide = what == "hide";
                if hide && self.settings.get().vault_pin.is_none() {
                    return self.new_pin(move |a| a.move_vault(ids.clone(), true));
                }
                self.move_vault(ids, hide);
            }
            "again" => self.download_again(&ids),
            "all" => {
                let all: Vec<String> = self
                    .dl
                    .items
                    .borrow()
                    .as_ref()
                    .map(|m| m.list.borrow().iter().map(|x| x.0.id.to_string()).collect())
                    .unwrap_or_default();
                self.dl.picked.borrow_mut().extend(all);
                keep = true;
            }
            _ => {}
        }
        if id == "*" && !keep {
            self.dl.picked.borrow_mut().clear();
        }
        self.refresh_downloads();
    }
    fn after_files(self: &Rc<Self>, error: Option<String>) {
        if let Some(e) = error {
            self.toast(tr(&qt_common::errors::friendly(&e)));
        }
        self.refresh_downloads();
    }
    fn move_vault(self: &Rc<Self>, ids: Vec<i64>, hide: bool) {
        let Some(w) = self.works.get() else { return };
        let e = w.engine.clone();
        self.task(async move { e.hide(&ids, hide).await.err().map(|e| e.to_string()) }, move |a, r| {
            if r.is_none() {
                a.toast(if hide { t!("Hidden in the vault") } else { t!("Back in your downloads") });
            }
            a.after_files(r);
        });
    }

    /// Fresh links for files that are gone; the same quality as before.
    fn download_again(self: &Rc<Self>, ids: &[i64]) {
        type Old = (i64, Option<String>, String, Option<String>, String);
        let old: Vec<Old> = if self.on_page("deleted") {
            let l = self.store.deleted_history().unwrap_or_default();
            l.into_iter()
                .filter(|d| ids.contains(&d.id))
                .map(|d| (d.id, d.page_url, d.url, d.quality, d.mime_type))
                .collect()
        } else {
            ids.iter()
                .filter_map(|i| self.store.download(*i).ok().flatten())
                .map(|d| (d.id, d.page_url, d.url, d.quality, d.mime_type))
                .collect()
        };
        if let [(_, page, url, _, _)] = &old[..] {
            return self.open_sheet(page.as_deref().unwrap_or(url));
        }
        let Some(w) = self.works.get() else { return };
        self.toast(many!(old.len(), "Getting 1 file again", "Getting {} files again"));
        let (links, engine, store) = (self.links.clone(), w.engine.clone(), self.store.clone());
        self.task(
            async move {
                let mut failed = 0;
                for (id, page, url, quality, mime) in old {
                    let link = page.unwrap_or(url);
                    let f = links.resolve(&link, &[]).await;
                    let height: i32 =
                        quality.as_deref().and_then(|q| q.trim_end_matches('p').parse().ok()).unwrap_or(1080);
                    let o = if mime.starts_with("audio/") {
                        pick(&f.options, BatchQuality::Audio)
                    } else {
                        f.options
                            .iter()
                            .filter(|o| o.height > 0 && o.height <= height)
                            .max_by_key(|o| o.height)
                            .or_else(|| pick(&f.options, BatchQuality::P1080))
                    };
                    let src = qt_download::choices::Source {
                        title: f.title.clone(),
                        page_url: Some(f.page_url.clone()),
                        thumbnail: f.thumbnail.clone(),
                        duration_sec: f.duration_sec,
                        headers: f.headers.clone(),
                    };
                    match o.map(|o| engine.enqueue(&qt_download::choices::request(o, &src))) {
                        Some(Ok(_)) => {
                            let _ = store.remove_deleted_history(&[id]);
                        }
                        _ => failed += 1,
                    }
                }
                failed
            },
            |a, failed| {
                if failed > 0 {
                    a.toast(t!("{} couldn't be found any more", failed));
                }
                a.refresh_downloads();
            },
        );
    }

    fn dl_menu(self: &Rc<Self>, id: &str, x: f32, y: f32) {
        let mut m: Vec<Line> = Vec::new();
        let act = |what: &'static str| {
            let id = id.to_string();
            move |a: &Rc<App>| a.dl_act(what, &id)
        };
        if self.on_page("deleted") {
            let d = self.store.deleted_history().unwrap_or_default().into_iter().find(|d| d.id.to_string() == id);
            let Some(d) = d else { return };
            m.push(line(t!("Download again"), icon!(self, download), act("again")));
            if let Some(u) = d.page_url.clone() {
                m.push(line(t!("Copy link"), icon!(self, content_copy), move |a| a.share(&u)));
            }
            m.push(line(t!("Remove from this list"), icon!(self, delete), act("delete")).apart());
            return self.menu_at(x, y, &d.title, m);
        }
        let Some(d) = id.parse().ok().and_then(|i| self.store.download(i).ok().flatten()) else { return };
        if d.deleted_at > 0 {
            m.push(line(t!("Put back"), icon!(self, restore), act("restore")));
            m.push(line(t!("Delete for good"), icon!(self, delete_forever), act("delete")).bad().apart());
            return self.menu_at(x, y, &d.title, m);
        }
        let there = d.status == S::Completed && Path::new(&d.file_path).exists();
        match d.status {
            S::Completed if there => m.push(line(t!("Play"), icon!(self, play), act("play"))),
            S::Completed => m.push(line(t!("Download again"), icon!(self, download), act("again"))),
            S::Failed => m.push(line(t!("Try again"), icon!(self, refresh), act("retry"))),
            S::Paused => m.push(line(t!("Continue"), icon!(self, download), act("resume"))),
            _ => m.push(line(t!("Pause"), icon!(self, pause), act("pause"))),
        }
        if there {
            let p = PathBuf::from(&d.file_path);
            m.push(line(t!("Open with another program"), icon!(self, open_in_new), move |_| {
                crate::system::open_path(&p);
            }));
            if !d.in_vault {
                let p = d.file_path.clone();
                m.push(line(t!("Show in folder"), icon!(self, folder), move |a| a.show_file(&p)));
            }
        }
        if let Some(u) = d.page_url.clone().filter(|u| urls::is_web_link(u)) {
            let u2 = u.clone();
            m.push(
                line(t!("Go to the video's page"), icon!(self, public), move |a| {
                    if qt_youtube::is_youtube(&u) {
                        a.open_link(&u);
                    } else {
                        crate::system::open_web(&u);
                    }
                })
                .apart(),
            );
            m.push(line(t!("Copy link"), icon!(self, content_copy), move |a| a.share(&u2)));
        }
        if d.status == S::Failed {
            let e = d.error.clone().unwrap_or_default();
            m.push(line(t!("What went wrong"), icon!(self, info), move |a| {
                a.ask(Question::new(t!("What went wrong"), tr(&qt_common::errors::friendly(&e)), t!("OK")), |_, _| {
                    Ok(())
                })
            }));
        }
        if there {
            let name = d.title.clone();
            let i = d.id;
            m.push(line(t!("Rename"), icon!(self, edit), move |a| a.rename_download(i, &name)).apart());
            if d.in_vault {
                m.push(line(t!("Take out of the vault"), icon!(self, lock_open), act("unhide")));
            } else {
                m.push(line(t!("Hide in vault"), icon!(self, lock), act("hide")));
            }
        }
        let i = id.to_string();
        m.push(line(t!("Select"), icon!(self, check_box), move |a| a.dl_pick(&i, false)));
        m.push(
            if d.status == S::Completed {
                line(t!("Move to the recycle bin"), icon!(self, delete), act("delete"))
            } else {
                line(t!("Cancel download"), icon!(self, close), act("cancel"))
            }
            .bad()
            .apart(),
        );
        self.menu_at(x, y, &d.title, m);
    }
    fn rename_download(self: &Rc<Self>, id: i64, name: &str) {
        let mut q = Question::new(t!("Rename the file"), "", t!("Rename"));
        q.field = Some((t!("Name"), name.into()));
        self.ask(q, move |a, r| {
            if r.value.is_empty() {
                return Err(t!("Give it a name."));
            }
            let Some(w) = a.works.get() else { return Ok(()) };
            let (e, n) = (w.engine.clone(), r.value.clone());
            a.task(async move { e.rename(id, &n).await.err().map(|e| e.to_string()) }, |a, r| a.after_files(r));
            Ok(())
        });
    }

    // Vault.

    fn unlock_vault(self: &Rc<Self>) {
        let Some(hash) = self.settings.get().vault_pin else {
            return self.new_pin(|a| {
                a.dl.open.set(true);
                a.refresh_downloads();
            });
        };
        let mut q = Question::new(t!("Vault"), t!("Your PIN"), t!("Open"));
        q.field = Some((t!("PIN"), String::new()));
        q.secret = true;
        self.ask(q, move |a, r| {
            if !pin::matches(&r.value, &hash) {
                // Guessing is slow on purpose.
                std::thread::sleep(Duration::from_millis(400));
                return Err(t!("That's not the PIN."));
            }
            a.dl.open.set(true);
            a.refresh_downloads();
            Ok(())
        });
    }
    fn new_pin(self: &Rc<Self>, then: impl Fn(&Rc<App>) + 'static) {
        let mut q = Question::new(
            t!("Choose a PIN for the vault"),
            t!(
                "Files in the vault move into the app's own folder. They are hidden, not encrypted: someone who knows where to look can still find them. A forgotten PIN can't be shown again."
            ),
            t!("Save"),
        );
        q.field = Some((t!("4 to 12 digits"), String::new()));
        q.field_2 = Some(t!("Once more"));
        q.secret = true;
        self.ask(q, move |a, r| {
            if !(4..=12).contains(&r.value.len()) || !r.value.chars().all(|c| c.is_ascii_digit()) {
                return Err(t!("Use 4 to 12 digits."));
            }
            if r.value != r.value_2 {
                return Err(t!("The two aren't the same."));
            }
            let h = pin::hash(&r.value).ok_or_else(|| t!("That didn't work. Try again."))?;
            a.set(|s| s.vault_pin = Some(h));
            then(a);
            Ok(())
        });
    }

    pub fn run_downloads(self: &Rc<Self>, name: &str, _arg: &str) -> bool {
        let engine = self.works.get().map(|w| w.engine.clone());
        match name {
            "dl-grid" => {
                let g = self.ui.global::<Dl>();
                g.set_grid(!g.get_grid());
                g.set_at(0.0);
            }
            "dl-note" => {
                if self.on_page("vault") {
                    self.unlock_vault();
                } else {
                    self.go("youtube", "");
                }
            }
            "pause-all" => {
                let _ = engine.map(|e| e.pause_all());
            }
            "resume-all" => {
                let _ = engine.map(|e| e.resume_all());
            }
            "open-folder" => {
                let d = self.download_folder();
                let _ = std::fs::create_dir_all(&d);
                crate::system::open_path(&d);
            }
            "dl-more" => {
                let m = vec![
                    line(t!("Look for files in the folder"), icon!(self, refresh), |a| {
                        let Some(w) = a.works.get() else { return };
                        let e = w.engine.clone();
                        a.blocking(
                            move || (e.archive_missing().unwrap_or(0), e.find_files().unwrap_or(0)),
                            |a, (gone, new)| {
                                a.toast(t!("{} new files found, {} are gone", new, gone));
                                a.refresh_downloads();
                            },
                        );
                    }),
                    line(t!("Bulk downloads"), icon!(self, checklist), |a| a.go("bulk", "")),
                    line(t!("Recycle bin"), icon!(self, delete), |a| a.go("bin", "")).apart(),
                    line(t!("Deleted downloads"), icon!(self, restore), |a| a.go("deleted", "")),
                    line(t!("Vault"), icon!(self, lock), |a| a.go("vault", "")),
                ];
                self.menu("", m);
            }
            "bin-empty" => {
                self.dl_act("all", "*");
                self.dl_act("delete", "*");
            }
            "deleted-clear" => {
                let mut q = Question::new(
                    t!("Clear this list?"),
                    t!("Only the list goes away; the files are gone already."),
                    t!("Clear"),
                );
                q.danger = true;
                self.ask(q, |a, _| a.store.clear_deleted_history().map_err(|e| e.to_string()));
            }
            "vault-pin" => {
                self.new_pin(|a| a.toast(t!("The PIN is changed")));
            }
            "vault-lock" => {
                self.dl.open.set(false);
                self.refresh_downloads();
            }
            _ => return false,
        }
        self.refresh_downloads();
        true
    }
    pub fn download_folder(&self) -> PathBuf {
        let s = self.settings.get().download_dir;
        if s.is_empty() { qt_common::dirs::downloads() } else { PathBuf::from(s) }
    }

    /// A notice when a download ends and the window isn't in front.
    pub fn watch_downloads(self: &Rc<Self>) {
        let Some(w) = self.works.get() else { return };
        let mut rx = w.engine.finished();
        self.rt.spawn(async move {
            while let Ok(id) = rx.recv().await {
                app::on_ui(move |a| a.finished(id));
            }
        });
        self.refresh_downloads();
    }
    fn finished(self: &Rc<Self>, id: i64) {
        self.pictures.try_again();
        self.refresh_downloads();
        let Some(d) = self.store.download(id).ok().flatten() else { return };
        self.count_download(&d);
        use slint::winit_030::WinitWindowAccessor;
        let front = self.ui.window().with_winit_window(|w| w.has_focus()).unwrap_or(false);
        let ok = d.status == S::Completed;
        if front {
            if ok {
                self.toast_with(t!("Downloaded: {}", d.title), &t!("Play"), move |a| {
                    if let Some(d) = a.store.download(id).ok().flatten() {
                        a.open_download(&d);
                    }
                });
            } else if d.status == S::Failed {
                self.toast_with(t!("A download failed"), &t!("Show"), |a| a.go("downloads", ""));
            }
        } else if self.settings.get().notify_completed && matches!(d.status, S::Completed | S::Failed) {
            let head = if ok { t!("Downloaded") } else { t!("Download failed") };
            crate::system::notify(&head, &d.title, move || {
                app::on_ui(move |a| {
                    if let Some(d) = a.store.download(id).ok().flatten() {
                        a.open_download(&d);
                    }
                });
            });
        }
    }
}

fn clock(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn says_how_long_it_takes() {
        let d = DownloadTask { total_bytes: 1000, downloaded_bytes: 400, ..Default::default() };
        assert_eq!(time_left(&d, 10).as_deref(), Some("01:00 left"));
        assert_eq!(time_left(&d, 0), None);
    }
}
