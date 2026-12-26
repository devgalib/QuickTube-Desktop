//! The window: a bar drawn by a web view of its own above the page, one web view for each tab.
use crate::found::{self, Found, Report};
use crate::{Look, one, texts};
use base64::Engine;
use qt_bridge::{Ask, Kind, Media, cookies};
use qt_common::{
    dirs,
    urls::{self, Platform},
};

use qt_store::Store;
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder};

type Failure = Box<dyn std::error::Error>;

/// The bar's two rows, and the strip that comes below them for a menu, a question or a message.
const BAR: i32 = 92;
const STRIP: i32 = 48;
/// The page as it stands, for the app's page reader.
const HTML: &str = "document.documentElement ? document.documentElement.outerHTML.slice(0, 6000000) : ''";
/// Links to single posts and videos anywhere on the page.
const LINKS: &str = r#"(function(){var s=[],seen={};document.querySelectorAll('a[href]').forEach(function(a){
var h=a.href;if(!/^https?:/.test(h)||s.length>=2000)return;
if(!/\/(video|photo)\/\d+|\/(p|reel|reels|tv)\/[A-Za-z0-9_-]{5,}|\/status\/\d+|\/shorts\/[A-Za-z0-9_-]{11}|[?&]v=[A-Za-z0-9_-]{8,}|\/videos?\/\d+|\/video\/x[a-z0-9]+|\/video\/BV\w+|\.(mp4|webm|m4v|mov|mp3|m4a)([?#]|$)|^https:\/\/vimeo\.com\/\d+/.test(h))return;
var k=/[?&]v=|\.(mp4|webm|m4v|mov|mp3|m4a)\?/.test(h)?h:h.split('#')[0].split('?')[0];if(!seen[k]){seen[k]=1;s.push(k);}});return s;})()"#;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Msg {
    /// From the bar.
    Bar(String),
    /// From the script inside a page: the page can say anything here.
    Page(u32, String),
    Loading(u32, bool),
    Title(u32, String),
    Blocked(String),
    /// A sign-in window has gone, or must go.
    SignInDone,
    SignInPage(String),
    File(String, String),
    /// A later start of the program.
    Link(String),
    Html(Box<Ask>, String),
    Links(u32, String),
    Sent(bool),
    Full(bool),
    Key(&'static str),
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Press {
    #[serde(rename = "do")]
    what: String,
    text: String,
    tab: i64,
}

#[derive(Default)]
struct Tab {
    id: u32,
    view: Option<WebView>,
    url: String,
    title: String,
    loading: bool,
    found: Found,
}

struct SignIn {
    #[cfg(target_os = "linux")]
    window: gtk::Window,
    #[cfg(target_os = "linux")]
    closing: Rc<std::cell::Cell<bool>>,
    // Dropped after the window.
    #[cfg(target_os = "linux")]
    _view: WebView,
}

struct Browser {
    /// Before the window: they are taken off it first.
    tabs: Vec<Tab>,
    bar: WebView,
    #[cfg(target_os = "linux")]
    frame: gtk::ScrolledWindow,
    context: WebContext,
    window: Window,
    store: Option<Store>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    look: Look,
    to: EventLoopProxy<Msg>,
    sign_in: Rc<RefCell<Option<SignIn>>>,
    now: usize,
    next: u32,
    ready: bool,
    full: bool,
    /// "sites", "saved", "history", or "" for the page.
    panel: String,
    menu: bool,
    note: Option<(&'static str, String)>,
}

pub fn run(one: one::One, link: Option<String>, look: Look) -> Result<(), Failure> {
    #[cfg(target_os = "linux")]
    gtk::init()?;
    let mut b = EventLoopBuilder::<Msg>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::EventLoopBuilderExtUnix;
        b.with_app_id("com.edureminder.quicktube.browser");
    }
    let events = b.build();
    let to = events.create_proxy();
    let theme = if look.dark { tao::window::Theme::Dark } else { tao::window::Theme::Light };
    let window = WindowBuilder::new()
        .with_title("QuickTube")
        .with_inner_size(LogicalSize::new(1180, 820))
        .with_min_inner_size(LogicalSize::new(360, 420))
        .with_theme(Some(theme))
        .build(&events)?;
    // Pages see the theme too.
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::*;
        use tao::platform::unix::WindowExtUnix;
        if let Some(s) = gtk::Settings::default() {
            s.set_gtk_application_prefer_dark_theme(look.dark);
        }
        window.gtk_window().set_icon_name(Some("quicktube-desktop"));
        let keys = to.clone();
        window.gtk_window().connect_key_press_event(move |_, e| match shortcut(e) {
            Some(k) => {
                let _ = keys.send_event(Msg::Key(k));
                gtk::glib::Propagation::Stop
            }
            None => gtk::glib::Propagation::Proceed,
        });
    }

    let mut context = WebContext::new(Some(one::folder().join("web")));
    qt_bridge::private_dir(&one::folder().join("web"))?;
    let press = to.clone();
    let bar = WebViewBuilder::new_with_web_context(&mut context)
        .with_html(bar_page(&look))
        .with_background_color(if look.dark { (11, 15, 20, 255) } else { (255, 255, 255, 255) })
        .with_clipboard(true)
        .with_navigation_handler(|u| u.starts_with("about:") || u.starts_with("data:text/html"))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |r| {
            let _ = press.send_event(Msg::Bar(r.into_body()));
        });
    // A web view asks for the height it has and would never get smaller, so a frame decides it.
    #[cfg(target_os = "linux")]
    let frame = {
        use gtk::prelude::*;
        use tao::platform::unix::WindowExtUnix;
        let f = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        f.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
        window.default_vbox().ok_or("the window has no place for pages")?.pack_start(&f, false, true, 0);
        f.show();
        f
    };
    #[cfg(target_os = "linux")]
    let bar = wry::WebViewBuilderExtUnix::build_gtk(bar, &frame)?;
    #[cfg(target_os = "linux")]
    files(&bar, &to);
    #[cfg(not(target_os = "linux"))]
    let bar = put(bar, &window)?;
    let sent = to.clone();
    one.listen(move |l| {
        let _ = sent.send_event(Msg::Link(l));
    });

    let store = Store::open(&dirs::data().join("quicktube.db")).ok();
    let mut b = Browser {
        tabs: vec![],
        bar,
        #[cfg(target_os = "linux")]
        frame,
        context,
        window,
        store,
        look,
        to,
        sign_in: Rc::default(),
        now: 0,
        next: 1,
        ready: false,
        full: false,
        panel: "sites".into(),
        menu: false,
        note: None,
    };
    b.add_tab(link.as_deref());
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(m) => {
                b.got(m);
                if b.tabs.is_empty() {
                    *flow = ControlFlow::Exit;
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, window_id, .. } if window_id == b.window.id() => {
                b.sign_in.take();
                b.tabs.clear();
                *flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => b.arrange(),
            Event::LoopDestroyed => {
                let _keep = &one;
            }
            _ => {}
        }
    })
}

/// Its own fonts, colours and words are put into the bar's page.
fn bar_page(look: &Look) -> String {
    let font = |weight: &str, file: &[u8]| {
        let data = base64::engine::general_purpose::STANDARD.encode(file);
        format!(
            "@font-face{{font-family:'Plus Jakarta Sans';font-weight:{weight};src:url(data:font/ttf;base64,{data})}}"
        )
    };
    let fonts = font("400 500", include_bytes!("../../../assets/fonts/jakarta_500.ttf"))
        + &font("600 700", include_bytes!("../../../assets/fonts/jakarta_700.ttf"));
    let words =
        if look.language == "bn" { json!(texts::ALL.iter().copied().collect::<HashMap<_, _>>()) } else { json!({}) };
    include_str!("window.html")
        .replace("/*fonts*/", &fonts)
        .replace("/*theme*/", &look.css)
        .replace("/*words*/{}", &words.to_string())
}

fn put(b: WebViewBuilder, window: &Window) -> wry::Result<WebView> {
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        match window.default_vbox() {
            Some(v) => b.build_gtk(v),
            None => b.build_gtk(window.gtk_window()),
        }
    }
    #[cfg(not(target_os = "linux"))]
    b.build_as_child(window)
}

/// The web view never saves a file itself: the app does. One place hears about the files of every tab.
#[cfg(target_os = "linux")]
fn files(bar: &WebView, to: &EventLoopProxy<Msg>) {
    use webkit2gtk::{DownloadExt, URIRequestExt, WebContextExt, WebViewExt};
    use wry::WebViewExtUnix;
    let Some(c) = bar.webview().context() else { return };
    let to = to.clone();
    c.connect_download_started(move |_, d| {
        // The app asks the site for the file's name.
        if let Some(url) = d.request().and_then(|r| r.uri()) {
            let _ = to.send_event(Msg::File(url.to_string(), String::new()));
        }
        d.cancel();
    });
}

#[cfg(target_os = "linux")]
fn shortcut(e: &gtk::gdk::EventKey) -> Option<&'static str> {
    use gtk::gdk::{ModifierType, keys::constants as k};
    let s = e.state();
    let (ctrl, alt) = (s.contains(ModifierType::CONTROL_MASK), s.contains(ModifierType::MOD1_MASK));
    Some(match e.keyval() {
        k::l | k::L if ctrl => "l",
        k::t | k::T if ctrl => "t",
        k::w | k::W if ctrl => "w",
        k::r | k::R if ctrl => "r",
        k::Tab | k::ISO_Left_Tab if ctrl => "tab",
        k::F5 => "r",
        k::F6 => "l",
        k::Left if alt => "ArrowLeft",
        k::Right if alt => "ArrowRight",
        _ => return None,
    })
}

impl Browser {
    fn tab(&mut self) -> &mut Tab {
        let n = self.now.min(self.tabs.len().saturating_sub(1));
        &mut self.tabs[n]
    }
    fn by_id(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn add_tab(&mut self, link: Option<&str>) {
        let id = self.next;
        self.next += 1;
        self.tabs.push(Tab { id, ..Default::default() });
        self.now = self.tabs.len() - 1;
        self.panel = "sites".into();
        if let Some(l) = link {
            self.go(l);
        }
        self.arrange();
        self.show();
        if link.is_none() && self.ready {
            self.address();
        }
    }
    fn address(&self) {
        let _ = self.bar.focus();
        let _ = self.bar.evaluate_script("edit()");
    }

    fn close_tab(&mut self, id: u32) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            return;
        }
        if self.now > i || self.now == self.tabs.len() {
            self.now -= 1;
        }
        self.turn_to(self.now);
    }
    fn turn_to(&mut self, n: usize) {
        self.now = n.min(self.tabs.len().saturating_sub(1));
        self.panel = if self.tab().url.is_empty() { "sites".into() } else { String::new() };
        (self.menu, self.note) = (false, None);
        self.arrange();
        self.show();
    }

    fn go(&mut self, url: &str) {
        if !urls::is_web_link(url) {
            self.say("This link can't be opened here", String::new());
            return;
        }
        let id = self.tab().id;
        self.panel.clear();
        (self.menu, self.note) = (false, None);
        if self.tab().view.is_none() {
            match self.page(id, url) {
                Ok(v) => self.tab().view = Some(v),
                Err(e) => {
                    eprintln!("no web view for a tab: {e}");
                    return;
                }
            }
        } else if let Some(v) = &self.tab().view {
            let _ = v.load_url(url);
        }
        self.tab().loading = true;
        self.moved(id, url.to_string());
        self.arrange();
        if let Some(v) = &self.tab().view {
            let _ = v.focus();
        }
    }

    /// A web view for a tab's pages.
    fn page(&mut self, id: u32, url: &str) -> wry::Result<WebView> {
        let on = |f: fn(u32, String) -> Msg| {
            let to = self.to.clone();
            move |s: String| {
                let _ = to.send_event(f(id, s));
            }
        };
        let (report, title) = (on(Msg::Page), on(Msg::Title));
        let (load, open) = (self.to.clone(), self.to.clone());
        let sign_in = self.sign_in.clone();
        #[cfg(target_os = "linux")]
        let parent = {
            use tao::platform::unix::WindowExtUnix;
            self.window.gtk_window().clone()
        };
        #[cfg_attr(target_os = "linux", expect(unused_mut))]
        let mut b = WebViewBuilder::new_with_web_context(&mut self.context)
            .with_url(url)
            .with_autoplay(false)
            .with_back_forward_navigation_gestures(true)
            .with_hotkeys_zoom(true)
            .with_initialization_script_for_main_only(include_str!("page.js"), false)
            .with_initialization_script_for_main_only(
                if cfg!(target_os = "linux") { include_str!("light.js") } else { "" },
                false,
            )
            .with_ipc_handler(move |r| report(r.into_body()))
            .with_document_title_changed_handler(title)
            .with_navigation_handler(|u| found::may_load(&u))
            .with_on_page_load_handler(move |e, _| {
                let _ = load.send_event(Msg::Loading(id, matches!(e, PageLoadEvent::Started)));
            })
            .with_new_window_req_handler(move |url, features| {
                // An empty window gets its address a moment later, which is checked then.
                if !found::is_sign_in(&url) && url != "about:blank" && !url.is_empty() {
                    let _ = open.send_event(Msg::Blocked(url));
                    return NewWindowResponse::Deny;
                }
                #[cfg(target_os = "linux")]
                {
                    let made = sign_in_window(&parent, features.opener.webview, &open);
                    let Some((window, closing, view)) = made else { return NewWindowResponse::Deny };
                    use wry::WebViewExtUnix;
                    let webview = view.webview();
                    *sign_in.borrow_mut() = Some(SignIn { window, closing, _view: view });
                    NewWindowResponse::Create { webview }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = (&features, &sign_in);
                    NewWindowResponse::Allow
                }
            });
        #[cfg(not(target_os = "linux"))]
        {
            let file = self.to.clone();
            b = b.with_download_started_handler(move |url, path| {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let _ = file.send_event(Msg::File(url, name));
                // The app downloads it.
                false
            });
        }
        let view = put(b, &self.window)?;
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use webkit2gtk::WebViewExt;
            use wry::WebViewExtUnix;
            // A file the web view can't show, or one the site wants saved.
            let to = self.to.clone();
            view.webview().connect_decide_policy(move |_, d, _| {
                use webkit2gtk::{
                    PolicyDecisionExt, ResponsePolicyDecision, ResponsePolicyDecisionExt, URIResponseExt,
                };
                let Some(r) = d.dynamic_cast_ref::<ResponsePolicyDecision>() else { return false };
                let Some(answer) = r.response() else { return false };
                let named = answer.http_headers().and_then(|h| h.one("Content-Disposition"));
                let save = named.is_some_and(|n| n.trim_start().to_lowercase().starts_with("attachment"));
                if !save && r.is_mime_type_supported() {
                    return false;
                }
                d.ignore();
                let text = |t: Option<gtk::glib::GString>| t.map(|t| t.to_string()).unwrap_or_default();
                let _ = to.send_event(Msg::File(text(answer.uri()), text(answer.suggested_filename())));
                true
            });
            for (signal, full) in [("enter-fullscreen", true), ("leave-fullscreen", false)] {
                let to = self.to.clone();
                view.webview().connect_local(signal, false, move |_| {
                    let _ = to.send_event(Msg::Full(full));
                    Some(false.to_value())
                });
            }
        }
        Ok(view)
    }

    /// What is where: the bar above, one page or a panel below.
    fn arrange(&self) {
        let high = BAR + if self.menu || self.note.is_some() { STRIP } else { 0 };
        let panel = !self.panel.is_empty();
        let _ = self.bar.set_visible(!self.full);
        for (i, t) in self.tabs.iter().enumerate() {
            if let Some(v) = &t.view {
                let _ = v.set_visible(i == self.now && !panel);
            }
        }
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::*;
            use tao::platform::unix::WindowExtUnix;
            self.frame.set_visible(!self.full);
            self.frame.set_size_request(-1, if panel { -1 } else { high });
            if let Some(v) = self.window.default_vbox() {
                v.set_child_packing(&self.frame, panel, true, 0, gtk::PackType::Start);
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            use wry::dpi::{LogicalPosition, LogicalSize};
            let size = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
            let high = if self.full { 0.0 } else { f64::from(high) };
            let area = |y: f64, h: f64| wry::Rect {
                position: LogicalPosition::new(0.0, y).into(),
                size: LogicalSize::new(size.width, h.max(0.0)).into(),
            };
            let _ = self.bar.set_bounds(area(0.0, if panel { size.height } else { high }));
            for t in &self.tabs {
                if let Some(v) = &t.view {
                    let _ = v.set_bounds(area(high, size.height - high));
                }
            }
        }
    }

    /// Draws the bar again.
    fn show(&mut self) {
        if !self.ready {
            return;
        }
        let now = self.now;
        let web = |v: &Option<WebView>, f: fn(&WebView) -> wry::Result<bool>| {
            v.as_ref().and_then(|v| f(v).ok()).unwrap_or(false)
        };
        let t = self.tab();
        let (url, back, forward) =
            (t.url.clone(), web(&t.view, WebView::can_go_back), web(&t.view, WebView::can_go_forward));
        // An address that names one video or post can be downloaded before anything plays.
        let named = urls::platform_of(&url) != Platform::Other && urls::names_one_media(&url);
        let found = t.found.main.as_ref().map(|v| v.seconds.max(0.0)).or(named.then_some(0.0));
        let (loading, title) = (t.loading, t.title.clone());
        let saved = self.store.as_ref().and_then(|s| s.bookmarks().ok()).unwrap_or_default();
        let marked = saved.iter().any(|b| b.url == url);
        let page = |id: i64, title: &str, url: &str| json!({"id": id, "title": title, "url": url});
        let mut state = json!({
            "tabs": self.tabs.iter().enumerate()
                .map(|(i, t)| json!({"id": t.id, "title": t.title, "url": t.url, "on": i == now})).collect::<Vec<_>>(),
            "url": url, "back": back, "forward": forward, "loading": loading, "marked": marked, "found": found,
            "panel": self.panel, "menu": self.menu, "sites": [], "saved": [], "history": [],
        });
        if let Some((text, url)) = &self.note {
            state["note"] = json!({"text": text, "url": url});
        }
        if self.panel == "sites" || self.panel == "saved" {
            state["saved"] = saved.iter().map(|b| page(b.id, &b.title, &b.url)).collect();
        }
        if self.panel == "sites" {
            let sites = self.store.as_ref().and_then(|s| s.sites().ok()).unwrap_or_default();
            // The app's own YouTube isn't a web page.
            state["sites"] = sites
                .iter()
                .filter(|s| urls::is_web_link(&s.url))
                .map(|s| json!({"name": s.name, "url": s.url}))
                .collect();
        }
        if self.panel == "history" {
            let l = self.store.as_ref().and_then(|s| s.browser_history().ok()).unwrap_or_default();
            state["history"] = l.iter().map(|h| page(h.id, &h.title, &h.url)).collect();
        }
        let title = if title.is_empty() { "QuickTube".to_string() } else { format!("{title} – QuickTube") };
        self.window.set_title(&title);
        let _ = self.bar.evaluate_script(&format!("show({state})"));
    }
    fn say(&mut self, text: &'static str, url: String) {
        self.note = Some((text, url));
        self.menu = false;
        self.arrange();
        self.show();
    }

    /// A tab is at another address: what was found belongs to the page before.
    fn moved(&mut self, id: u32, url: String) {
        let Some(t) = self.by_id(id) else { return };
        if t.url == url || !urls::is_web_link(&url) {
            return;
        }
        if !found::same_page(&t.url, &url) {
            t.found = Found::default();
            t.title.clear();
        }
        t.url = url;
    }
    /// Reads the address from the web view itself: the page's own word isn't trusted for it.
    fn where_is(&mut self, id: u32) {
        let url = self.by_id(id).and_then(|t| t.view.as_ref()).and_then(|v| v.url().ok());
        if let Some(u) = url {
            self.moved(id, u);
        }
    }
    fn visited(&mut self, id: u32) {
        let Some(t) = self.by_id(id) else { return };
        let (title, url) = (t.title.clone(), t.url.clone());
        if let Some(s) = &self.store
            && !title.is_empty()
        {
            let _ = s.record_visit(&title, &url);
        }
    }

    /// The site's cookies for the app's downloads: only for sites it downloads from.
    fn keep_cookies(&self, url: &str, asked: bool) {
        let Some(host) = urls::host(url) else { return };
        let listed = || {
            let l = self.store.as_ref().and_then(|s| s.sites().ok()).unwrap_or_default();
            l.iter().any(|s| urls::host(&s.url).is_some_and(|h| cookies::site(&h) == cookies::site(&host)))
        };
        if asked || urls::platform_of(url) != Platform::Other || listed() {
            let _ = cookies::keep(&host, &self.cookies(&[url.to_string()]));
        }
    }
    /// The cookies of the sites these addresses belong to, without the marks of a passed "are you human" check: a
    /// site gives those to this browser alone, and the app's downloads mustn't pass for it.
    fn cookies(&self, urls: &[String]) -> Vec<cookies::Cookie> {
        let sites: HashSet<String> = urls.iter().filter_map(|u| urls::host(u)).map(|h| cookies::site(&h)).collect();
        let bare = |c: &wry::cookie::Cookie| c.domain().unwrap_or_default().trim_start_matches('.').to_lowercase();
        let mut all = self.bar.cookies().unwrap_or_default();
        all.retain(|c| sites.contains(&cookies::site(&bare(c))) && !found::is_check_mark(c.name()));
        // The list doesn't tell which cookies are for all names below their own, so the web view is asked what it
        // would send to such a name.
        let mut below = HashMap::<(String, String), HashSet<String>>::new();
        for c in &all {
            let (domain, path) = (bare(c), c.path().unwrap_or("/").to_string());
            let url = format!("https://below.{domain}{path}");
            below.entry((domain, path)).or_insert_with(|| {
                let l = self.bar.cookies_for_url(&url).unwrap_or_default();
                l.iter().map(|c| c.name().to_string()).collect()
            });
        }
        all.iter()
            .map(|c| {
                let place = (bare(c), c.path().unwrap_or("/").to_string());
                cookies::Cookie {
                    wide: below.get(&place).is_some_and(|l| l.contains(c.name())),
                    domain: place.0,
                    path: place.1,
                    secure: c.secure().unwrap_or(false),
                    http_only: c.http_only().unwrap_or(false),
                    expires: c.expires_datetime().map_or(0, |t| t.unix_timestamp()),
                    name: c.name().into(),
                    value: c.value().into(),
                }
            })
            .collect()
    }

    fn got(&mut self, m: Msg) {
        match m {
            Msg::Bar(text) => {
                if let Ok(p) = serde_json::from_str::<Press>(&text) {
                    self.pressed(p);
                }
            }
            Msg::Page(id, text) => {
                let Some(r) = Report::read(&text) else { return };
                let top = r.top;
                if top {
                    let before = self.by_id(id).map(|t| t.url.clone());
                    self.where_is(id);
                    if self.by_id(id).map(|t| t.url.clone()) != before {
                        self.visited(id);
                    }
                }
                // A sign-in window shares its tab's scripts: what it says isn't about the tab.
                let popup = self.sign_in.borrow().is_some();
                if let Some(t) = self.by_id(id) {
                    if if top { !found::same_page(&r.address, &t.url) } else { popup } {
                        return;
                    }
                    // A page that changes by itself may have set its title before its address.
                    if top && t.title.is_empty() {
                        t.title = r.title.chars().take(300).collect();
                    }
                    t.found.add(r);
                }
                if self.tab().id == id {
                    self.show();
                }
            }
            Msg::Loading(id, on) => {
                self.where_is(id);
                let Some(t) = self.by_id(id) else { return };
                t.loading = on;
                let url = t.url.clone();
                if !on {
                    self.visited(id);
                    self.keep_cookies(&url, false);
                }
                self.show();
            }
            Msg::Title(id, title) => {
                self.where_is(id);
                let Some(t) = self.by_id(id) else { return };
                t.title = title.chars().take(300).collect();
                self.visited(id);
                self.show();
            }
            Msg::Blocked(url) => {
                if urls::is_web_link(&url) {
                    let here = self.tab().url.clone();
                    let site = |u: &str| urls::host(u).map(|h| cookies::site(&h));
                    if site(&here) == site(&url) {
                        // A link of the same site that wants a window of its own.
                        self.add_tab(Some(&url));
                    } else {
                        self.say("This page opened a window, which was blocked", url);
                    }
                }
            }
            Msg::SignInPage(url) => {
                #[cfg(target_os = "linux")]
                if let Some(s) = &*self.sign_in.borrow() {
                    use gtk::prelude::*;
                    let sign = texts::tr("Sign in", &self.look.language);
                    s.window.set_title(&format!("{sign} – {}", urls::host(&url).unwrap_or_default()));
                }
                let _ = url;
            }
            Msg::SignInDone => {
                let done = self.sign_in.take();
                if done.is_some() {
                    // Elsewhere the sign-in window holds nothing to close.
                    #[cfg_attr(not(target_os = "linux"), allow(clippy::drop_non_drop))]
                    drop(done);
                    // The page behind now knows the user.
                    let url = self.tab().url.clone();
                    self.keep_cookies(&url, true);
                }
            }
            Msg::File(url, name) => {
                if !urls::is_web_link(&url) {
                    self.say("This link can't be opened here", String::new());
                    return;
                }
                let mut a = self.ask(Kind::File);
                a.media = self.with_cookies(vec![url]);
                a.file_name = Some(name).filter(|n| !n.is_empty());
                self.send(a);
            }
            Msg::Link(l) => {
                if l.is_empty() {
                    if self.tab().view.is_some() {
                        self.panel = "sites".into();
                        self.arrange();
                        self.show();
                    }
                } else if self.tab().view.is_none() {
                    self.go(&l);
                    self.show();
                } else {
                    self.add_tab(Some(&l));
                }
                self.window.set_minimized(false);
                self.window.set_focus();
            }
            Msg::Html(mut a, html) => {
                a.html = serde_json::from_str::<String>(&html).ok().filter(|h| !h.is_empty());
                self.send(*a);
            }
            Msg::Links(id, text) => {
                let mut l: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
                l.retain(|u| urls::is_web_link(u) && urls::names_one_media(u));
                if l.is_empty() {
                    self.say("No videos or posts found on this page", String::new());
                } else if self.tab().id == id {
                    let mut a = self.ask(Kind::All);
                    let t = a.title.split(" | ").next().unwrap_or_default();
                    a.title = t.split(" - ").next().unwrap_or_default().trim().chars().take(60).collect();
                    a.links = l;
                    self.send(a);
                }
            }
            Msg::Sent(ok) => {
                self.say(if ok { say("Sent to QuickTube") } else { say("QuickTube didn't start") }, String::new());
            }
            Msg::Full(on) => {
                self.full = on;
                self.arrange();
            }
            Msg::Key(k) => self.key(k),
        }
    }

    fn key(&mut self, k: &str) {
        let id = self.tab().id;
        if ["r", "ArrowLeft", "ArrowRight"].contains(&k) && self.tab().view.is_some() && !self.panel.is_empty() {
            self.panel.clear();
            self.arrange();
            self.show();
        }
        let view = &self.tab().view;
        match (k, view) {
            ("l", _) => self.address(),
            ("t", _) => self.add_tab(None),
            ("w", _) => self.close_tab(id),
            ("tab", _) => self.turn_to((self.now + 1) % self.tabs.len()),
            ("r", Some(v)) => drop(v.reload()),
            ("ArrowLeft", Some(v)) => drop(v.go_back()),
            ("ArrowRight", Some(v)) => drop(v.go_forward()),
            _ => {}
        }
    }

    fn pressed(&mut self, p: Press) {
        let url = self.tab().url.clone();
        match p.what.as_str() {
            "ready" => {
                self.ready = true;
                self.show();
                crate::ready();
                return;
            }
            "go" => self.go(&found::address(&p.text)),
            "open" => return self.add_tab(Some(&p.text)),
            "new" => return self.add_tab(None),
            "tab" => {
                if let Some(i) = self.tabs.iter().position(|t| i64::from(t.id) == p.tab) {
                    self.turn_to(i);
                }
                return;
            }
            "close" => return self.close_tab(p.tab as u32),
            "back" => self.key("ArrowLeft"),
            "forward" => self.key("ArrowRight"),
            "reload" => self.key("r"),
            "key" => return self.key(&p.text),
            "stop" => {
                let t = self.tab();
                t.loading = false;
                if let Some(v) = &t.view {
                    let _ = v.evaluate_script("window.stop()");
                }
            }
            "focus" => {
                if let Some(v) = &self.tab().view {
                    let _ = v.focus();
                }
                return;
            }
            "panel" => {
                self.panel = p.text;
                self.menu = false;
                if self.panel.is_empty() && url.is_empty() {
                    self.panel = "sites".into();
                }
            }
            "strip" => {
                self.menu = p.text == "menu";
                self.note = None;
            }
            "save" => {
                let title = self.tab().title.clone();
                if let Some(s) = &self.store {
                    let _ = s.toggle_bookmark(if title.is_empty() { &url } else { &title }, &url);
                }
            }
            "unsave" => {
                if let Some(s) = &self.store
                    && s.bookmarks().is_ok_and(|l| l.iter().any(|b| b.url == p.text))
                {
                    let _ = s.toggle_bookmark("", &p.text);
                }
            }
            "unvisit" => {
                if let Some(s) = &self.store {
                    let _ = s.delete_visit(p.tab);
                }
            }
            "clear" => {
                if let Some(s) = &self.store {
                    let _ = s.clear_visits();
                }
                self.menu = false;
            }
            "copied" => return self.say("Link copied", String::new()),
            "forget" => {
                let _ = self.bar.clear_all_browsing_data();
                let gone = cookies::forget_all().is_ok();
                for t in &self.tabs {
                    if let Some(v) = &t.view {
                        let _ = v.reload();
                    }
                }
                let text = if gone {
                    say("Signed out of every site")
                } else {
                    say("The browser couldn't save this. Is the disk full?")
                };
                return self.say(text, String::new());
            }
            "download" => return self.download(),
            "all" => {
                let (to, id) = (self.to.clone(), self.tab().id);
                if let Some(v) = &self.tab().view {
                    let _ = v.evaluate_script_with_callback(LINKS, move |l| {
                        let _ = to.send_event(Msg::Links(id, l));
                    });
                }
                return;
            }
            _ => return,
        }
        self.arrange();
        self.show();
    }

    fn ask(&mut self, kind: Kind) -> Ask {
        let t = self.tab();
        let first = |l: [&str; 2]| l.into_iter().find(|s| !s.trim().is_empty()).unwrap_or_default().to_string();
        let mut a = Ask {
            kind,
            page: t.url.clone(),
            title: first([&t.found.title, &t.title]),
            thumbnail: Some(t.found.image.clone()).filter(|i| urls::is_web_link(i)),
            ..Default::default()
        };
        self.keep_cookies(&a.page, true);
        a.cookie = cookies::header(&a.page);
        a.user_agent = self.user_agent();
        a
    }
    /// Every address gets the cookies of its own site and no others.
    fn with_cookies(&self, l: Vec<String>) -> Vec<Media> {
        let all = self.cookies(&l);
        l.into_iter().map(|url| Media { cookie: cookies::header_from(&all, &url), url }).collect()
    }
    fn user_agent(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            use webkit2gtk::{SettingsExt, WebViewExt};
            use wry::WebViewExtUnix;
            WebViewExt::settings(&self.bar.webview())?.user_agent().map(|u| u.to_string())
        }
        #[cfg(not(target_os = "linux"))]
        None
    }

    fn download(&mut self) {
        let t = self.tab();
        let url = t.url.clone();
        let (main, mut files) = (t.found.main.clone(), t.found.files.clone());
        if url.is_empty() {
            return;
        }
        files.reverse();
        let own = main
            .as_ref()
            .map(|v| v.link.clone())
            .filter(|l| !urls::names_one_media(&url) && urls::names_one_media(l) && urls::host(l) == urls::host(&url));
        let named = urls::platform_of(&url) != Platform::Other && urls::names_one_media(&url);
        let mut l: Vec<String> = main.iter().flat_map(|v| v.sources.clone()).collect();
        l.extend(files);
        l.retain(|u| urls::is_web_link(u));
        let mut seen = HashSet::new();
        l.retain(|u| seen.insert(u.clone()));
        let mut a = self.ask(if named || own.is_some() || main.is_none() { Kind::Page } else { Kind::Media });
        a.media = self.with_cookies(l);
        a.seconds = main.as_ref().map(|v| v.seconds).filter(|s| *s > 0.0);
        if let Some(v) = &main {
            a.feed = !urls::names_one_media(&url);
            let poster = Some(v.poster.clone()).filter(|p| urls::is_web_link(p));
            a.thumbnail = if a.feed { poster } else { a.thumbnail.or(poster) };
        }
        if let Some(own) = own {
            // A video in a feed: the page around it is about other posts.
            a.title.clear();
            a.page = own;
            a.cookie = cookies::header(&a.page);
            return self.send(a);
        }
        if urls::platform_of(&url) == Platform::YouTube {
            return self.send(a);
        }
        let to = self.to.clone();
        if let Some(v) = &self.tab().view {
            let _ = v.evaluate_script_with_callback(HTML, move |h| {
                let _ = to.send_event(Msg::Html(Box::new(a.clone()), h));
            });
        }
    }
    fn send(&self, a: Ask) {
        let to = self.to.clone();
        std::thread::spawn(move || {
            let _ = to.send_event(Msg::Sent(qt_bridge::send(&a).is_ok()));
        });
    }
}

/// Marks a text for the list in texts.rs.
fn say(text: &'static str) -> &'static str {
    text
}

/// The window of "Continue with Google" and the like. It shares the page's cookies, so the sign-in stays.
#[cfg(target_os = "linux")]
fn sign_in_window(
    parent: &gtk::ApplicationWindow,
    opener: webkit2gtk::WebView,
    to: &EventLoopProxy<Msg>,
) -> Option<(gtk::Window, Rc<std::cell::Cell<bool>>, WebView)> {
    use gtk::prelude::*;
    use wry::{WebViewBuilderExtUnix, WebViewExtUnix};
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_default_size(560, 720);
    window.set_transient_for(Some(parent));
    window.set_position(gtk::WindowPosition::CenterOnParent);
    let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    window.add(&area);
    let checked = std::cell::Cell::new(false);
    let (seen, done, closed, load) = (to.clone(), to.clone(), to.clone(), to.clone());
    let view = WebViewBuilder::new()
        .with_related_view(opener)
        .with_navigation_handler(move |u| {
            if urls::is_web_link(&u) && !checked.replace(true) && !found::is_sign_in(&u) {
                // An advertisement that opened empty.
                let _ = seen.send_event(Msg::SignInDone);
                return false;
            }
            found::may_load(&u)
        })
        .with_on_page_load_handler(move |_, u| {
            let _ = load.send_event(Msg::SignInPage(u));
        })
        .build_gtk(&area)
        .ok()?;
    // The page closes its window when the user is signed in.
    view.webview().connect_destroy(move |_| {
        let _ = done.send_event(Msg::SignInDone);
    });
    let closing = Rc::new(std::cell::Cell::new(false));
    let really = closing.clone();
    window.connect_delete_event(move |_, _| {
        if really.get() {
            return gtk::glib::Propagation::Proceed;
        }
        let _ = closed.send_event(Msg::SignInDone);
        gtk::glib::Propagation::Stop
    });
    window.show_all();
    Some((window, closing, view))
}

#[cfg(target_os = "linux")]
impl Drop for SignIn {
    fn drop(&mut self) {
        use gtk::prelude::*;
        self.closing.set(true);
        self.window.hide();
        self.window.close();
    }
}
