//! The running app: one object on the window's thread. Slow work runs elsewhere and comes back here.
use crate::cards::{CardList, Watched};
use crate::lists::Listing;
use crate::pictures::Pictures;
use crate::playback::Playback;
use crate::popups::Popups;
use crate::ui::{self, AppWindow};
use crate::{single, snapshot, system, text};
use qt_common::dirs;
use qt_download::{Config, Engine, bulk::Bulk};
use qt_extract::LinkResolver;
use qt_feed::Feed;
use qt_model::AppSettings;
use qt_net::relay::Relay;
use qt_store::{SettingsStore, Store, Topic};
use slint::{ComponentHandle, Image};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

thread_local!(static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) });

pub fn get() -> Option<Rc<App>> {
    APP.with(|a| a.borrow().clone())
}
/// From any thread: runs `f` on the window's thread.
pub fn on_ui(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(a) = get() {
            f(&a);
        }
    });
}

/// One place in the back/forward list.
pub struct Route {
    pub page: String,
    pub arg: String,
    pub at: Cell<f32>,
    pub list: RefCell<Option<Rc<Listing>>>,
    /// Which chip, section or filter was open.
    pub chip: Cell<usize>,
}
#[derive(Default)]
pub struct Nav {
    pub stack: RefCell<Vec<Rc<Route>>>,
    pub at: Cell<usize>,
    /// Memory is going to be given back soon.
    tidy: Cell<bool>,
}

/// Parts that need the background: made right after the window shows.
pub struct Works {
    pub engine: Engine,
    pub bulk: Bulk,
    pub relay: Relay,
}

pub struct App {
    pub ui: AppWindow,
    pub rt: tokio::runtime::Handle,
    pub http: qt_net::Http,
    pub links: LinkResolver,
    pub store: Store,
    pub settings: SettingsStore,
    pub feed: Arc<Feed>,
    pub works: OnceCell<Works>,
    pub pictures: Rc<Pictures>,
    pub nav: Nav,
    /// Card lists outside the list page, by name.
    pub shelves: RefCell<HashMap<String, Rc<CardList>>>,
    pub watched: RefCell<Watched>,
    pub popups: Popups,
    pub play: Playback,
    pub search: crate::actions::SearchState,
    pub sheet: crate::sheet::SheetState,
    pub dl: crate::downloads::DlState,
    pub setup: crate::settings::SetupState,
    pub plain: crate::plain::PlainState,
    pub video: crate::video::VideoState,
    pub calm: Cell<bool>,
    pub offline: Cell<bool>,
    pub usage: crate::usage::Usage,
    saving: slint::Timer,
    pub started: Instant,
}

/// `icon!(app, play)`: a picture from the icon set.
macro_rules! icon {
    ($a:expr, $n:ident) => {
        ::paste::paste! { slint::ComponentHandle::global::<$crate::ui::Icons>(&$a.ui).[<get_ $n>]() }
    };
}
pub(crate) use icon;

pub fn run(link: Option<String>, only: single::Only, started: Instant) -> Result<(), Box<dyn std::error::Error>> {
    let runtime =
        tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().thread_name("work").build()?;
    let _inside = runtime.enter();
    let settings = SettingsStore::open(&dirs::data().join("settings.json"));
    let store = Store::open(&dirs::data().join("quicktube.db"))?;
    let s = settings.get();
    let w = s.window.clone();
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .with_winit_window_attributes_hook(move |a| {
            use slint::winit_030::winit::dpi::{LogicalSize, PhysicalPosition};
            let a = a.with_maximized(w.maximized);
            match (w.x, w.y) {
                (Some(x), Some(y)) => a.with_position(PhysicalPosition::new(x, y)),
                _ => a,
            }
            .with_inner_size(LogicalSize::new(w.width.max(360.0), w.height.max(560.0)))
        })
        .select()?;
    let _ = slint::set_xdg_app_id("quicktube-desktop");
    let http = qt_net::Http::new()?;
    let links = LinkResolver::new(http.clone()).with_sessions(Arc::new(qt_bridge::cookies::header));
    links.youtube.set_country(&s.content_region);
    let ui = AppWindow::new()?;
    text::set_language(&s.language);
    let pictures = Rc::new(Pictures::new(runtime.handle(), http.clone()));
    let feed = Arc::new(Feed { youtube: Arc::new(links.youtube.clone()), store: Arc::new(store.clone()) });
    let app = Rc::new(App {
        rt: runtime.handle().clone(),
        http,
        links,
        store,
        settings,
        feed,
        works: OnceCell::new(),
        pictures,
        nav: Nav::default(),
        shelves: RefCell::default(),
        watched: RefCell::default(),
        popups: Popups::default(),
        play: Playback::default(),
        search: Default::default(),
        sheet: Default::default(),
        dl: Default::default(),
        setup: Default::default(),
        plain: Default::default(),
        video: Default::default(),
        calm: Cell::new(false),
        offline: Cell::new(false),
        usage: Default::default(),
        saving: slint::Timer::default(),
        started,
        ui,
    });
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    if let Ok(size) = std::env::var("QT_SIZE") {
        app.resize(&size);
    } else {
        app.ui.window().set_size(slint::LogicalSize::new(s.window.width.max(360.0), s.window.height.max(560.0)));
    }
    app.ui.set_collapsed(s.window.sidebar_collapsed);
    app.ui.global::<ui::App>().set_version(env!("CARGO_PKG_VERSION").into());
    app.apply_theme(&s);
    app.wire_popups();
    app.wire_actions();
    app.wire_keys();
    app.wire_lists();
    app.wire_player();
    app.wire_video();
    app.wire_sheet();
    app.wire_downloads();
    app.wire_settings();
    app.wire_plain();
    app.load_watched();
    if s.onboarded {
        app.go("home", "")
    } else {
        app.welcome()
    }
    app.ui.show()?;
    app.pictures.scale.set(app.ui.window().scale_factor());

    only.listen(|link| {
        on_ui(move |a| {
            use slint::winit_030::WinitWindowAccessor;
            a.ui.window().with_winit_window(|w| {
                w.set_minimized(false);
                w.focus_window();
            });
            if qt_bridge::is_ask(&link) {
                a.asked(&link);
            } else if !link.is_empty() {
                a.submit(&link);
            }
        });
    });
    // The window is drawn first; everything else starts behind it.
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        if let Some(a) = get() {
            a.start_works(link);
        }
    });
    snapshot::plan(&app);
    slint::run_event_loop_until_quit()?;
    app.play.stop_all(&app);
    let _ = app.settings.save();
    if let Some(w) = app.works.get() {
        runtime.block_on(async { tokio::time::timeout(Duration::from_secs(4), w.engine.shut_down()).await.ok() });
    }
    APP.with(|a| *a.borrow_mut() = None);
    drop(app);
    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(())
}

impl App {
    /// Runs `work` in the background, then `then` with its result on the window's thread.
    pub fn task<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce(&Rc<App>, T) + 'static,
    ) -> tokio::task::AbortHandle {
        let h = self.rt.spawn(work);
        let abort = h.abort_handle();
        let _ = slint::spawn_local(async move {
            if let Ok(v) = h.await
                && let Some(a) = get()
            {
                then(&a, v);
            }
        });
        abort
    }
    /// The same for work that blocks: reading folders, the database's long questions.
    pub fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&Rc<App>, T) + 'static,
    ) {
        self.task(async move { tokio::task::spawn_blocking(work).await.ok() }, move |a, r| {
            if let Some(v) = r {
                then(a, v);
            }
        });
    }

    fn start_works(self: &Rc<Self>, link: Option<String>) {
        let (store, settings, http, links) =
            (self.store.clone(), self.settings.clone(), self.http.clone(), self.links.clone());
        self.task(
            async move {
                let relay = Relay::start(http.clone()).await.map_err(|e| e.to_string())?;
                let config = Config { parts: dirs::parts(), ..Default::default() };
                let engine =
                    Engine::start(store, settings, http, Arc::new(links), config).map_err(|e| e.to_string())?;
                let bulk = Bulk::start(engine.clone(), Duration::from_secs(8)).map_err(|e| e.to_string())?;
                Ok::<_, String>(Works { engine, bulk, relay })
            },
            move |a, w| match w {
                Ok(w) => {
                    let _ = a.works.set(w);
                    a.after_start(link);
                }
                Err(e) => a.toast(text::fill("Downloads can't start: {}", &[&e])),
            },
        );
    }

    fn after_start(self: &Rc<Self>, link: Option<String>) {
        self.watch_store();
        self.watch_downloads();
        self.count_start();
        if let Some(l) = link {
            if qt_bridge::is_ask(&l) {
                self.asked(&l);
            } else {
                self.submit(&l);
            }
        }
        if let Ok(place) = std::env::var("QT_START") {
            self.start_place(&place);
        }
        self.blocking(system::wants_calm, |a, calm| {
            a.calm.set(calm);
            a.apply_theme(&a.settings.get());
        });
        self.check_online();
        if !self.http.trusted() {
            self.toast(text::t!("This computer has no certificates to check websites with, so nothing online works. Install the package ca-certificates."));
        }
        // Housekeeping waits until the first pages are there.
        slint::Timer::single_shot(Duration::from_secs(4), || {
            if let Some(a) = get() {
                a.housekeeping();
            }
        });
    }

    fn housekeeping(self: &Rc<Self>) {
        let Some(w) = self.works.get() else { return };
        let (engine, ytdlp) = (w.engine.clone(), self.links.ytdlp.clone());
        self.task(
            async move {
                let _ = engine.empty_old_bin().await;
                let e = engine.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = e.archive_missing();
                    let _ = e.find_files();
                    crate::pictures::tidy_to_limit();
                })
                .await;
                ytdlp.update_if_due().await;
            },
            |a, ()| a.refresh_downloads(),
        );
        self.check_new_videos();
        self.check_for_update(false);
    }

    fn watch_store(self: &Rc<Self>) {
        let mut rx = self.store.subscribe();
        self.rt.spawn(async move {
            loop {
                let mut topics = Vec::new();
                match rx.recv().await {
                    Ok(t) => topics.push(t),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    Err(_) => topics.extend([Topic::Downloads, Topic::Bulk]),
                }
                // Changes come in bursts; the screen follows a few times a second.
                tokio::time::sleep(Duration::from_millis(120)).await;
                while let Ok(t) = rx.try_recv() {
                    if !topics.contains(&t) {
                        topics.push(t);
                    }
                }
                on_ui(move |a| topics.iter().for_each(|t| a.changed(*t)));
            }
        });
    }
    fn changed(self: &Rc<Self>, t: Topic) {
        match t {
            Topic::Downloads | Topic::Progress | Topic::DeletedHistory => self.refresh_downloads(),
            Topic::Bulk => self.bulk_changed(),
            Topic::PlayHistory => {
                self.load_watched();
                self.home_changed();
            }
            Topic::Searches => self.suggest_old(),
            Topic::Sites => {
                self.home_changed();
                self.sites_changed();
            }
            Topic::Playlists | Topic::Saved | Topic::Subscriptions => self.collections_changed(t),
            Topic::BrowserHistory | Topic::Bookmarks => {}
        }
    }

    pub fn load_watched(&self) {
        let l = self.store.play_history().unwrap_or_default();
        *self.watched.borrow_mut() =
            l.iter().filter_map(|e| Some((crate::cards::watch_key(e.page_url()?), e.progress()))).collect();
    }

    pub fn check_online(self: &Rc<Self>) {
        let online = Config::default().online;
        self.task(async move { online().await }, |a, yes| {
            let was = a.offline.replace(!yes);
            a.ui.global::<ui::App>().set_offline(!yes);
            if was && yes {
                a.pictures.try_again();
            }
        });
    }

    /// Changes settings and saves them a moment later.
    pub fn set(&self, f: impl FnOnce(&mut AppSettings)) {
        self.settings.update(f);
        let s = self.settings.clone();
        self.saving.start(slint::TimerMode::SingleShot, Duration::from_millis(400), move || {
            if let Err(e) = s.save() {
                log::warn!("settings: {e}");
            }
        });
    }

    pub fn resize(&self, size: &str) {
        let mut n = size.split(['x', ',', ' ']).filter_map(|x| x.parse::<f32>().ok());
        if let (Some(w), Some(h)) = (n.next(), n.next()) {
            self.ui.window().set_size(slint::LogicalSize::new(w, h));
        }
    }

    pub fn remember_window(&self) {
        use slint::winit_030::WinitWindowAccessor;
        let win = self.ui.window();
        let p = self.ui.global::<ui::Player>();
        if p.get_mini() || p.get_full() || std::env::var_os("QT_SIZE").is_some() {
            return;
        }
        let maximized = win.is_maximized();
        let size = win.size().to_logical(win.scale_factor());
        let place = win.with_winit_window(|w| w.outer_position().ok()).flatten();
        self.settings.update(|s| {
            s.window.maximized = maximized;
            if !maximized {
                (s.window.width, s.window.height) = (size.width, size.height);
                // Wayland doesn't tell where a window is.
                (s.window.x, s.window.y) = (place.map(|p| p.x), place.map(|p| p.y));
            }
        });
    }

    // Pages, back and forward.

    pub fn route(&self) -> Option<Rc<Route>> {
        self.nav.stack.borrow().get(self.nav.at.get()).cloned()
    }
    pub fn on_page(&self, page: &str) -> bool {
        self.route().is_some_and(|r| r.page == page)
    }
    pub fn go(self: &Rc<Self>, page: &str, arg: &str) {
        if self.route().is_some_and(|r| r.page == page && r.arg == arg) {
            self.show_route(true);
            return;
        }
        self.leave();
        self.count_page(page);
        let r = Rc::new(Route {
            page: page.into(),
            arg: arg.into(),
            at: Cell::new(0.0),
            list: RefCell::new(None),
            chip: Cell::new(0),
        });
        {
            let mut s = self.nav.stack.borrow_mut();
            let keep = if s.is_empty() { 0 } else { self.nav.at.get() + 1 };
            s.truncate(keep);
            s.push(r);
            // A long session doesn't keep every page it ever showed.
            if s.len() > 60 {
                s.remove(0);
            }
            self.nav.at.set(s.len() - 1);
            for old in s.iter().rev().skip(12) {
                old.list.borrow_mut().take();
            }
        }
        self.show_route(false);
    }
    pub fn back(self: &Rc<Self>) -> bool {
        self.step(-1)
    }
    pub fn step(self: &Rc<Self>, by: isize) -> bool {
        let Some(to) = self.nav.at.get().checked_add_signed(by).filter(|n| *n < self.nav.stack.borrow().len()) else {
            return false;
        };
        self.leave();
        self.nav.at.set(to);
        self.show_route(false);
        true
    }
    fn leave(self: &Rc<Self>) {
        if let Some(r) = self.route() {
            r.at.set(self.scroll_of(&r.page));
            self.left_page(&r);
        }
        self.pick_none();
        // A question about the page that is left is a "no".
        self.answered(false);
        self.ui.global::<ui::Popup>().set_open(false);
    }
    fn scroll_of(&self, page: &str) -> f32 {
        let u = &self.ui;
        match page {
            "home" => u.global::<ui::Home>().get_at(),
            "video" => u.global::<ui::Watch>().get_at(),
            "downloads" | "bin" | "deleted" | "vault" => u.global::<ui::Dl>().get_at(),
            "settings" => u.global::<ui::Setup>().get_at(),
            "song" => u.global::<ui::Song>().get_at(),
            "tools" | "sites" | "bulk" | "job" | "howto" | "about" | "licences" | "storage" => {
                u.global::<ui::Plain>().get_at()
            }
            _ => u.global::<ui::List>().get_at(),
        }
    }
    pub fn set_scroll(&self, page: &str, y: f32) {
        let u = &self.ui;
        match page {
            "home" => u.global::<ui::Home>().set_at(y),
            "video" => u.global::<ui::Watch>().set_at(y),
            "downloads" | "bin" | "deleted" | "vault" => u.global::<ui::Dl>().set_at(y),
            "settings" => u.global::<ui::Setup>().set_at(y),
            "song" => u.global::<ui::Song>().set_at(y),
            "tools" | "sites" | "bulk" | "job" | "howto" | "about" | "licences" | "storage" => {
                u.global::<ui::Plain>().set_at(y)
            }
            _ => u.global::<ui::List>().set_at(y),
        }
    }
    /// Fills the page of the current route; `again` when the user asked for the page that is already open.
    /// Gives memory back some seconds after a page change, when the old page's pictures are gone.
    fn tidy_soon(self: &Rc<Self>) {
        if self.nav.tidy.replace(true) {
            return;
        }
        slint::Timer::single_shot(Duration::from_secs(8), || {
            if let Some(a) = get() {
                a.nav.tidy.set(false);
                a.rt.spawn_blocking(qt_player::memory::give_back);
            }
        });
    }
    pub fn show_route(self: &Rc<Self>, again: bool) {
        self.tidy_soon();
        // The song's page is there while something plays; afterwards the one before it is.
        if self.on_page("song") && self.play.item().is_none() {
            let left = {
                let mut s = self.nav.stack.borrow_mut();
                s.remove(self.nav.at.get());
                self.nav.at.set(self.nav.at.get().saturating_sub(1));
                s.len()
            };
            return if left == 0 { self.go("music", "") } else { self.show_route(false) };
        }
        let Some(r) = self.route() else { return };
        let g = self.ui.global::<ui::App>();
        g.set_can_back(self.nav.at.get() > 0);
        g.set_can_forward(self.nav.at.get() + 1 < self.nav.stack.borrow().len());
        if again {
            r.at.set(0.0);
            self.set_scroll(&r.page, 0.0);
        }
        match r.page.as_str() {
            "home" => self.show_home(),
            "video" => self.show_video(&r, again),
            "downloads" | "bin" | "deleted" | "vault" => self.show_downloads(&r),
            "settings" => self.show_settings(&r),
            "song" => self.show_song(),
            "tools" | "sites" | "bulk" | "job" | "howto" | "about" | "licences" | "storage" => self.show_plain(&r),
            _ => self.show_list(&r, again),
        }
        let new_page = g.get_page() != r.page.as_str();
        g.set_page(r.page.as_str().into());
        self.show_bar();
        // Home's search field is the top bar's: the page takes the keyboard.
        if new_page {
            self.ui.invoke_focus_page();
        }
        let (page, y) = (r.page.clone(), r.at.get());
        self.set_scroll(&page, y);
        if y != 0.0 {
            // Once more when the page has its full height.
            slint::Timer::single_shot(Duration::from_millis(16), move || {
                if let Some(a) = get()
                    && a.on_page(&page)
                {
                    a.set_scroll(&page, y);
                }
            });
        }
    }

    pub fn image(&self, bytes: &[u8]) -> Option<Image> {
        let i = crate::pictures::open(bytes)?;
        Some(Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(i.as_raw(), i.width(), i.height())))
    }
}
