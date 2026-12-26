//! What buttons, menus and links do. Every name the interface uses in `App.run(…)` is handled in `run`.
use crate::app::{self, App, icon};
use crate::home::model;
use crate::popups::{Line, Question, line};
use crate::system;
use crate::text::{many, t, tr};
use crate::ui::{self, Cards, Dl, Home, Search, Suggestion};
use qt_common::urls;
use qt_model::{ItemKind, MediaItem, now_ms};
use slint::{ComponentHandle, Model};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub struct SearchState {
    pub picking: RefCell<String>,
    timer: slint::Timer,
    turn: Cell<u64>,
    focused: Cell<bool>,
    /// The next search is for songs.
    music: Cell<bool>,
    /// Links from the clipboard already offered or used.
    clips: RefCell<Vec<String>>,
}

/// "quicktube://open?url=https%3A…" and "quicktube://https://…" → the link in it.
pub fn unwrap_own_link(s: &str) -> String {
    let Some(rest) = s.strip_prefix("quicktube://").or_else(|| s.strip_prefix("quicktube:")) else {
        return s.to_string();
    };
    let inner = rest.split_once("url=").map_or(rest, |(_, v)| v.split('&').next().unwrap_or(v));
    let mut out = Vec::new();
    let b = inner.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let hex =
            (b[i] == b'%').then(|| inner.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// "https:/x", "https//x" from browsers that tidy addresses.
fn mend(s: &str) -> String {
    for (bad, good) in [("https//", "https://"), ("http//", "http://")] {
        if let Some(r) = s.strip_prefix(bad) {
            return format!("{good}{r}");
        }
    }
    s.to_string()
}

impl App {
    pub fn wire_actions(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.ui.global::<ui::App>().on_run(move |name, arg| {
            if let Some(a) = me.upgrade() {
                a.run(&name, &arg);
            }
        });
        let s = self.ui.global::<Search>();
        let me = Rc::downgrade(self);
        s.on_edited(move |t| {
            if let Some(a) = me.upgrade() {
                a.suggest(&t);
            }
        });
        let me = Rc::downgrade(self);
        s.on_submit(move |t| {
            if let Some(a) = me.upgrade() {
                a.submit(&t);
            }
        });
        let me = Rc::downgrade(self);
        s.on_remove(move |t| {
            if let Some(a) = me.upgrade() {
                let _ = a.store.remove_search(&t);
                a.focus_search();
            }
        });
        let me = Rc::downgrade(self);
        s.on_focus(move |on| {
            let Some(a) = me.upgrade() else { return };
            a.search.focused.set(on);
            if on {
                let t = a.ui.global::<Search>().get_text();
                a.suggest(&t);
            } else {
                // A click on a suggestion takes the focus first.
                slint::Timer::single_shot(Duration::from_millis(220), || {
                    if let Some(a) = app::get()
                        && !a.search.focused.get()
                    {
                        a.ui.global::<Search>().set_open(false);
                    }
                });
            }
        });
        let me = Rc::downgrade(self);
        self.ui.on_dropped(move |e| {
            let Some(a) = me.upgrade() else { return false };
            a.ui.global::<Dl>().set_drop_hint(false);
            match e.data.plain_text() {
                Ok(text) => a.dropped(&text),
                Err(_) => false,
            }
        });
        let me = Rc::downgrade(self);
        self.ui.window().on_close_requested(move || {
            if let Some(a) = me.upgrade() {
                a.remember_window();
                let running = a
                    .store
                    .downloads_by_status(&[qt_model::DownloadStatus::Running, qt_model::DownloadStatus::Merging]);
                let n = running.map(|l| l.len()).unwrap_or(0);
                if n > 0 {
                    let q = Question::new(
                        t!("Quit now?"),
                        many!(
                            n,
                            "A download is running. It stops, and goes on when you open QuickTube again.",
                            "{} downloads are running. They stop, and go on when you open QuickTube again."
                        ),
                        t!("Quit"),
                    );
                    a.ask(q, |_, _| {
                        let _ = slint::quit_event_loop();
                        Ok(())
                    });
                    return slint::CloseRequestResponse::KeepWindowShown;
                }
            }
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        });
    }

    /// Text or files dropped on the window.
    pub fn dropped(self: &Rc<Self>, text: &str) -> bool {
        let first = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or_default();
        if let Some(p) = first.strip_prefix("file://") {
            let p = unwrap_own_link(&format!("quicktube:{p}"));
            return self.open_file(Path::new(&p));
        }
        let links = urls::extract_urls(text);
        match links.len() {
            0 => false,
            1 => {
                self.open_link(&links[0]);
                true
            }
            _ => {
                self.bulk_with(&links.join("\n"));
                true
            }
        }
    }
    /// A file given on the command line or dropped: a list of links, or something to play.
    pub fn open_file(self: &Rc<Self>, p: &Path) -> bool {
        let ends = |e: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
        if ends("txt") {
            match std::fs::metadata(p).is_ok_and(|m| m.len() < 5 << 20).then(|| std::fs::read(p).ok()).flatten() {
                Some(b) => self.bulk_with(&String::from_utf8_lossy(&b)),
                None => self.toast(t!("This file can't be read.")),
            }
            return true;
        }
        let mime = qt_download::library::mime_of(&p.to_string_lossy()).unwrap_or_default();
        if p.is_file() && (mime.starts_with("video/") || mime.starts_with("audio/")) {
            self.play_file(p);
            return true;
        }
        self.toast(t!("QuickTube can't open this file."));
        false
    }

    // Search.

    fn suggest(self: &Rc<Self>, text: &str) {
        let g = self.ui.global::<Search>();
        let q = text.trim().to_string();
        let old = self.store.searches().unwrap_or_default();
        let low = q.to_lowercase();
        let mine: Vec<Suggestion> = old
            .iter()
            .filter(|(s, _)| low.is_empty() || s.to_lowercase().contains(&low) && s.to_lowercase() != low)
            .take(if q.is_empty() { 9 } else { 3 })
            .map(|(s, _)| Suggestion { text: s.as_str().into(), old: true })
            .collect();
        let turn = self.search.turn.get() + 1;
        self.search.turn.set(turn);
        // While the next ones are on their way the old suggestions that still fit stay, so the list doesn't jump.
        let shown = g.get_list();
        let kept = shown.iter().filter(|s| !s.old && !low.is_empty() && s.text.to_lowercase().starts_with(&low));
        let mut now = mine.clone();
        now.extend(kept.take(8));
        g.set_list(model(now));
        g.set_open(self.search.focused.get());
        if q.is_empty() || urls::looks_like_url(&q) {
            return;
        }
        let me = Rc::downgrade(self);
        self.search.timer.start(slint::TimerMode::SingleShot, Duration::from_millis(130), move || {
            let Some(a) = me.upgrade() else { return };
            let (yt, q, mine) = (a.links.youtube.clone(), q.clone(), mine.clone());
            a.task(async move { yt.suggestions(&q).await }, move |a, r| {
                if a.search.turn.get() != turn {
                    return;
                }
                if let Ok(l) = r {
                    let mut all = mine;
                    for s in l {
                        if all.len() < 10 && !all.iter().any(|x| x.text == s.as_str()) {
                            all.push(Suggestion { text: s.into(), old: false });
                        }
                    }
                    let g = a.ui.global::<Search>();
                    g.set_list(model(all));
                    g.set_open(a.search.focused.get());
                }
            });
        });
    }
    /// The search history changed.
    pub fn suggest_old(self: &Rc<Self>) {
        if self.search.focused.get() {
            let t = self.ui.global::<Search>().get_text();
            self.suggest(&t);
        }
    }
    pub fn focus_search(&self) {
        let g = self.ui.global::<Search>();
        g.set_wanted(g.get_wanted() + 1);
    }

    /// Enter in the search field, a link from outside, a clicked suggestion.
    pub fn submit(self: &Rc<Self>, text: &str) {
        let text = mend(unwrap_own_link(text.trim()).trim());
        let g = self.ui.global::<Search>();
        self.search.turn.set(self.search.turn.get() + 1);
        g.set_open(false);
        g.set_at(-1);
        if text.is_empty() {
            return;
        }
        let path = Path::new(text.strip_prefix("file://").unwrap_or(&text));
        if path.is_absolute() && path.exists() {
            self.open_file(path);
            return;
        }
        if let Some(url) = urls::extract_url(&text) {
            g.set_text("".into());
            self.ui.invoke_focus_page();
            self.open_link(&url);
            return;
        }
        g.set_text(text.as_str().into());
        self.ui.invoke_focus_page();
        if self.settings.get().play_history {
            let _ = self.store.add_search(&text, now_ms());
        }
        if self.search.music.take() {
            self.go_chip("search", &text, crate::lists::FILTERS.len() - 1);
        } else {
            self.go("search", &text);
        }
    }

    /// The right thing for a link: watch it here, download it, or show it in the browser.
    pub fn open_link(self: &Rc<Self>, url: &str) {
        self.used_clip(url);
        match qt_youtube::link_kind(url) {
            Some(ItemKind::Video) => {
                self.go("video", url);
                if let Some(l) = qt_youtube::playlist_id(url).filter(|l| !l.starts_with("RD")) {
                    self.queue_from_link(&format!("https://www.youtube.com/playlist?list={l}"), url);
                }
            }
            Some(ItemKind::Playlist) => self.go("list", url),
            Some(ItemKind::Channel) => self.go("channel", url),
            None if qt_youtube::is_youtube(url) => self.go("youtube", ""),
            None if qt_extract::profiles::parse(url).is_some() => self.go("profile", url),
            None if urls::names_one_media(url) || urls::is_media_file(url) => self.open_sheet(url),
            None => {
                self.browse(Some(url));
            }
        }
    }

    pub fn offer_clipboard(self: &Rc<Self>) {
        self.blocking(system::clipboard, |a, text| {
            let link = text.as_deref().and_then(urls::extract_url).filter(|u| {
                let ours = matches!(qt_youtube::link_kind(u), Some(ItemKind::Video | ItemKind::Playlist));
                (ours || !qt_youtube::is_youtube(u) && (urls::names_one_media(u) || urls::is_media_file(u)))
                    && !a.search.clips.borrow().contains(u)
            });
            let h = a.ui.global::<Home>();
            h.set_clip_site(link.as_deref().and_then(urls::host).unwrap_or_default().trim_start_matches("www.").into());
            h.set_clip(link.unwrap_or_default().into());
        });
    }
    fn used_clip(&self, url: &str) {
        let mut c = self.search.clips.borrow_mut();
        c.push(url.to_string());
        if c.len() > 50 {
            c.remove(0);
        }
        self.ui.global::<Home>().set_clip("".into());
    }

    // Cards.

    pub fn open_card(self: &Rc<Self>, list: &str, i: usize) {
        let Some(l) = self.list_of(list) else { return };
        let Some(e) = l.get(i) else { return };
        let item = &e.item;
        match item.kind {
            ItemKind::Channel => return self.go("channel", &item.url),
            ItemKind::Playlist => {
                return match item.url.strip_prefix("local:") {
                    Some(id) => self.go("playlist", id),
                    None => self.go("list", &item.url),
                };
            }
            ItemKind::Video => {}
        }
        match list {
            "queue" | "music-queue" => return self.jump_to(i),
            "games" => {
                system::open_web(&item.url);
                return;
            }
            _ => {}
        }
        if !urls::is_web_link(&item.url) {
            self.play_file(Path::new(&item.url));
        } else if e.card.kind == "song" || e.key.starts_with("music:") {
            let title = if list.starts_with("music-") { String::new() } else { self.list_title() };
            self.play_songs(l.items().into_iter().filter(|i| i.kind == ItemKind::Video).collect(), i, title);
        } else if matches!(list, "list" | "local" | "later") {
            self.play_videos(l.items(), i, self.list_title());
        } else {
            self.open_video(item);
        }
    }
    pub fn open_video(self: &Rc<Self>, i: &MediaItem) {
        if qt_youtube::is_youtube(&i.url) {
            *self.video.hint.borrow_mut() = Some(i.clone());
            self.go("video", &i.url);
        } else {
            self.open_link(&i.url);
        }
    }
    pub fn open_channel_of(self: &Rc<Self>, i: &MediaItem) {
        if let Some(u) = &i.uploader_url {
            self.go("channel", u);
        }
    }
    pub fn download_item(self: &Rc<Self>, i: &MediaItem) {
        match i.kind {
            ItemKind::Video if urls::is_web_link(&i.url) => self.open_sheet_for(i),
            ItemKind::Playlist => self.open_card_url(i),
            _ => {}
        }
    }
    fn open_card_url(self: &Rc<Self>, i: &MediaItem) {
        match i.url.strip_prefix("local:") {
            Some(id) => self.go("playlist", id),
            None => self.go("list", &i.url),
        }
    }
    pub fn share(&self, url: &str) {
        if system::copy(url) {
            self.search.clips.borrow_mut().push(url.to_string());
            self.toast(t!("Link copied"));
        } else {
            self.toast(t!("The clipboard can't be used here."));
        }
    }

    pub fn card_menu(self: &Rc<Self>, list: &str, i: usize, x: f32, y: f32) {
        let Some(e) = self.list_of(list).and_then(|l| l.get(i)) else { return };
        let item = e.item.clone();
        let web = urls::is_web_link(&item.url);
        let song = e.card.kind == "song";
        let mut m: Vec<Line> = Vec::new();
        let (name, at) = (list.to_string(), i);
        m.push(line(if item.kind == ItemKind::Video { t!("Play") } else { t!("Open") }, icon!(self, play), move |a| {
            a.open_card(&name, at)
        }));
        if item.kind == ItemKind::Video && web && e.card.kind != "game" {
            let it = item.clone();
            if self.play.can_queue(song) && !matches!(list, "queue" | "music-queue") {
                m.push(line(t!("Play next"), icon!(self, playlist_play), move |a| a.play_next(&it)));
            }
            let it = item.clone();
            m.push(line(t!("Download"), icon!(self, download), move |a| a.download_item(&it)).apart());
            if !song {
                let it = item.clone();
                let on = self.store.is_saved(&item.url).unwrap_or(false);
                m.push(line(
                    if on { t!("Remove from Watch later") } else { t!("Watch later") },
                    icon!(self, schedule),
                    move |a| a.save_later(&it),
                ));
                let it = item.clone();
                m.push(line(t!("Listen"), icon!(self, headphones), move |a| {
                    a.play_songs(vec![it.clone()], 0, String::new())
                }));
            }
            let it = item.clone();
            m.push(line(t!("Save to playlist"), icon!(self, playlist_add), move |a| {
                a.save_to_playlist(vec![it.clone()], song)
            }));
        }
        if item.uploader_url.is_some() {
            let it = item.clone();
            m.push(line(t!("Go to the channel"), icon!(self, person), move |a| a.open_channel_of(&it)).apart());
        }
        if web {
            let u = item.url.clone();
            m.push(line(t!("Copy link"), icon!(self, content_copy), move |a| a.share(&u)));
            let u = item.url.clone();
            m.push(line(t!("Open in the browser"), icon!(self, open_in_new), move |a| a.browse(Some(&u))));
        } else if item.kind == ItemKind::Video {
            let p = item.url.clone();
            m.push(line(t!("Show in folder"), icon!(self, folder), move |a| a.show_file(&p)));
        }
        let key = e.key.clone();
        match list {
            "watching" => m.push(
                line(t!("Remove from history"), icon!(self, delete), move |a| a.forget_play(vec![key.clone()])).apart(),
            ),
            l if l.starts_with("history") => m.push(
                line(t!("Remove from history"), icon!(self, delete), move |a| a.forget_play(vec![key.clone()])).apart(),
            ),
            "queue" | "music-queue" => {
                m.push(line(t!("Remove from this list"), icon!(self, delete), move |a| a.unqueue(at)).apart())
            }
            "local" => {
                let n = self.list_of(list).map_or(0, |l| l.len());
                let id: i64 = self.listing().and_then(|l| l.arg.parse().ok()).unwrap_or(-1);
                let entry: i64 = key.parse().unwrap_or(-1);
                let go = move |to: usize| {
                    move |a: &Rc<App>| {
                        let _ = a.store.move_playlist_entry(id, entry, to);
                    }
                };
                m.push(line(t!("Move up"), icon!(self, expand_less), go(at.saturating_sub(1))).off(at == 0).apart());
                m.push(line(t!("Move down"), icon!(self, expand_more), go(at + 1)).off(at + 1 >= n));
                m.push(line(t!("Move to the top"), icon!(self, north_west), go(0)).off(at == 0));
                m.push(line(t!("Remove from this playlist"), icon!(self, delete), move |a| {
                    let _ = a.store.remove_playlist_entries(&[entry]);
                }));
            }
            "playlists" | "own-music" => {
                let id: i64 = item.url.trim_start_matches("local:").parse().unwrap_or(-1);
                let name = item.title.clone();
                m.push(line(t!("Rename"), icon!(self, edit), move |a| a.rename_playlist(id, &name)).apart());
                let name = item.title.clone();
                m.push(line(t!("Delete"), icon!(self, delete), move |a| a.delete_playlist(id, &name)).bad());
            }
            _ => {}
        }
        if self.listing().is_some_and(|l| *l.id.borrow() == list) && item.kind == ItemKind::Video {
            let name = list.to_string();
            m.push(
                line(t!("Select"), icon!(self, check_box), move |a| {
                    a.ui.global::<Cards>().invoke_pick(name.as_str().into(), at as i32, false);
                })
                .apart(),
            );
        }
        self.menu_at(x, y, &item.title, m);
    }
    pub fn forget_play(self: &Rc<Self>, keys: Vec<String>) {
        let _ = self.store.remove_history(&keys);
        if self.on_page("history") {
            self.show_route(false);
        }
    }
    fn rename_playlist(self: &Rc<Self>, id: i64, name: &str) {
        let mut q = Question::new(t!("Rename the playlist"), "", t!("Rename"));
        q.field = Some((t!("Name"), name.into()));
        self.ask(q, move |a, r| {
            if r.value.is_empty() {
                return Err(t!("Give it a name."));
            }
            a.store.rename_playlist(id, &r.value).map_err(|e| e.to_string())
        });
    }
    fn delete_playlist(self: &Rc<Self>, id: i64, name: &str) {
        let mut q = Question::new(
            t!("Delete “{}”?", name),
            t!("Only the list goes away. Downloaded files stay."),
            t!("Delete"),
        );
        q.danger = true;
        self.ask(q, move |a, _| {
            a.store.delete_playlist(id).map_err(|e| e.to_string())?;
            if a.on_page("playlist") {
                a.back();
            }
            Ok(())
        });
    }

    /// Asks for one quality and downloads all of them into a folder of their own.
    pub fn download_many(self: &Rc<Self>, name: String, items: Vec<MediaItem>) {
        use qt_download::choices::BatchQuality;
        let links: Vec<String> = items
            .into_iter()
            .filter(|i| i.kind == ItemKind::Video && urls::is_web_link(&i.url))
            .map(|i| i.url)
            .collect();
        if links.is_empty() {
            return self.toast(t!("Nothing to download here."));
        }
        let mut q = Question::new(
            many!(links.len(), "Download 1 video", "Download {} videos"),
            t!("They go into a folder named “{}”.", name),
            t!("Download"),
        );
        q.choices = BatchQuality::ALL
            .iter()
            .map(|b| (format!("{}  ·  {}", tr(b.label()), tr(b.hint())), *b == BatchQuality::P1080))
            .collect();
        self.ask(q, move |a, r| {
            let b = r
                .choices
                .first()
                .and_then(|i| BatchQuality::ALL.get(*i))
                .copied()
                .ok_or_else(|| t!("Choose a quality."))?;
            let w = a.works.get().ok_or_else(|| t!("Downloads aren't ready yet."))?;
            let id = w.bulk.add(&name, &links, b).map_err(|e| e.to_string())?;
            a.pick_none();
            a.toast_with(
                many!(links.len(), "1 link is being looked up", "{} links are being looked up"),
                &t!("Show"),
                move |a| a.go("job", &id.to_string()),
            );
            Ok(())
        });
    }

    fn picked(self: &Rc<Self>, what: &str) {
        let Some(l) = self.list_of(&self.search.picking.borrow()) else { return };
        let chosen = l.chosen();
        let items = || chosen.iter().map(|e| e.item.clone()).collect::<Vec<_>>();
        match what {
            "download" => {
                let title = self.list_title();
                if let [only] = &chosen[..] {
                    self.download_item(&only.item);
                    self.pick_none();
                } else {
                    self.download_many(if title.is_empty() { "QuickTube".into() } else { title }, items());
                }
            }
            "playlist" => {
                self.save_to_playlist(items(), chosen.first().is_some_and(|e| e.card.kind == "song"));
                self.pick_none();
            }
            "copy" => {
                self.share(&items().into_iter().map(|i| i.url).collect::<Vec<_>>().join("\n"));
                self.pick_none();
            }
            "remove" => {
                let page = self.route().map(|r| r.page.clone()).unwrap_or_default();
                match page.as_str() {
                    "history" => self.forget_play(chosen.iter().map(|e| e.key.clone()).collect()),
                    "later" => chosen.iter().for_each(|e| {
                        let _ = self.store.unsave(&e.item.url);
                    }),
                    "playlist" => {
                        let ids: Vec<i64> = chosen.iter().filter_map(|e| e.key.parse().ok()).collect();
                        let _ = self.store.remove_playlist_entries(&ids);
                    }
                    _ => {}
                }
                self.pick_none();
            }
            "all" => {
                let n = l.pick_all(true);
                self.ui.global::<Cards>().set_picked(n as i32);
            }
            _ => self.pick_none(),
        }
    }

    /// Every action the interface names.
    pub fn run(self: &Rc<Self>, name: &str, arg: &str) {
        match name {
            "go" => self.go(arg, ""),
            "back" => {
                self.back();
            }
            "forward" => {
                self.step(1);
            }
            "submit" => self.submit(arg),
            "sheet" => {
                self.used_clip(arg);
                self.open_sheet(arg);
            }
            "clip-dismiss" => self.used_clip(&self.ui.global::<Home>().get_clip()),
            "leave-search" => {
                self.ui.global::<Search>().set_open(false);
                self.ui.invoke_focus_page();
            }
            "narrow" => self.ui.global::<ui::App>().set_narrow(!arg.is_empty()),
            "collapsed" => self.set(|s| s.window.sidebar_collapsed = !arg.is_empty()),
            "panel" => {
                let d = self.ui.global::<Dl>();
                d.set_panel(!d.get_panel());
                self.refresh_downloads();
            }
            "site" => self.open_site(arg),
            "note" => self.note_clicked(),
            "welcome-done" => self.welcome_done(),
            "picked" => self.picked(arg),
            "pick-all" => {
                if let Some(id) = self.listing().map(|l| l.id.borrow().clone()) {
                    self.search.picking.replace(id);
                    self.picked("all");
                }
            }
            "play-all" | "shuffle-all" => {
                let shuffle = name == "shuffle-all";
                let title = self.list_title();
                self.whole_list(move |a, items| a.play_list(items, title, shuffle));
            }
            "download-all" => {
                let title = self.list_title();
                self.whole_list(move |a, items| a.download_many(title, items));
            }
            "import-this" => {
                if let Some(l) = self.listing() {
                    let host = urls::host(&l.arg).unwrap_or_default();
                    self.import(&l.arg, urls::on_domain(&host, "soundcloud.com") || host.starts_with("music."));
                }
            }
            "share-list" => {
                if let Some(l) = self.listing() {
                    self.share(&l.arg);
                }
            }
            "follow-channel" => self.follow_listed(),
            "new-playlist" => {
                let music = self.listing().is_some_and(|l| l.chip.get() == 1);
                self.new_playlist(music, Vec::new());
            }
            "import-playlist" => {
                let clip = system::clipboard()
                    .and_then(|t| urls::extract_url(&t))
                    .filter(|u| qt_youtube::playlist_id(u).is_some());
                self.import_playlist(&clip.unwrap_or_default());
            }
            "playlist-more" => self.playlist_menu(),
            "clear-history" => {
                let mut q = Question::new(
                    t!("Clear the watch history?"),
                    t!("Also forgets where you stopped in every video."),
                    t!("Clear all"),
                );
                q.danger = true;
                self.ask(q, |a, _| {
                    a.store.clear_history().map_err(|e| e.to_string())?;
                    if a.on_page("history") {
                        a.show_route(false);
                    }
                    Ok(())
                });
            }
            "music-find" => {
                self.search.music.set(true);
                self.focus_search();
            }
            "shelf-songs" | "shelf-playlists" => {
                let Some(l) = self.listing() else { return };
                let n = arg.trim_start_matches("music-").parse::<usize>().ok();
                let row = n.and_then(|n| crate::lists::MOODS.get(l.chip.get())?.1.get(n));
                if let Some((_, q, _)) = row {
                    self.go_chip("search", q, if name == "shelf-songs" { 5 } else { 3 });
                }
            }
            "profile-ask" => {
                let clip = system::clipboard()
                    .and_then(|t| urls::extract_url(&t))
                    .filter(|u| qt_extract::profiles::parse(u).is_some());
                let mut q = Question::new(
                    t!("All videos of a profile"),
                    t!("Paste the link of a TikTok, Instagram or Facebook profile."),
                    t!("Show videos"),
                );
                q.field = Some((t!("https://www.tiktok.com/@name"), clip.unwrap_or_default()));
                self.ask(q, |a, r| {
                    let u = urls::extract_url(&r.value).filter(|u| qt_extract::profiles::parse(u).is_some());
                    a.go("profile", &u.ok_or_else(|| t!("That's no profile link."))?);
                    Ok(())
                });
            }
            _ => {
                if !(self.run_video(name, arg) || self.run_downloads(name, arg) || self.run_plain(name, arg)) {
                    log::warn!("no action {name}");
                }
            }
        }
    }

    fn playlist_menu(self: &Rc<Self>) {
        let Some(id) = self.listing().and_then(|l| l.arg.parse::<i64>().ok()) else { return };
        let (n1, n2) = (self.list_title(), self.list_title());
        let m = vec![
            line(t!("Rename"), icon!(self, edit), move |a| a.rename_playlist(id, &n1)),
            line(t!("Copy all links"), icon!(self, content_copy), |a| {
                if let Some(l) = a.listing() {
                    let items = l.cards.borrow().items();
                    a.share(&items.iter().map(|i| i.url.as_str()).collect::<Vec<_>>().join("\n"));
                }
            }),
            line(t!("Delete"), icon!(self, delete), move |a| a.delete_playlist(id, &n2)).bad().apart(),
        ];
        self.menu("", m);
    }

    /// `QT_START`, for tests and launchers.
    pub fn start_place(self: &Rc<Self>, s: &str) {
        let (what, rest) = s.split_once(':').unwrap_or((s, ""));
        match what {
            "video" | "search" | "channel" | "list" | "playlist" | "profile" => self.go(what, rest),
            "sheet" => self.open_sheet(rest),
            "library" => self.go("downloads", ""),
            "ytsearch" => self.go("search", rest),
            "ytshorts" => self.go_chip("search", rest, 2),
            "more" => self.go("tools", ""),
            "play" => {
                self.play_file(Path::new(rest));
            }
            _ => self.go(what, rest),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn own_links() {
        for l in [
            "quicktube://open?url=https%3A%2F%2Fyoutu.be%2Fabc&x=1",
            "quicktube://https://youtu.be/abc",
            "https://youtu.be/abc",
            "quicktube:https://youtu.be/abc",
        ] {
            assert_eq!(unwrap_own_link(l), "https://youtu.be/abc", "{l}");
        }
        assert_eq!(mend(&unwrap_own_link("quicktube://https//youtu.be/abc")), "https://youtu.be/abc");
    }

    /// No button may name an action that isn't there.
    #[test]
    fn every_named_action_is_handled() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |sub: &str| -> String {
            std::fs::read_dir(dir.join(sub))
                .unwrap()
                .flatten()
                .map(|f| std::fs::read_to_string(f.path()).unwrap())
                .collect()
        };
        let (ui, code) = (read("../qt-ui/../qt-ui/ui"), read("src"));
        let named = regex::Regex::new(r#"App\.run\("([a-z-]+)""#).unwrap();
        let shelf = regex::Regex::new(r#"\.button\("([a-z-]+)""#).unwrap();
        let (mut n, mut missing) = (0, Vec::new());
        for c in named.captures_iter(&ui).chain(shelf.captures_iter(&code)) {
            n += 1;
            let arm = regex::Regex::new(&format!(
                r#"(?m)^\s*(\| )?\(?("[a-z-]+" \| )*"{}"( \| "[a-z-]+")*(, [^=]+\))?( if [^=]+)? =>"#,
                &c[1]
            ))
            .unwrap();
            if !arm.is_match(&code) {
                missing.push(c[1].to_string());
            }
        }
        assert!(missing.is_empty(), "not handled: {missing:?}");
        assert!(n > 40);
    }
}
