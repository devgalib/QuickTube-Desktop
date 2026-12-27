//! What plays: videos and songs from the web, files, their queue, and everything around them (quality, captions,
//! speed, skipped parts, sleep timer, small window, media keys).
use crate::app::{self, App, icon};
use crate::cards::CardList;
use crate::home::model;
use crate::pictures::{self, Shape};
use crate::popups::{Line, Question, line};
use crate::text::{t, tr};
use crate::ui::{self, Mark, Player, Song};
use qt_common::{format, sidecars, urls};
use qt_download::library::mime_of;
use qt_model::{
    CaptionBackground, Chapter, DownloadOption, FormatKind, MediaItem, PlayHistoryEntry, SkipSegment, StreamProtocol,
    VideoDetails, VideoEndMode, now_ms,
};
use qt_net::relay::{Line as Relayed, Renew};
use qt_player::{Fit, Media, Mpv, Swap, TrackKind};
use slint::{Color, ComponentHandle, Image, Model};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Video,
    Song,
    File,
}

#[derive(Default, Clone)]
struct Queue {
    items: Vec<MediaItem>,
    /// The order before shuffling.
    plain: Vec<MediaItem>,
    at: usize,
    title: String,
    kind: Kind,
}

/// The complete details, looked up once however many ask for them.
type Whole = Arc<tokio::sync::OnceCell<Result<Arc<VideoDetails>, String>>>;

struct Now {
    item: MediaItem,
    /// Its place in the watch history.
    key: String,
    file: Option<PathBuf>,
    sound: bool,
    options: Vec<DownloadOption>,
    headers: Vec<(String, String)>,
    whole: Whole,
    details: Option<Arc<VideoDetails>>,
    hls: Option<String>,
    /// For this video only, when it didn't play smoothly; else the height in the settings.
    height: Option<i32>,
    by_hand: bool,
    /// Another picture is on its way while this one plays on.
    swapping: bool,
    shown_height: i32,
    /// The same video opens again in another form: its last picture stays until then.
    switching: bool,
    /// The captions added by hand: address, name, language.
    caption: Option<(String, String, String)>,
    language: Option<String>,
    /// Kept open while it plays.
    _lines: Vec<Relayed>,
    /// Where pictures of the timeline come from.
    frames: Option<String>,
    frame_line: Option<Relayed>,
    chapters: Vec<Chapter>,
    skips: Vec<SkipSegment>,
    skipped: Option<usize>,
    start_ms: i64,
    started: bool,
    retried: bool,
    ended: bool,
    saved: Instant,
    since: Instant,
    told_first: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Sleep {
    #[default]
    Off,
    At(Instant),
    EndOfVideo,
}

pub struct Playback {
    mpv: RefCell<Option<Mpv>>,
    failed: RefCell<Option<String>>,
    size: Cell<(u32, u32)>,
    queue: RefCell<Queue>,
    now: RefCell<Option<Now>>,
    turn: Cell<u64>,
    shuffle: Cell<bool>,
    /// 0 off, 1 all, 2 one.
    repeat: Cell<u8>,
    speed: Cell<f32>,
    held: Cell<bool>,
    /// What the desktop was asked to keep on: the screen, the computer.
    awake: Cell<(bool, bool)>,
    /// mpv has somewhere to draw; until then the video waits here.
    surface: Cell<bool>,
    waiting: RefCell<Option<Media>>,
    holder: Arc<std::sync::Mutex<Option<keepawake::KeepAwake>>>,
    /// Count, longest gap and longest work, for measuring.
    pub frames_seen: Cell<(u32, Duration, Duration)>,
    /// When each new picture was drawn; only kept while a test runs.
    pub rhythm: RefCell<Vec<Instant>>,
    watch: crate::smooth::Watch,
    /// What was opened last.
    last: RefCell<Option<Media>>,
    /// When the window was last painted: Wayland doesn't say that it is minimised, it only stops asking for pictures.
    painted: Cell<Instant>,
    muted: Cell<bool>,
    sleep: Cell<Sleep>,
    count: slint::Timer,
    note: slint::Timer,
    fit: Cell<Fit>,
    zoom: Cell<(f32, f32, f32)>,
    grabbed: Cell<(f32, f32)>,
    turned: Cell<i32>,
    hover: slint::Timer,
    frame_busy: Cell<bool>,
    frames: RefCell<Vec<(i64, Image)>>,
    media: RefCell<Option<souvlaki::MediaControls>>,
    told: RefCell<(String, bool, i64)>,
    pub mini: crate::mini::Mini,
    /// Which window has the picture: the small one (true) or the app's own.
    drawn_in: Cell<Option<bool>>,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            mpv: RefCell::default(),
            failed: RefCell::default(),
            size: Cell::new((0, 0)),
            queue: RefCell::default(),
            now: RefCell::default(),
            turn: Cell::new(0),
            shuffle: Cell::new(false),
            repeat: Cell::new(0),
            speed: Cell::new(1.0),
            held: Cell::new(false),
            awake: Cell::default(),
            surface: Cell::new(false),
            waiting: RefCell::default(),
            holder: Arc::default(),
            frames_seen: Cell::default(),
            watch: Default::default(),
            last: RefCell::default(),
            rhythm: RefCell::default(),
            painted: Cell::new(Instant::now()),
            muted: Cell::new(false),
            sleep: Cell::default(),
            count: slint::Timer::default(),
            note: slint::Timer::default(),
            fit: Cell::new(Fit::Whole),
            zoom: Cell::new((1.0, 0.0, 0.0)),
            grabbed: Cell::default(),
            turned: Cell::new(0),
            hover: slint::Timer::default(),
            frame_busy: Cell::new(false),
            frames: RefCell::default(),
            media: RefCell::default(),
            told: RefCell::default(),
            mini: Default::default(),
            drawn_in: Cell::new(None),
        }
    }
}

pub const PRESETS: [(&str, [f32; 10]); 9] = [
    ("Off", [0.0; 10]),
    ("Bass", [6.0, 5.0, 4.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Treble", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0]),
    ("Voice", [-3.0, -2.0, -1.0, 1.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0]),
    ("Pop", [-1.0, 0.0, 2.0, 3.0, 4.0, 3.0, 1.0, 0.0, -1.0, -1.0]),
    ("Rock", [4.0, 3.0, 2.0, 0.0, -1.0, 0.0, 2.0, 3.0, 4.0, 4.0]),
    ("Dance", [5.0, 4.0, 2.0, 0.0, 0.0, -1.0, -1.0, 0.0, 3.0, 3.0]),
    ("Classical", [3.0, 2.0, 1.0, 0.0, 0.0, 0.0, -1.0, -1.0, 2.0, 3.0]),
    ("Quiet room", [3.0, 2.0, 0.0, -1.0, -1.0, 0.0, 1.0, 2.0, 2.0, 1.0]),
];
const SPEEDS: [f32; 10] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0];

pub fn speed_text(s: f32) -> String {
    let t = format!("{s:.2}");
    format!("{}×", t.trim_end_matches('0').trim_end_matches('.'))
}
fn random(below: usize) -> usize {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish() as usize % below.max(1)
}
fn shuffled(mut l: Vec<MediaItem>) -> Vec<MediaItem> {
    for i in (1..l.len()).rev() {
        l.swap(i, random(i + 1));
    }
    l
}

/// The video to play: the wanted height or the nearest below it, else the lowest; H.264 before VP9 before AV1.
pub fn choose(options: &[DownloadOption], wanted: i32) -> Option<&DownloadOption> {
    let video = || options.iter().filter(|o| o.kind == FormatKind::Video && !o.extract_audio && !o.url.is_empty());
    let best = video().map(|o| o.height).filter(|h| *h <= wanted).max().or_else(|| video().map(|o| o.height).min())?;
    let rank = |o: &DownloadOption| match o.codec.as_str() {
        "H.264" => 0,
        "" => 1,
        "VP9" => 2,
        _ => 3,
    };
    video().filter(|o| o.height == best).min_by_key(|o| (o.protocol == StreamProtocol::Hls, rank(o), -o.fps))
}
fn best_sound(options: &[DownloadOption]) -> Option<&DownloadOption> {
    let l = options.iter().filter(|o| o.kind == FormatKind::Audio && !o.extract_audio && !o.url.is_empty());
    l.max_by_key(|o| (o.protocol == StreamProtocol::Http, o.bitrate))
}

fn param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    url.split(['?', '&']).find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
}
/// The same file under a newer address: same format, same length.
fn same_stream(d: &VideoDetails, old: &str) -> Option<String> {
    let itag = param(old, "itag")?;
    let same = |u: &str| {
        param(u, "itag") == Some(itag) && (param(u, "clen") == param(old, "clen") || param(u, "clen").is_none())
    };
    d.options
        .iter()
        .flat_map(|o| [Some(o.url.as_str()), o.audio_url.as_deref()])
        .flatten()
        .find(|u| same(u))
        .map(Into::into)
}
async fn whole(cell: &Whole, yt: &qt_youtube::YouTube, url: &str) -> Result<Arc<VideoDetails>, String> {
    cell.get_or_init(|| async { yt.details(url).await.map_err(|e| e.to_string()) }).await.clone()
}

impl Playback {
    pub fn active(&self) -> bool {
        self.now.borrow().is_some()
    }
    pub fn is_playing(&self, url: &str) -> bool {
        self.now.borrow().as_ref().is_some_and(|n| n.item.url == url)
    }
    pub fn item(&self) -> Option<MediaItem> {
        self.now.borrow().as_ref().map(|n| n.item.clone())
    }
    pub fn file(&self) -> Option<PathBuf> {
        self.now.borrow().as_ref()?.file.clone()
    }
    pub fn chapters(&self) -> Vec<Chapter> {
        self.now.borrow().as_ref().map(|n| n.chapters.clone()).unwrap_or_default()
    }
    /// Width and height of the picture.
    pub fn shape(&self) -> Option<(i32, i32)> {
        self.with(|m| m.state()).filter(|s| s.has_video()).map(|s| (s.width, s.height))
    }
    pub fn is_song(&self) -> bool {
        self.now.borrow().as_ref().is_some_and(|n| n.sound)
    }
    pub fn can_queue(&self, song: bool) -> bool {
        self.active() && self.queue.borrow().kind == if song { Kind::Song } else { Kind::Video }
    }
    pub fn with<R>(&self, f: impl FnOnce(&Mpv) -> R) -> Option<R> {
        self.mpv.borrow().as_ref().map(f)
    }
    /// As it plays now, also while a key or the mouse holds it faster.
    pub fn speed_now(&self, hold: f32) -> f32 {
        if self.held.get() { hold } else { self.speed.get() }
    }
    pub fn position(&self) -> i64 {
        self.with(|m| m.state().position_ms).unwrap_or(0)
    }
    /// A key was let go.
    pub fn stop_all(&self, a: &Rc<App>) {
        a.save_place(false);
        self.with(Mpv::stop);
        *self.now.borrow_mut() = None;
        a.mark_playing();
    }
}

impl App {
    /// The same video again from where it is, after something about it changed.
    pub fn reopen(self: &Rc<Self>) {
        let Some(s) = self.play.with(|m| m.state()) else { return };
        if self.play.file().is_none() {
            return self.open_stream(Some((s.position_ms, s.paused)));
        }
        let Some(m) = self.play.last.borrow().clone() else { return };
        if let Some(n) = self.play.now.borrow_mut().as_mut() {
            n.switching = s.has_video();
        }
        self.load(&Media { start_ms: s.position_ms, paused: s.paused, rough: false, ..m });
    }
    /// The heights the playing video comes in, whether one was chosen by hand, and which one is shown.
    pub fn heights(&self) -> Option<(Vec<i32>, bool, i32)> {
        let n = self.play.now.borrow();
        let n = n.as_ref().filter(|n| n.file.is_none() && !n.sound)?;
        let video = n.options.iter().filter(|o| o.kind == FormatKind::Video && !o.extract_audio && !o.url.is_empty());
        Some((video.map(|o| o.height).collect(), n.by_hand, n.shown_height))
    }
    /// A lower quality for the rest of this video.
    pub fn lower_picture(self: &Rc<Self>, height: i32) {
        if let Some(n) = self.play.now.borrow_mut().as_mut() {
            (n.height, n.by_hand) = (Some(height), false);
        }
        self.change_picture();
    }
    /// Chosen by hand: for this video and all later ones.
    fn pick_height(self: &Rc<Self>, height: i32) {
        {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            if n.shown_height == height {
                return;
            }
            (n.height, n.by_hand) = (Some(height), true);
        }
        self.set(|s| s.play_height = qt_model::default_quality::usual(height));
        self.try_everything();
        self.change_picture();
    }
    /// Shows the wanted quality. The sound plays on meanwhile; only where that isn't possible it is opened again.
    fn change_picture(self: &Rc<Self>) {
        let Some(s) = self.play.with(|m| m.state()) else { return };
        let url = {
            let mut n = self.play.now.borrow_mut();
            let (Some(n), Some(w)) = (n.as_mut(), self.works.get()) else { return };
            let v = choose(&n.options, n.height.unwrap_or(self.settings.get().play_height)).cloned();
            let fits = s.loaded && !s.ended && s.error.is_none() && s.has_video() && !n.sound && !n.swapping;
            v.filter(|v| fits && v.protocol == StreamProtocol::Http && !n._lines.is_empty()).map(|v| {
                let line = w.relay.open(&v.url, &n.headers, Some(self.renewal(n)));
                let url = line.url.clone();
                n._lines.push(line);
                (n.swapping, n.shown_height) = (true, v.height);
                url
            })
        };
        let Some(url) = url else { return self.reopen() };
        self.play.with(|m| m.swap_picture(&url));
        self.play.watch.disturbed();
        self.quality_shown();
    }
    /// The picture arrived, or didn't.
    fn swapped(self: &Rc<Self>, how: Swap) {
        if !matches!(how, Swap::Done | Swap::Failed)
            || !self.play.now.borrow_mut().as_mut().is_some_and(|n| std::mem::take(&mut n.swapping))
        {
            return;
        }
        self.play.watch.disturbed();
        if how == Swap::Failed {
            log::info!("the other picture didn't open");
            return self.reopen();
        }
        slint::Timer::single_shot(Duration::from_secs(3), || {
            if let Some(a) = app::get() {
                a.play.with(Mpv::drop_old_pictures);
            }
        });
    }
    pub fn ease(&self, level: u8) {
        self.play.with(|m| m.ease_now(level));
    }
    pub fn painted_ago(&self) -> Duration {
        self.play.painted.get().elapsed()
    }
    pub fn smooth_watch(&self) -> &crate::smooth::Watch {
        &self.play.watch
    }
    /// It played well for a while: a later failure is a new one.
    pub fn plays_well(&self) {
        if let Some(n) = self.play.now.borrow_mut().as_mut() {
            n.retried = false;
        }
    }

    /// The player starts with the first video, not with the app.
    fn mpv(self: &Rc<Self>) -> Option<Mpv> {
        if let Some(m) = &*self.play.mpv.borrow() {
            return Some(m.clone());
        }
        static WAITS: AtomicBool = AtomicBool::new(false);
        let made = Mpv::start(&[], || {
            // Many changes, one look at them.
            if !WAITS.swap(true, Ordering::AcqRel) {
                app::on_ui(|a| {
                    WAITS.store(false, Ordering::Release);
                    a.player_changed();
                });
            }
        });
        match made {
            Ok(m) => {
                let s = self.settings.get();
                m.volume(s.volume);
                self.play.speed.set(s.playback_speed.clamp(0.25, 4.0));
                if let Ok(g) = <[f32; 10]>::try_from(s.equalizer) {
                    m.equalizer(&g);
                }
                *self.play.mpv.borrow_mut() = Some(m.clone());
                self.start_media_keys();
                Some(m)
            }
            Err(e) => {
                *self.play.failed.borrow_mut() = Some(e.to_string());
                None
            }
        }
    }

    pub fn wire_player(self: &Rc<Self>) {
        self.draw_video_in(self.ui.window(), false);
        let p = self.ui.global::<Player>();
        let me = Rc::downgrade(self);
        p.on_run(move |w| {
            if let Some(a) = me.upgrade() {
                a.player_run(&w);
            }
        });
        let me = Rc::downgrade(self);
        p.on_seek(move |x, end| {
            if let Some(a) = me.upgrade() {
                a.seek_part(x, end);
            }
        });
        let me = Rc::downgrade(self);
        p.on_set_volume(move |v| {
            if let Some(a) = me.upgrade() {
                a.set_volume((v * 100.0).round() as i32);
            }
        });
        let me = Rc::downgrade(self);
        p.on_wheel(move |d| {
            let Some(a) = me.upgrade() else { return };
            if d != 0.0 {
                a.set_volume(a.settings.get().volume as i32 + if d > 0.0 { 5 } else { -5 });
            }
        });
        let me = Rc::downgrade(self);
        p.on_view(move |w, h| {
            if let Some(a) = me.upgrade() {
                log::debug!("picture {w} × {h}");
                a.play.size.set((w.max(0.0) as u32, h.max(0.0) as u32));
                a.ui.window().request_redraw();
            }
        });
        let me = Rc::downgrade(self);
        p.on_hover(move |x| {
            if let Some(a) = me.upgrade() {
                a.point_at(x);
            }
        });
        let me = Rc::downgrade(self);
        p.on_menu(move |what, x, y| {
            if let Some(a) = me.upgrade() {
                a.player_menu(&what, x, y);
            }
        });
        let me = Rc::downgrade(self);
        p.on_pan(move |x, y, start| {
            let Some(a) = me.upgrade() else { return };
            let (z, zx, zy) = a.play.zoom.get();
            if start {
                a.play.grabbed.set((zx, zy));
            } else if z > 1.0 {
                let (gx, gy) = a.play.grabbed.get();
                let l = (z - 1.0) / (2.0 * z);
                let now = (z, (gx + x / z).clamp(-l, l), (gy + y / z).clamp(-l, l));
                a.play.zoom.set(now);
                a.play.with(|m| m.zoom(now.0, now.1, now.2));
                a.play.with(|m| m.redraw());
            }
        });
        let me = Rc::downgrade(self);
        self.ui.global::<Song>().on_move(move |from, to| {
            if let Some(a) = me.upgrade() {
                a.move_in_queue(from.max(0) as usize, to.max(0) as usize);
            }
        });
        self.volume_shown();
        self.caption_look();
        self.player_buttons();
    }

    /// Lets mpv draw into a texture before each frame of the window.
    pub fn draw_video_in(self: &Rc<Self>, window: &slint::Window, small: bool) {
        use slint::{GraphicsAPI, RenderingState};
        let mut renderer: Option<qt_player::Renderer> = None;
        let mut shown = false;
        let me = Rc::downgrade(self);
        let set = window.set_rendering_notifier(move |state, api| {
            let GraphicsAPI::NativeOpenGL { get_proc_address } = api else { return };
            match state {
                RenderingState::AfterRendering => {
                    let Some(a) = me.upgrade() else { return };
                    if !shown {
                        shown = true;
                        log::info!("window shown after {} ms", a.started.elapsed().as_millis());
                    }
                    let (n, gap, work) = a.play.frames_seen.get();
                    a.play.frames_seen.set((n + 1, gap, work.max(a.play.painted.get().elapsed())));
                }
                RenderingState::BeforeRendering => {
                    let Some(a) = me.upgrade() else { return };
                    if a.mini_on() != small {
                        // The other window shows it now.
                        if renderer.take().is_some() {
                            log::debug!("small window {small}: gives the picture up");
                            a.show_frame(small, Default::default());
                            a.play.surface.set(false);
                            a.play.drawn_in.set(None);
                            app::on_ui(|a| a.video_window().request_redraw());
                        }
                        return;
                    }
                    let (n, gap, work) = a.play.frames_seen.get();
                    let since = if n == 0 { Duration::ZERO } else { a.play.painted.get().elapsed() };
                    a.play.frames_seen.set((n, gap.max(since), work));
                    a.play.painted.set(Instant::now());
                    let wanted = a.play.now.borrow().as_ref().is_some_and(|n| !n.sound);
                    if renderer.is_none() && wanted && a.play.drawn_in.get().is_none() {
                        let Some(m) = a.play.mpv.borrow().clone() else { return };
                        static WAITS: AtomicBool = AtomicBool::new(false);
                        let made = qt_player::Renderer::new(&m, get_proc_address, a.display(), || {
                            if !WAITS.swap(true, Ordering::AcqRel) {
                                app::on_ui(|a| {
                                    WAITS.store(false, Ordering::Release);
                                    a.video_window().request_redraw();
                                });
                            }
                        });
                        match made {
                            Ok(r) => {
                                log::debug!("small window {small}: has the picture");
                                a.play.drawn_in.set(Some(small));
                                renderer = Some(r);
                                app::on_ui(|a| a.surface_ready());
                            }
                            Err(e) => {
                                log::error!("video picture: {e}");
                                return;
                            }
                        }
                    }
                    let (w, h) =
                        a.play.watch.drawn_size(if small { a.play.mini.size.get() } else { a.play.size.get() });
                    // Between two forms of the same video mpv has nothing but black to draw.
                    let hold = a.play.now.borrow().as_ref().is_some_and(|n| n.switching) && a.frame_shown(small);
                    if let Some(r) = renderer.as_mut()
                        && !hold
                        && w > 0
                        && h > 0
                        && let Some((texture, new, fresh)) = r.draw(get_proc_address, w, h)
                    {
                        let (w, h) = (w.clamp(1, 7680), h.clamp(1, 4320));
                        if new || !a.frame_shown(small) {
                            a.show_frame(small, qt_player::picture(texture, w, h));
                        }
                        a.first_frame();
                        if fresh && crate::snapshot::scripted() {
                            a.play.rhythm.borrow_mut().push(Instant::now());
                        }
                    }
                }
                RenderingState::RenderingTeardown => {
                    log::debug!("small window {small}: ends, had it {}", renderer.is_some());
                    if renderer.take().is_some()
                        && let Some(a) = me.upgrade()
                    {
                        a.show_frame(small, Default::default());
                        a.play.surface.set(false);
                        a.play.drawn_in.set(None);
                        app::on_ui(|a| a.video_window().request_redraw());
                    }
                }
                _ => {}
            }
        });
        if let Err(e) = set {
            log::error!("no video on this window: {e}");
        }
    }
    fn show_frame(&self, small: bool, picture: Image) {
        match self.mini_window().filter(|_| small) {
            Some(m) => m.set_frame(picture),
            None if small => {}
            None => self.ui.global::<Player>().set_frame(picture),
        }
    }
    fn frame_shown(&self, small: bool) -> bool {
        let of = if small { self.mini_window().map(|m| m.get_frame()) } else { None };
        of.unwrap_or_else(|| self.ui.global::<Player>().get_frame()).size().width > 0
    }
    fn first_frame(&self) {
        if let Some(n) = self.play.now.borrow_mut().as_mut().filter(|n| !n.told_first)
            && self.play.with(|m| m.state().position_ms > 0 && m.state().loaded).unwrap_or(false)
        {
            n.told_first = true;
            log::info!("first picture after {} ms", n.since.elapsed().as_millis());
        }
    }

    // Starting things.

    pub fn play_file(self: &Rc<Self>, p: &Path) {
        if !p.is_file() {
            self.toast(t!("This file is gone."));
            return;
        }
        let path = p.to_string_lossy().into_owned();
        let kind = |n: &str| mime_of(n).unwrap_or_default().split('/').next().unwrap_or_default().to_string();
        let mine = kind(&path);
        let mut files: Vec<PathBuf> = p
            .parent()
            .and_then(|d| std::fs::read_dir(d).ok())
            .map(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .filter(|f| kind(&f.to_string_lossy()) == mine && f.is_file())
                    .take(2000)
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by_key(|f| f.to_string_lossy().to_lowercase());
        let known: std::collections::HashMap<String, qt_model::DownloadTask> =
            self.store.downloads().unwrap_or_default().into_iter().map(|d| (d.file_path.clone(), d)).collect();
        let items: Vec<MediaItem> = files.iter().map(|f| file_item(f, known.get(&*f.to_string_lossy()))).collect();
        let at = files.iter().position(|f| f == p);
        let (items, at) = match at {
            Some(at) => (items, at),
            None => (vec![file_item(p, known.get(&path))], 0),
        };
        *self.play.queue.borrow_mut() =
            Queue { plain: items.clone(), items, at, title: String::new(), kind: Kind::File };
        self.start_at(at, true);
    }
    /// A web video by itself; "Up next" follows it.
    pub fn play_online(self: &Rc<Self>, item: MediaItem) {
        *self.play.queue.borrow_mut() =
            Queue { items: vec![item.clone()], plain: vec![item], at: 0, title: String::new(), kind: Kind::Video };
        self.start_at(0, false);
    }
    pub fn play_videos(self: &Rc<Self>, items: Vec<MediaItem>, at: usize, title: String) {
        *self.play.queue.borrow_mut() = Queue { plain: items.clone(), items, at, title, kind: Kind::Video };
        self.play.shuffle.set(false);
        self.start_at(at, true);
    }
    pub fn play_songs(self: &Rc<Self>, items: Vec<MediaItem>, at: usize, title: String) {
        *self.play.queue.borrow_mut() = Queue { plain: items.clone(), items, at, title, kind: Kind::Song };
        self.play.shuffle.set(false);
        self.start_at(at, false);
    }
    pub fn play_list(self: &Rc<Self>, items: Vec<MediaItem>, title: String, shuffle: bool) {
        let items: Vec<_> = items.into_iter().filter(|i| i.kind == qt_model::ItemKind::Video).collect();
        if items.is_empty() {
            return self.toast(t!("Nothing to play here."));
        }
        let songs = self.listing().is_some_and(|l| l.cards.borrow().get(0).is_some_and(|e| e.card.kind == "song"));
        let l = if shuffle { shuffled(items.clone()) } else { items.clone() };
        if songs {
            self.play_songs(l, 0, title);
        } else {
            self.play_videos(l, 0, title);
        }
        if shuffle {
            self.play.queue.borrow_mut().plain = items;
            self.play.shuffle.set(true);
            self.player_buttons();
        }
    }
    /// A link with a video and its playlist: the video plays, the list comes behind it.
    pub fn queue_from_link(self: &Rc<Self>, list: &str, video: &str) {
        let (yt, list, video) = (self.links.youtube.clone(), list.to_string(), video.to_string());
        self.task(async move { yt.playlist(&list, None).await.ok() }, move |a, d| {
            let id = urls::youtube_video_id(&video);
            let Some(d) = d.filter(|d| d.videos.items.len() > 1) else { return };
            let playing =
                a.play.now.borrow().as_ref().and_then(|n| urls::youtube_video_id(&n.item.url).map(str::to_string));
            if playing.as_deref() != id {
                return;
            }
            if let Some(at) = d.videos.items.iter().position(|i| urls::youtube_video_id(&i.url) == id) {
                *a.play.queue.borrow_mut() = Queue {
                    plain: d.videos.items.clone(),
                    items: d.videos.items,
                    at,
                    title: d.item.title,
                    kind: Kind::Video,
                };
                a.queue_changed();
            }
        });
    }
    pub fn play_next(self: &Rc<Self>, i: &MediaItem) {
        {
            let mut q = self.play.queue.borrow_mut();
            let at = (q.at + 1).min(q.items.len());
            q.items.insert(at, i.clone());
            q.plain.push(i.clone());
        }
        self.queue_changed();
        self.toast(t!("Plays next"));
    }
    pub fn unqueue(self: &Rc<Self>, i: usize) {
        {
            let mut q = self.play.queue.borrow_mut();
            if i == q.at || i >= q.items.len() {
                return;
            }
            let gone = q.items.remove(i);
            if let Some(p) = q.plain.iter().position(|x| x.url == gone.url) {
                q.plain.remove(p);
            }
            if i < q.at {
                q.at -= 1;
            }
        }
        self.queue_changed();
    }
    fn move_in_queue(self: &Rc<Self>, from: usize, to: usize) {
        {
            let mut q = self.play.queue.borrow_mut();
            if from == to || from >= q.items.len() || to >= q.items.len() {
                return;
            }
            let i = q.items.remove(from);
            q.items.insert(to, i);
            q.at = match q.at {
                a if a == from => to,
                a if from < a && a <= to => a - 1,
                a if to <= a && a < from => a + 1,
                a => a,
            };
        }
        self.queue_changed();
    }
    /// Where the list that is playing has this video; nothing for a list of one.
    pub fn place_in_queue(&self, url: &str) -> Option<usize> {
        let q = self.play.queue.borrow();
        q.items.iter().position(|i| i.url == url).filter(|_| q.items.len() > 1)
    }
    pub fn jump_to(self: &Rc<Self>, i: usize) {
        if i < self.play.queue.borrow().items.len() {
            self.start_at(i, true);
        }
    }

    /// Starts one entry of the queue. `show`: open its page (else only when a video page is open already).
    fn start_at(self: &Rc<Self>, at: usize, show: bool) {
        self.save_place(false);
        let (item, kind) = {
            let mut q = self.play.queue.borrow_mut();
            let Some(i) = q.items.get(at).cloned() else { return };
            q.at = at;
            (i, q.kind)
        };
        let p = self.ui.global::<Player>();
        self.play.turn.set(self.play.turn.get() + 1);
        self.play.count.stop();
        self.play.frames.borrow_mut().clear();
        p.set_countdown(0);
        p.set_error("".into());
        p.set_note("".into());
        p.set_preview(Image::default());
        let file = (kind == Kind::File).then(|| PathBuf::from(&item.url));
        let sound = kind == Kind::Song
            || file.as_ref().is_some_and(|f| mime_of(&f.to_string_lossy()).is_some_and(|m| m.starts_with("audio/")));
        let key = match kind {
            Kind::File => item.url.clone(),
            Kind::Song => format!("music:{}", item.url),
            Kind::Video => format!("web:{}", item.url),
        };
        let s = self.settings.get();
        let start_ms = self
            .store
            .play_position(&key)
            .ok()
            .flatten()
            .filter(|_| s.resume_playback && !sound)
            // The very end isn't worth going back to.
            .filter(|(at, long)| *long <= 0 || *at < long - 5_000)
            .map_or(0, |(at, _)| at);
        *self.play.now.borrow_mut() = Some(Now {
            key,
            file: file.clone(),
            sound,
            options: Vec::new(),
            headers: Vec::new(),
            whole: Arc::default(),
            details: None,
            hls: None,
            height: None,
            by_hand: false,
            swapping: false,
            shown_height: 0,
            switching: false,
            caption: None,
            language: None,
            _lines: Vec::new(),
            frames: file.as_ref().filter(|_| !sound).map(|f| f.to_string_lossy().into_owned()),
            frame_line: None,
            chapters: Vec::new(),
            skips: Vec::new(),
            skipped: None,
            start_ms,
            started: false,
            retried: false,
            ended: false,
            saved: Instant::now(),
            since: Instant::now(),
            told_first: false,
            item: item.clone(),
        });
        self.play.watch.new_video();
        self.play.with(Mpv::stop);
        p.set_active(true);
        p.set_music(sound);
        if sound {
            self.close_mini(false);
        }
        p.set_video(false);
        p.set_playing(true);
        p.set_buffering(true);
        p.set_ended(false);
        p.set_live(item.is_live);
        p.set_position(0.0);
        p.set_buffered(0.0);
        p.set_time(format::duration(start_ms / 1000).into());
        p.set_length(if item.duration_sec > 0 { format::duration(item.duration_sec) } else { String::new() }.into());
        p.set_chapters(Default::default());
        p.set_skips(Default::default());
        p.set_chapter("".into());
        p.set_caption("".into());
        p.set_captions(false);
        p.set_has_captions(false);
        p.set_quality("".into());
        self.titles();
        self.queue_changed();
        self.mark_playing();
        if self.mpv().is_none() {
            let why = self.play.failed.borrow().clone().unwrap_or_default();
            log::warn!("no player: {why}");
            if !cfg!(target_os = "linux") {
                self.toast_with(t!("A part of the app is missing, so videos can't play."), &t!("Repair"), |_| {
                    crate::settings::repair()
                });
            }
            self.show_player_page(show);
            self.play_error(t!("The player library (libmpv) isn't there. Settings → Tools says how to get it."));
            // What there is to read, and the download, don't need the player.
            if file.is_none() && !sound && qt_youtube::is_youtube(&item.url) {
                self.ui.global::<ui::Watch>().set_loading(true);
                self.fetch_page(&item.url);
            }
            return;
        }
        self.show_player_page(show);
        match file {
            Some(f) => self.start_file(&f),
            None => self.start_online(&item),
        }
        self.show_bar();
    }

    fn show_player_page(self: &Rc<Self>, show: bool) {
        let Some((url, sound)) = self.play.now.borrow().as_ref().map(|n| (n.item.url.clone(), n.sound)) else { return };
        if sound {
            if self.on_page("video") {
                self.go("song", "");
            }
            if self.on_page("song") {
                self.show_song();
            }
        } else if show || self.on_page("video") || self.on_page("song") {
            if self.route().is_some_and(|r| r.page == "video" && r.arg == url) {
                self.fill_watch();
            } else {
                self.go("video", &url);
            }
        } else {
            self.fill_watch();
        }
    }

    fn titles(self: &Rc<Self>) {
        let Some((item, file, sound)) =
            self.play.now.borrow().as_ref().map(|n| (n.item.clone(), n.file.is_some(), n.sound))
        else {
            return;
        };
        let p = self.ui.global::<Player>();
        p.set_title(item.title.as_str().into());
        p.set_window_title(item.title.as_str().into());
        p.set_by(
            if file { t!("On this computer") } else { item.uploader.trim_end_matches(" - Topic").to_string() }.into(),
        );
        let url =
            item.thumbnail.clone().unwrap_or_else(|| if file { format!("file:{}", item.url) } else { String::new() });
        let turn = self.play.turn.get();
        let got = self.pictures.get(&url, if sound { Shape::Large } else { Shape::Wide }, move || {
            if let Some(a) = app::get()
                && a.play.turn.get() == turn
            {
                a.titles();
            }
        });
        let img = got.unwrap_or_default();
        if sound {
            let c = pictures::main_colour(&img).unwrap_or(crate::theme::rgb(0x24303A));
            self.ui.global::<Song>().set_tint(c);
        }
        p.set_cover(img);
    }

    fn start_file(self: &Rc<Self>, f: &Path) {
        let s = self.settings.get();
        let own: Vec<(String, PathBuf)> = if self.play.is_song() { Vec::new() } else { sidecars::find(f) };
        let tags: Vec<&str> = own.iter().map(|c| c.0.as_str()).collect();
        let first = sidecars::preferred(&tags, &s.language).filter(|_| s.auto_subtitles);
        let captions = own.iter().map(|(l, p)| (p.to_string_lossy().into_owned(), l.clone(), l.clone())).collect();
        let (start_ms, sound) = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            n.started = true;
            (n.start_ms, n.sound)
        };
        let m = Media {
            url: f.to_string_lossy().into_owned(),
            audio: None,
            headers: Vec::new(),
            start_ms,
            sound_only: sound,
            paused: false,
            captions,
            caption: first,
            rough: true,
        };
        self.load(&m);
        self.ui.global::<Player>().set_captions(first.is_some());
        self.record(true);
    }

    fn start_online(self: &Rc<Self>, item: &MediaItem) {
        let turn = self.play.turn.get();
        let (yt, url) = (self.links.youtube.clone(), item.url.clone());
        let Some(cell) = self.play.now.borrow().as_ref().map(|n| n.whole.clone()) else { return };
        if !qt_youtube::is_youtube(&url) {
            let links = self.links.clone();
            self.task(async move { links.resolve(&url, &[]).await }, move |a, f| {
                if a.play.turn.get() != turn {
                    return;
                }
                if f.options.is_empty() {
                    return a.play_failed(f.error.unwrap_or_else(|| "Nothing to play".into()));
                }
                if let Some(n) = a.play.now.borrow_mut().as_mut() {
                    (n.options, n.headers) = (f.options, f.headers);
                    n.item.thumbnail = n.item.thumbnail.take().or(f.thumbnail);
                }
                a.titles();
                a.open_stream(None);
            });
            return;
        }
        // The page's words come within a second; the first minute of the video too. The complete streams take longer.
        let (yt1, url1) = (yt.clone(), url.clone());
        self.task(async move { yt1.quick(&url1).await }, move |a, d| {
            if a.play.turn.get() == turn
                && let Some(d) = d
            {
                a.take_streams(Arc::new(d), false);
            }
        });
        self.fetch_page(&url);
        self.task(async move { whole(&cell, &yt, &url).await }, move |a, d| {
            if a.play.turn.get() != turn {
                return;
            }
            match d {
                Ok(d) if !d.options.is_empty() || d.hls_url.is_some() => a.take_streams(d, true),
                d => {
                    let why =
                        d.map_or_else(Some, |d| d.stream_error.clone()).unwrap_or_else(|| "Video unavailable".into());
                    // What already plays goes on as far as it can.
                    if a.play.with(|m| !m.state().loaded).unwrap_or(true) {
                        a.play_failed(why);
                    }
                }
            }
        });
        if self.settings.get().sponsor_block
            && !self.play.is_song()
            && let Some(id) = urls::youtube_video_id(&item.url).map(str::to_string)
        {
            let http = self.http.clone();
            self.task(async move { qt_extract::sponsor::segments(&http, &id).await }, move |a, l| {
                if a.play.turn.get() == turn && !l.is_empty() {
                    if let Some(n) = a.play.now.borrow_mut().as_mut() {
                        n.skips = l;
                    }
                    a.marks();
                }
            });
        }
    }

    /// Titles, chapters, captions and "Up next" of the playing video.
    /// Title, channel, suggestions and comments.
    fn fetch_page(self: &Rc<Self>, url: &str) {
        let turn = self.play.turn.get();
        let (yt, url) = (self.links.youtube.clone(), url.to_string());
        self.task(async move { yt.page(&url).await }, move |a, page| {
            if a.play.turn.get() != turn {
                return;
            }
            match page {
                Ok(d) => a.know_page(d),
                Err(e) => {
                    log::warn!("no page for this video: {}", qt_common::errors::friendly(&e.to_string()));
                    a.watch_failed();
                }
            }
        });
    }
    fn know_page(self: &Rc<Self>, d: VideoDetails) {
        if let Some(n) = self.play.now.borrow_mut().as_mut() {
            let keep = n.item.thumbnail.take();
            let mut i = d.item.clone();
            i.url = n.item.url.clone();
            i.thumbnail = keep.or(i.thumbnail);
            if i.title.is_empty() {
                i.title = n.item.title.clone();
            }
            if i.duration_sec <= 0 {
                i.duration_sec = n.item.duration_sec;
            }
            n.item = i;
            n.chapters = d.chapters.clone();
        }
        self.titles();
        if self.play.mpv.borrow().is_some() {
            self.record(true);
        }
        self.watch_page(d);
        self.marks();
    }

    fn take_streams(self: &Rc<Self>, d: Arc<VideoDetails>, complete: bool) {
        let started = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            if !complete && n.details.is_some() {
                return;
            }
            // Only a format that both have can go on under the first addresses.
            n.options = d.options.clone();
            n.headers = d.headers.clone();
            n.hls = d.hls_url.clone();
            if complete {
                n.chapters = if n.chapters.is_empty() { d.chapters.clone() } else { n.chapters.clone() };
                n.details = Some(d.clone());
            }
            n.started
        };
        let live =
            d.item.is_live || d.hls_url.is_some() && !d.options.iter().any(|o| o.protocol == StreamProtocol::Http);
        self.ui.global::<Player>().set_live(live);
        self.ui.global::<Player>().set_has_captions(!d.subtitles.is_empty());
        if !started {
            self.open_stream(None);
        } else {
            self.quality_shown();
        }
        if complete {
            self.marks();
        }
    }

    /// Finds a new address for a stream whose old one is refused.
    fn renewal(&self, n: &Now) -> Renew {
        let (cell, page, youtube) = (n.whole.clone(), n.item.url.clone(), self.links.youtube.clone());
        Arc::new(move |old: String| {
            let (cell, page, yt) = (cell.clone(), page.clone(), youtube.clone());
            Box::pin(async move {
                let d = whole(&cell, &yt, &page).await.ok()?;
                let new = same_stream(&d, &old)?;
                if new != old {
                    return Some(new);
                }
                // The complete addresses expired too (a video paused for hours).
                yt.forget(&page);
                let d = yt.details(&page).await.ok()?;
                same_stream(&d, &old).filter(|n| *n != old)
            })
        })
    }

    /// Opens the chosen quality, at `at` or where it should start.
    fn open_stream(self: &Rc<Self>, at: Option<(i64, bool)>) {
        let Some(w) = self.works.get() else {
            // Opened with a link: the engine is still starting.
            slint::Timer::single_shot(Duration::from_millis(80), move || {
                if let Some(a) = app::get() {
                    a.open_stream(at);
                }
            });
            return;
        };
        let media = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            n.started = true;
            n.switching = at.is_some() && self.ui.global::<Player>().get_video();
            let captions: Vec<_> = n.caption.iter().cloned().collect();
            let caption = self.ui.global::<Player>().get_captions().then_some(0).filter(|_| !captions.is_empty());
            let (start_ms, paused) = at.unwrap_or((n.start_ms, false));
            let video =
                if n.sound { None } else { choose(&n.options, n.height.unwrap_or(self.settings.get().play_height)) };
            let sound = best_sound(&n.options);
            let mut url = video.or(sound).or(n.options.first()).map(|o| (o.url.clone(), o.protocol));
            let mut audio = video.and_then(|v| v.audio_url.clone());
            if let (Some(l), Some(d)) = (&n.language, &n.details)
                && let Some(l) = d.audio_languages.iter().find(|x| x.id == *l)
            {
                if n.sound { url = Some((l.url.clone(), StreamProtocol::Http)) } else { audio = Some(l.url.clone()) }
            }
            n.shown_height = video.map_or(0, |v| v.height);
            let direct = match (&url, &n.hls) {
                (None, Some(h)) => Some(h.clone()),
                (Some((_, StreamProtocol::Hls)), _) => url.as_ref().map(|u| u.0.clone()),
                _ => None,
            };
            if let Some(h) = direct {
                n._lines.clear();
                Media {
                    url: h,
                    audio,
                    headers: n.headers.clone(),
                    start_ms,
                    sound_only: n.sound,
                    paused,
                    captions,
                    caption,
                    rough: at.is_none(),
                }
            } else {
                let Some((url, _)) = url else { return };
                let renew = self.renewal(n);
                let open = |u: &str| w.relay.open(u, &n.headers, Some(renew.clone()));
                let main = open(&url);
                let side = audio.as_deref().map(open);
                let small = n
                    .options
                    .iter()
                    .filter(|o| o.kind == FormatKind::Video && o.height >= 144 && o.protocol == StreamProtocol::Http)
                    .min_by_key(|o| o.height);
                if n.frame_line.is_none() && !n.sound {
                    n.frame_line = small.map(|o| open(&o.url));
                    n.frames = n.frame_line.as_ref().map(|l| l.url.clone());
                }
                let m = Media {
                    url: main.url.clone(),
                    audio: side.as_ref().map(|l| l.url.clone()),
                    headers: Vec::new(),
                    start_ms,
                    sound_only: n.sound,
                    paused,
                    captions,
                    caption,
                    rough: at.is_none(),
                };
                n._lines = std::iter::once(main).chain(side).collect();
                m
            }
        };
        self.load(&media);
        self.quality_shown();
    }

    /// A video opened before the window can show it would play without its picture.
    fn load(self: &Rc<Self>, m: &Media) {
        if m.sound_only || self.play.surface.get() {
            self.play.waiting.take();
            return self.load_now(m);
        }
        let first = self.play.waiting.replace(Some(m.clone())).is_none();
        self.video_window().request_redraw();
        if first {
            // A window that is never painted (minimised, no graphics) still gives the sound.
            slint::Timer::single_shot(Duration::from_secs(2), || {
                if let Some(a) = app::get()
                    && let Some(m) = a.play.waiting.take()
                {
                    a.load_now(&m);
                }
            });
        }
    }
    fn surface_ready(self: &Rc<Self>) {
        self.play.surface.set(true);
        match self.play.waiting.take() {
            Some(m) => self.load_now(&m),
            // mpv notices a moment later that the other window took its drawing away, and only then drops the picture.
            None => {
                for ms in [0, 60, 200, 600, 1500] {
                    slint::Timer::single_shot(Duration::from_millis(ms), || {
                        if let Some(a) = app::get().filter(|a| a.play.surface.get() && !a.play.is_song()) {
                            a.play.with(|m| m.picture_back());
                        }
                    });
                }
            }
        }
    }
    fn load_now(self: &Rc<Self>, m: &Media) {
        *self.play.last.borrow_mut() = Some(m.clone());
        let easy = self.easy_level();
        self.play.with(|p| {
            p.ease(easy);
            p.load(m);
            p.speed(self.play.speed.get());
        });
        // Another quality of the same video keeps how it is shown.
        if !self.play.now.borrow().as_ref().is_some_and(|n| n.switching) {
            self.play.zoom.set((1.0, 0.0, 0.0));
            self.play.turned.set(0);
            self.play.with(|p| {
                p.zoom(1.0, 0.0, 0.0);
                p.rotate(0);
            });
        }
        self.watch_smoothness();
        self.player_buttons();
    }

    fn play_failed(self: &Rc<Self>, why: String) {
        // One bad song doesn't stop the music.
        let songs = {
            let q = self.play.queue.borrow();
            q.kind == Kind::Song && q.at + 1 < q.items.len()
        };
        if songs {
            self.toast(t!("Skipped a song that can't be played"));
            return self.start_at(self.play.queue.borrow().at + 1, false);
        }
        self.play_error(tr(&qt_common::errors::friendly(&why)));
    }
    fn play_error(self: &Rc<Self>, text: String) {
        let p = self.ui.global::<Player>();
        p.set_buffering(false);
        p.set_playing(false);
        p.set_error_button(
            if self.play.file().is_some() { t!("Open with another player") } else { t!("Try again") }.into(),
        );
        p.set_error(text.into());
        self.watch_failed();
        self.show_bar();
    }

    // Following the player.

    fn player_changed(self: &Rc<Self>) {
        self.follow_player();
        self.mini_shows();
    }
    fn follow_player(self: &Rc<Self>) {
        let Some(s) = self.play.with(|m| m.state()) else { return };
        let p = self.ui.global::<Player>();
        let Some((sound, live)) = self.play.now.borrow().as_ref().map(|n| (n.sound, p.get_live())) else { return };
        if !s.active {
            return;
        }
        self.swapped(s.swap);
        let switching = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            // The new form has a picture, or turned out to have none.
            if n.switching
                && (s.error.is_some()
                    || s.loaded
                        && (s.has_video()
                            || s.ended
                            || s.position_ms > 0 && !s.buffering && s.tracks_of(TrackKind::Video).next().is_none()))
            {
                n.switching = false;
                self.video_window().request_redraw();
            }
            n.switching
        };
        if let Some(e) = &s.error {
            let (again, file) = {
                let mut n = self.play.now.borrow_mut();
                let Some(n) = n.as_mut() else { return };
                let again = !n.retried && n.file.is_none() && n.details.is_some();
                n.retried = true;
                (again, n.file.is_some())
            };
            if again {
                return self.open_stream(Some((s.position_ms, false)));
            }
            if p.get_error().is_empty() {
                if file {
                    self.play_error(t!("This file can't be played. It may be damaged, or not a video at all."));
                } else if self.play.now.borrow().as_ref().is_some_and(|n| n.details.is_some()) {
                    self.play_failed(e.clone());
                }
            }
            return;
        }
        let part = |ms: i64| if s.duration_ms > 0 { (ms as f32 / s.duration_ms as f32).clamp(0.0, 1.0) } else { 0.0 };
        p.set_playing(!s.paused && !s.ended);
        if !s.paused
            && !self.settings.get().background_play
            && (!self.mini_on() && self.ui.window().is_minimized()
                || self.play.painted.get().elapsed() > Duration::from_secs(3))
        {
            self.play.with(|m| m.pause(true));
        }
        self.hold_screen(!sound && s.has_video(), s.loaded && !s.paused && !s.ended);
        p.set_buffering(s.buffering);
        p.set_ended(s.ended);
        p.set_position(part(s.position_ms));
        p.set_buffered(part(s.buffered_ms));
        p.set_time(format::duration(s.position_ms / 1000).into());
        if s.duration_ms > 0 && !live {
            p.set_length(format::duration(s.duration_ms / 1000).into());
        }
        p.set_video((switching || s.loaded && s.has_video()) && !sound);
        p.set_caption(s.caption.as_str().into());
        if !s.loaded {
            return;
        }
        if self.play.file().is_some() {
            p.set_has_captions(!sound);
            let own: Vec<Chapter> =
                s.chapters.iter().map(|c| Chapter { title: c.title.clone(), start_ms: c.start_ms }).collect();
            let known = self.play.now.borrow().as_ref().map_or(0, |n| n.chapters.len());
            if own.len() > 1 && known != own.len() {
                if let Some(n) = self.play.now.borrow_mut().as_mut() {
                    n.chapters = own;
                }
                self.marks();
            }
            if s.height > 0 {
                p.set_quality(format!("{}p", format::picture_height(s.width, s.height)).into());
                self.file_facts(&s);
            }
        }
        let name = self
            .play
            .now
            .borrow()
            .as_ref()
            .and_then(|n| n.chapters.iter().rev().find(|c| c.start_ms <= s.position_ms).map(|c| c.title.clone()))
            .unwrap_or_default();
        p.set_chapter(name.into());
        if p.get_skips().row_count() == 0 && s.duration_ms > 0 {
            self.marks();
        }
        self.skip_parts(s.position_ms);
        self.tell_desktop(&s);
        let ended_now = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            let now = s.ended && !n.ended;
            n.ended = s.ended;
            now
        };
        if ended_now && self.cut_short(&s) {
            return;
        }
        if ended_now {
            self.save_place(true);
            self.video_ended();
        } else if !s.paused
            && self.play.now.borrow().as_ref().is_some_and(|n| n.saved.elapsed() > Duration::from_secs(5))
        {
            self.save_place(false);
        }
        if let Sleep::At(t) = self.play.sleep.get()
            && Instant::now() >= t
        {
            self.play.sleep.set(Sleep::Off);
            self.play.with(|m| m.pause(true));
            self.toast(t!("Sleep timer: paused. Good night."));
        }
    }

    fn marks(self: &Rc<Self>) {
        let long = self.play.with(|m| m.state().duration_ms).unwrap_or(0);
        let p = self.ui.global::<Player>();
        let n = self.play.now.borrow();
        let Some(n) = n.as_ref() else { return };
        let long = if long > 0 { long } else { n.item.duration_sec * 1000 };
        if long <= 0 {
            return;
        }
        let at = |ms: i64| ms as f32 / long as f32;
        let ends = n.chapters.iter().skip(1).map(|c| c.start_ms).chain([long]);
        let l: Vec<Mark> = n
            .chapters
            .iter()
            .zip(ends)
            .map(|(c, e)| Mark { at: at(c.start_ms), end: at(e), title: c.title.as_str().into() })
            .collect();
        let times = n.chapters.iter().map(|c| format::duration(c.start_ms / 1000).into()).collect();
        let w = self.ui.global::<ui::Watch>();
        w.set_chapters(model(l.clone()));
        w.set_chapter_times(model(times));
        p.set_chapters(model(l));
        p.set_skips(model(
            n.skips
                .iter()
                .map(|s| Mark { at: at(s.start_ms), end: at(s.end_ms), title: s.category.as_str().into() })
                .collect(),
        ));
    }

    fn skip_parts(self: &Rc<Self>, at: i64) {
        let found = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            let i =
                n.skips.iter().position(|s| s.category != "poi_highlight" && at >= s.start_ms && at < s.end_ms - 400);
            // Going back into a skipped part on purpose shows it.
            let Some(i) = i.filter(|i| n.skipped != Some(*i)) else { return };
            n.skipped = Some(i);
            n.skips[i].clone()
        };
        log::info!("left out {} s ({})", (found.end_ms - at) / 1000, found.category);
        self.play.watch.disturbed();
        self.play.with(|m| m.seek(found.end_ms, true));
        self.player_note(tr(&qt_extract::sponsor::label(&found.category)));
    }
    fn player_note(&self, text: String) {
        let p = self.ui.global::<Player>();
        p.set_note(text.into());
        let ui = self.ui.as_weak();
        self.play.note.start(slint::TimerMode::SingleShot, Duration::from_millis(1600), move || {
            if let Some(u) = ui.upgrade() {
                u.global::<Player>().set_note("".into());
            }
        });
    }

    fn video_ended(self: &Rc<Self>) {
        if self.play.sleep.get() == Sleep::EndOfVideo {
            self.play.sleep.set(Sleep::Off);
            return;
        }
        let (kind, at, len) = {
            let q = self.play.queue.borrow();
            (q.kind, q.at, q.items.len())
        };
        let s = self.settings.get();
        match kind {
            Kind::Song => match self.play.repeat.get() {
                2 => self.replay(),
                _ if at + 1 < len => self.start_at(at + 1, false),
                1 => self.start_at(0, false),
                _ => {}
            },
            Kind::File => match s.video_end_mode {
                VideoEndMode::RepeatOne => self.replay(),
                VideoEndMode::RepeatAll if at + 1 < len => self.start_at(at + 1, false),
                VideoEndMode::RepeatAll if len > 1 => self.start_at(0, false),
                VideoEndMode::Shuffle if len > 1 => self.start_at((at + 1 + random(len - 1)) % len, false),
                _ => {}
            },
            Kind::Video if s.autoplay_next => {
                if let Some(next) = self.next_item() {
                    self.count_down(next.title);
                }
            }
            Kind::Video => {}
        }
    }
    fn replay(&self) {
        self.play.with(|m| {
            m.seek(0, true);
            m.pause(false);
        });
    }
    fn next_item(&self) -> Option<MediaItem> {
        let q = self.play.queue.borrow();
        q.items.get(q.at + 1).cloned().or_else(|| if q.kind == Kind::Video { self.up_next() } else { None })
    }
    fn count_down(self: &Rc<Self>, title: String) {
        let p = self.ui.global::<Player>();
        p.set_next_title(title.into());
        p.set_countdown(5);
        p.set_awake(true);
        let me = Rc::downgrade(self);
        self.play.count.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            let Some(a) = me.upgrade() else { return };
            let p = a.ui.global::<Player>();
            let n = p.get_countdown() - 1;
            p.set_countdown(n.max(0));
            if n <= 0 {
                a.play.count.stop();
                a.play_step(1);
            }
        });
    }

    fn play_step(self: &Rc<Self>, by: isize) {
        let (at, len, kind) = {
            let q = self.play.queue.borrow();
            (q.at, q.items.len(), q.kind)
        };
        self.ui.global::<Player>().set_countdown(0);
        self.play.count.stop();
        // Early in a song "previous" means "from the start"; at the start it means the one before.
        if by < 0 && (at == 0 || self.play.position() > 4000) {
            return self.replay();
        }
        match at.checked_add_signed(by) {
            Some(n) if n < len => self.start_at(n, false),
            _ if by > 0 && kind == Kind::Song && self.play.repeat.get() == 1 => self.start_at(0, false),
            _ if by > 0 && kind == Kind::Video => {
                if let Some(i) = self.up_next() {
                    {
                        let mut q = self.play.queue.borrow_mut();
                        // The way back stays open.
                        q.items.push(i.clone());
                        q.plain.push(i);
                        q.title.clear();
                    }
                    self.start_at(at + 1, false);
                }
            }
            _ => {}
        }
    }

    /// Remembers how far it was watched.
    pub fn save_place(self: &Rc<Self>, ended: bool) {
        let Some(s) = self.play.with(|m| m.state()) else { return };
        if s.loaded && s.position_ms > 0 {
            self.write_place(if ended { s.duration_ms } else { s.position_ms }, s.duration_ms, false);
        }
    }
    /// The entry in the history, newest first.
    fn record(self: &Rc<Self>, opened: bool) {
        let (at, long) =
            self.play.now.borrow().as_ref().map_or((0, 0), |n| (n.start_ms, n.item.duration_sec.max(0) * 1000));
        self.write_place(at, long, opened);
    }
    fn write_place(self: &Rc<Self>, at: i64, long: i64, opened: bool) {
        let (e, live) = {
            let mut n = self.play.now.borrow_mut();
            let Some(n) = n.as_mut() else { return };
            n.saved = Instant::now();
            let e = PlayHistoryEntry {
                key: n.key.clone(),
                title: n.item.title.clone(),
                position_ms: at,
                duration_ms: long,
                opened_at: now_ms(),
                thumbnail: n.item.thumbnail.clone().filter(|t| urls::is_web_link(t)),
                uploader: Some(n.item.uploader.clone()).filter(|u| !u.is_empty()),
            };
            (e, n.item.is_live)
        };
        if self.settings.get().play_history && !e.title.is_empty() && !(live && !opened) {
            let _ = self.store.save_play(&e, opened);
        }
    }

    // The bar, buttons, queue.

    pub fn show_bar(&self) {
        let open = self.play.now.borrow().as_ref().is_some_and(|n| {
            let r = self.route();
            let on = |p: &str| r.as_ref().is_some_and(|r| r.page == p);
            !(on("video") && !n.sound && r.as_ref().is_some_and(|r| r.arg == n.item.url)) && !(on("song") && n.sound)
        });
        self.ui.global::<Player>().set_bar(open);
    }

    pub fn queue_changed(self: &Rc<Self>) {
        let q = self.play.queue.borrow().clone();
        let p = self.ui.global::<Player>();
        let many = q.items.len() > 1;
        p.set_queue(if many { format!("{} / {}", q.at + 1, q.items.len()) } else { String::new() }.into());
        p.set_has_previous(q.at > 0);
        p.set_has_next(
            q.at + 1 < q.items.len()
                || q.kind == Kind::Video && self.up_next().is_some()
                || q.kind == Kind::Song && self.play.repeat.get() == 1,
        );
        let list = |name: &str, shape| {
            let l = CardList::new(&self.pictures, shape, self.entries(q.items.clone(), q.kind == Kind::Song));
            self.shelves.borrow_mut().insert(name.into(), l.clone());
            l.model()
        };
        let w = self.ui.global::<ui::Watch>();
        match q.kind {
            Kind::Song => {
                let g = self.ui.global::<Song>();
                g.set_queue(list("music-queue", Shape::SmallSquare));
                g.set_index(q.at as i32);
                g.set_title(q.title.into());
                w.set_queue(Default::default());
                p.set_beside(Default::default());
            }
            Kind::Video => {
                w.set_queue(if many && !q.title.is_empty() { list("queue", Shape::Row) } else { Default::default() });
                w.set_queue_title(q.title.into());
                p.set_beside(Default::default());
            }
            Kind::File => {
                let sound = self.play.is_song();
                if sound {
                    let g = self.ui.global::<Song>();
                    g.set_queue(list("music-queue", Shape::SmallSquare));
                    g.set_index(q.at as i32);
                    g.set_title(t!("In this folder").into());
                }
                w.set_queue(Default::default());
                p.set_beside(if many && !sound { list("beside", Shape::Row) } else { Default::default() });
            }
        }
    }
    /// The other files of the folder, for the video page.
    pub fn folder_cards(&self) -> Vec<crate::cards::Entry> {
        self.entries(self.play.queue.borrow().items.clone(), false)
    }

    pub fn player_buttons(&self) {
        let p = self.ui.global::<Player>();
        p.set_speed(speed_text(self.play.speed.get()).into());
        p.set_shuffle(self.play.shuffle.get());
        p.set_repeat(["", "all", "one"][self.play.repeat.get() as usize].into());
        p.set_muted(self.play.muted.get());
    }
    fn quality_shown(&self) {
        let n = self.play.now.borrow();
        let text = n
            .as_ref()
            .filter(|n| !n.sound && n.file.is_none() && n.shown_height > 0)
            .map(|n| format!("{}p", n.shown_height))
            .unwrap_or_default();
        self.ui.global::<Player>().set_quality(text.into());
    }
    fn volume_shown(&self) {
        self.ui.global::<Player>().set_volume(self.settings.get().volume as f32 / 100.0);
    }
    pub fn set_volume(&self, v: i32) {
        let v = v.clamp(0, 150) as u32;
        self.set(|s| s.volume = v);
        self.play.muted.set(false);
        self.play.with(|m| {
            m.volume(v);
            m.mute(false);
        });
        self.volume_shown();
        self.player_buttons();
        self.player_note(t!("Volume {} %", v));
    }
    fn set_speed(&self, v: f32) {
        self.play.speed.set(v);
        self.play.with(|m| m.speed(v));
        self.set(|s| s.playback_speed = v);
        self.player_buttons();
        self.player_note(speed_text(v));
    }

    pub fn seek_part(self: &Rc<Self>, x: f32, exact: bool) {
        let Some(s) = self.play.with(|m| m.state()).filter(|s| s.duration_ms > 0) else { return };
        self.seek_to((f64::from(x) * s.duration_ms as f64) as i64, exact);
    }
    pub fn seek_to(self: &Rc<Self>, ms: i64, exact: bool) {
        self.play.count.stop();
        self.ui.global::<Player>().set_countdown(0);
        if let Some(n) = self.play.now.borrow_mut().as_mut() {
            // A part chosen by hand is shown, not skipped.
            n.skipped = n.skips.iter().position(|s| ms >= s.start_ms && ms < s.end_ms);
        }
        self.play.watch.disturbed();
        self.play.with(|m| {
            // At its end the player stands still; going back means watching again.
            let ended = m.state().ended;
            m.seek(ms, exact);
            if ended {
                m.pause(false);
            }
        });
        self.player_changed();
    }

    pub fn player_run(self: &Rc<Self>, what: &str) {
        let step = i64::from(self.settings.get().seek_step_sec) * 1000;
        let by = |ms: i64| {
            self.seek_to(self.play.position() + ms, true);
            self.player_note(format!("{}{} s", if ms > 0 { "+" } else { "−" }, ms.abs() / 1000));
        };
        let p = self.ui.global::<Player>();
        match what {
            "toggle" => {
                if !p.get_error().is_empty() {
                    return self.player_run("error");
                }
                self.play.count.stop();
                p.set_countdown(0);
                self.play.with(Mpv::toggle);
                p.set_awake(true);
                self.save_place(false);
            }
            "next" => self.play_step(1),
            "previous" => self.play_step(-1),
            "stay" => {
                self.play.count.stop();
                p.set_countdown(0);
            }
            "back" => by(-step),
            "forward" => by(step),
            "back-5" => by(-5000),
            "forward-5" => by(5000),
            "back-10" => by(-10_000),
            "forward-10" => by(10_000),
            "louder" => self.set_volume(self.settings.get().volume as i32 + 5),
            "quieter" => self.set_volume(self.settings.get().volume as i32 - 5),
            "mute" => {
                let on = !self.play.muted.get();
                self.play.muted.set(on);
                self.play.with(|m| m.mute(on));
                self.player_buttons();
                self.player_note(if on { t!("Sound off") } else { t!("Sound on") });
            }
            "slower" | "faster" => {
                let now = self.play.speed.get();
                let next = if what == "faster" {
                    SPEEDS.iter().find(|s| **s > now + 0.01)
                } else {
                    SPEEDS.iter().rev().find(|s| **s < now - 0.01)
                };
                if let Some(s) = next {
                    self.set_speed(*s);
                }
            }
            "hold" => {
                let v = self.settings.get().hold_speed;
                self.play.held.set(true);
                self.play.with(|m| m.speed(v));
                p.set_speed(speed_text(v).into());
                p.set_rate_held(true);
            }
            "release" => {
                self.play.held.set(false);
                self.play.with(|m| m.speed(self.play.speed.get()));
                p.set_rate_held(false);
                self.player_buttons();
            }
            "shuffle" => self.shuffle(),
            "repeat" => {
                self.play.repeat.set((self.play.repeat.get() + 1) % 3);
                self.player_buttons();
                self.queue_changed();
            }
            "full" => self.full_screen(!p.get_full()),
            "mini" => self.small_window(!p.get_mini()),
            "theatre" => p.set_theatre(!p.get_theatre()),
            "captions" => self.toggle_captions(),
            "listen" => {
                let on = p.get_video();
                self.play.with(|m| m.sound_only(on));
                self.toast(if on { t!("Only the sound now. It costs less power.") } else { t!("The picture is back") });
            }
            "open" => {
                let to = self.play.now.borrow().as_ref().map(|n| (n.sound, n.item.url.clone()));
                match to {
                    Some((true, _)) => self.go("song", ""),
                    Some((false, u)) => self.go("video", &u),
                    None => {}
                }
            }
            "stop" => {
                self.save_place(false);
                self.play.turn.set(self.play.turn.get() + 1);
                self.play.with(Mpv::stop);
                self.play.waiting.take();
                *self.play.now.borrow_mut() = None;
                self.play.count.stop();
                p.set_active(false);
                p.set_video(false);
                p.set_playing(false);
                self.hold_screen(false, false);
                p.set_countdown(0);
                p.set_window_title("".into());
                if p.get_full() {
                    self.full_screen(false);
                }
                self.close_mini(false);
                self.show_bar();
                if let Some(m) = self.play.media.borrow_mut().as_mut() {
                    let _ = m.set_playback(souvlaki::MediaPlayback::Stopped);
                }
                if self.on_page("video") || self.on_page("song") {
                    self.back();
                }
            }
            "error" => match self.play.file() {
                Some(f) => {
                    crate::system::open_path(&f);
                }
                None => {
                    if let Some(i) = self.play.item() {
                        self.links.youtube.forget(&i.url);
                        let at = self.play.queue.borrow().at;
                        self.start_at(at, false);
                    }
                }
            },
            other => log::warn!("no player action {other}"),
        }
    }

    fn shuffle(self: &Rc<Self>) {
        let on = !self.play.shuffle.get();
        self.play.shuffle.set(on);
        {
            let mut q = self.play.queue.borrow_mut();
            let Some(now) = q.items.get(q.at).cloned() else { return };
            if on {
                let rest: Vec<_> =
                    q.items.iter().enumerate().filter(|(i, _)| *i != q.at).map(|(_, x)| x.clone()).collect();
                q.items = std::iter::once(now).chain(shuffled(rest)).collect();
                q.at = 0;
            } else {
                q.items = q.plain.clone();
                q.at = q.items.iter().position(|i| i.url == now.url).unwrap_or(0);
            }
        }
        self.player_buttons();
        self.queue_changed();
    }

    pub fn full_screen(self: &Rc<Self>, on: bool) {
        let p = self.ui.global::<Player>();
        if on && !self.play.active() {
            return;
        }
        if p.get_mini() {
            self.small_window(false);
        }
        p.set_full(on);
        self.ui.window().set_fullscreen(on);
        self.ui.invoke_focus_page();
    }
    /// The screen doesn't go dark while a video plays; the computer doesn't sleep while a song does.
    fn hold_screen(&self, video: bool, playing: bool) {
        let want = (playing && video, playing);
        if self.play.awake.replace(want) == want {
            return;
        }
        // Asking the desktop can take a moment.
        let holder = self.play.holder.clone();
        std::thread::spawn(move || {
            let mut h = holder.lock().unwrap_or_else(|e| e.into_inner());
            *h = None;
            if want.1 {
                let made = keepawake::Builder::default()
                    .display(want.0)
                    .idle(true)
                    .reason("Playing")
                    .app_name("QuickTube")
                    .app_reverse_domain("com.edureminder.QuickTubeDesktop")
                    .create();
                match made {
                    Ok(k) => *h = Some(k),
                    Err(_) => log::info!("the desktop can't be asked to stay awake"),
                }
            }
        });
    }

    // Captions.

    fn toggle_captions(self: &Rc<Self>) {
        let p = self.ui.global::<Player>();
        if p.get_captions() {
            self.play.with(|m| m.caption_track(None));
            p.set_captions(false);
            p.set_caption("".into());
            return self.player_note(t!("Captions off"));
        }
        let tracks = self.play.with(|m| m.state().tracks).unwrap_or_default();
        if let Some(t) = tracks.iter().find(|t| t.kind == TrackKind::Caption) {
            self.play.with(|m| m.caption_track(Some(t.id)));
            p.set_captions(true);
            return self.player_note(t!("Captions on"));
        }
        let subs = self
            .play
            .now
            .borrow()
            .as_ref()
            .and_then(|n| n.details.clone())
            .map(|d| d.subtitles.clone())
            .unwrap_or_default();
        let lang = self.settings.get().language;
        let best = qt_download::captions::pick(&subs, &lang, 1);
        match best.first() {
            Some(c) => self.add_caption(&c.url, &c.label, &c.language),
            None => self.player_note(t!("No captions here")),
        }
    }
    fn add_caption(&self, url: &str, label: &str, lang: &str) {
        self.play.with(|m| m.add_caption(url, label, lang));
        if let Some(n) = self.play.now.borrow_mut().as_mut() {
            n.caption = Some((url.into(), label.into(), lang.into()));
        }
        self.ui.global::<Player>().set_captions(true);
        self.player_note(t!("Captions: {}", label));
    }
    /// The caption style from the settings.
    pub fn caption_look(&self) {
        let c = self.settings.get().caption_style;
        let p = self.ui.global::<Player>();
        let back = Color::from_argb_encoded(c.background_color).with_alpha(c.background_opacity);
        p.set_cap_size(c.size);
        p.set_cap_color(Color::from_argb_encoded(c.text_color));
        p.set_cap_bold(c.bold);
        p.set_cap_outline(c.outline || c.background == CaptionBackground::None);
        p.set_cap_place(c.position);
        p.set_cap_box(if c.background == CaptionBackground::None { Color::from_argb_u8(0, 0, 0, 0) } else { back });
        p.set_cap_fades(c.background == CaptionBackground::Gradient);
    }

    // Menus.

    fn player_menu(self: &Rc<Self>, what: &str, x: f32, y: f32) {
        let s = self.play.with(|m| m.state()).unwrap_or_default();
        let (title, m): (String, Vec<Line>) = match what {
            "speed" => {
                let now = self.play.speed.get();
                (
                    t!("Speed"),
                    SPEEDS
                        .iter()
                        .map(|v| {
                            line(if *v == 1.0 { t!("Normal") } else { speed_text(*v) }, Default::default(), move |a| {
                                a.set_speed(*v)
                            })
                            .on((now - v).abs() < 0.01)
                        })
                        .collect(),
                )
            }
            "quality" => (t!("Quality"), self.quality_menu()),
            "captions" => (t!("Captions"), self.caption_menu(&s)),
            _ => (self.ui.global::<Player>().get_title().into(), self.more_menu(&s)),
        };
        // Above the button: the player's buttons are at the bottom.
        self.menu_at(x, y, &title, m);
    }
    fn quality_menu(self: &Rc<Self>) -> Vec<Line> {
        let n = self.play.now.borrow();
        let Some(n) = n.as_ref() else { return Vec::new() };
        if n.file.is_some() {
            let text = self.ui.global::<Player>().get_quality().to_string();
            return vec![line(text, Default::default(), |_| {}).on(true)];
        }
        let mut heights: Vec<i32> = n
            .options
            .iter()
            .filter(|o| o.kind == FormatKind::Video && !o.extract_audio && o.height > 0)
            .map(|o| o.height)
            .collect();
        heights.sort_unstable_by(|a, b| b.cmp(a));
        heights.dedup();
        let hint = |h: i32| match h {
            2160.. => "4K",
            1440 => "2K",
            1080 => "Full HD",
            720 => "HD",
            _ => "",
        };
        let now = n.shown_height;
        heights
            .into_iter()
            .map(|h| line(format!("{h}p"), Default::default(), move |a| a.pick_height(h)).on(h == now).hint(hint(h)))
            .collect()
    }
    fn caption_menu(self: &Rc<Self>, s: &qt_player::State) -> Vec<Line> {
        let on = self.ui.global::<Player>().get_captions();
        let mut m = vec![
            line(t!("Off"), Default::default(), |a| {
                a.play.with(|m| m.caption_track(None));
                a.ui.global::<Player>().set_captions(false);
                a.ui.global::<Player>().set_caption("".into());
            })
            .on(!on),
        ];
        for t in s.tracks_of(TrackKind::Caption) {
            let id = t.id;
            let name = [t.title.as_str(), t.language.as_str()]
                .into_iter()
                .find(|n| !n.is_empty())
                .map_or_else(|| t!("Captions {}", id), language_name);
            m.push(
                line(name, Default::default(), move |a| {
                    a.play.with(|m| m.caption_track(Some(id)));
                    a.ui.global::<Player>().set_captions(true);
                })
                .on(on && t.selected),
            );
        }
        let subs = self
            .play
            .now
            .borrow()
            .as_ref()
            .and_then(|n| n.details.clone())
            .map(|d| d.subtitles.clone())
            .unwrap_or_default();
        for c in subs {
            if s.tracks_of(TrackKind::Caption).any(|t| t.title == c.label) {
                continue;
            }
            let auto = if c.auto_generated { t!("automatic") } else { String::new() };
            m.push(
                line(c.label.clone(), Default::default(), move |a| a.add_caption(&c.url, &c.label, &c.language))
                    .hint(&auto),
            );
        }
        m.push(
            line(t!("Open a caption file…"), icon!(self, folder), |a| {
                let work = crate::system::choose_files(
                    t!("Open captions"),
                    t!("Captions"),
                    ["srt", "vtt", "ass", "ssa"].map(String::from).into(),
                );
                a.task(work, |a, l| {
                    if let Some(f) = l.first() {
                        a.add_caption(&f.to_string_lossy(), &f.file_name().unwrap_or_default().to_string_lossy(), "");
                    }
                });
            })
            .apart(),
        );
        m.push(line(t!("Caption style"), icon!(self, tune), |a| a.open_settings("Captions")));
        m
    }

    fn more_menu(self: &Rc<Self>, s: &qt_player::State) -> Vec<Line> {
        let sound = self.play.is_song();
        let file = self.play.file();
        let mut m = Vec::new();
        if !sound {
            m.push(line(t!("Captions"), icon!(self, closed_caption), |a| {
                a.sub_menu(t!("Captions"), a.caption_menu(&a.play.with(|m| m.state()).unwrap_or_default()))
            }));
            if file.is_none() {
                m.push(line(t!("Quality"), icon!(self, hd), |a| a.sub_menu(t!("Quality"), a.quality_menu())));
            }
        }
        let now = speed_text(self.play.speed.get());
        m.push(
            line(t!("Speed"), icon!(self, speed), |a| {
                let l = SPEEDS
                    .iter()
                    .map(|v| {
                        line(speed_text(*v), Default::default(), move |a| a.set_speed(*v))
                            .on((a.play.speed.get() - v).abs() < 0.01)
                    })
                    .collect();
                a.sub_menu(t!("Speed"), l);
            })
            .hint(&now),
        );
        let languages =
            self.play.now.borrow().as_ref().and_then(|n| n.details.clone()).map_or(0, |d| d.audio_languages.len());
        if languages > 1 || s.tracks_of(TrackKind::Audio).count() > 1 {
            m.push(line(t!("Sound language"), icon!(self, language), |a| a.sound_menu()));
        }
        m.push(line(t!("Equalizer"), icon!(self, equalizer), |a| a.equalizer_menu()));
        let sleep = match self.play.sleep.get() {
            Sleep::Off => String::new(),
            Sleep::At(t) => t!("{} min", t.saturating_duration_since(Instant::now()).as_secs().div_ceil(60)),
            Sleep::EndOfVideo => t!("at the end"),
        };
        m.push(line(t!("Sleep timer"), icon!(self, timer), |a| a.sleep_menu()).hint(&sleep));
        if !sound {
            m.push(line(t!("Picture"), icon!(self, crop_square), |a| a.picture_menu()));
            m.push(line(
                if s.has_video() { t!("Listen only") } else { t!("Show the picture") },
                icon!(self, headphones),
                |a| a.player_run("listen"),
            ));
        }
        if let Some(f) = file {
            m.push(line(t!("When a video ends"), icon!(self, repeat), |a| a.end_menu()).apart());
            if !sound {
                m.push(line(t!("Save the sound as a file"), icon!(self, audio_file), |a| a.run("extract", "")));
            }
            m.push(line(t!("Open with another player"), icon!(self, open_in_new), {
                let f = f.clone();
                move |_| {
                    crate::system::open_path(&f);
                }
            }));
            m.push(line(t!("Show in folder"), icon!(self, folder), move |a| a.show_file(&f.to_string_lossy())));
            m.push(line(t!("Details"), icon!(self, info), |a| a.file_details()));
        } else if let Some(i) = self.play.item() {
            let (i1, i2, i3) = (i.clone(), i.clone(), i.clone());
            m.push(line(t!("Download"), icon!(self, download), move |a| a.open_sheet_for(&i1)).hint("Ctrl+D").apart());
            m.push(line(t!("Save to playlist"), icon!(self, playlist_add), move |a| {
                a.save_to_playlist(vec![i2.clone()], sound)
            }));
            m.push(line(t!("Copy link"), icon!(self, content_copy), move |a| a.share(&i3.url)));
            if !sound {
                let on = self.settings.get().sponsor_block;
                m.push(line(
                    t!("Skip sponsors"),
                    if on { icon!(self, check_box) } else { icon!(self, check_box_blank) },
                    move |a| a.set(|s| s.sponsor_block = !on),
                ));
            }
        }
        m
    }
    fn sub_menu(&self, title: String, l: Vec<Line>) {
        self.menu(&title, l);
    }
    fn sound_menu(self: &Rc<Self>) {
        let (d, now) = {
            let n = self.play.now.borrow();
            let Some(n) = n.as_ref() else { return };
            (n.details.clone(), n.language.clone())
        };
        let own = d.map(|d| d.audio_languages.clone()).unwrap_or_default();
        let l = if own.len() > 1 {
            own.into_iter()
                .map(|x| {
                    let on = now.as_deref() == Some(&x.id) || now.is_none() && x.original;
                    line(x.label, Default::default(), move |a| {
                        if let Some(n) = a.play.now.borrow_mut().as_mut() {
                            n.language = Some(x.id.clone());
                        }
                        let s = a.play.with(|m| m.state()).unwrap_or_default();
                        a.open_stream(Some((s.position_ms, s.paused)));
                    })
                    .on(on)
                })
                .collect()
        } else {
            let s = self.play.with(|m| m.state()).unwrap_or_default();
            s.tracks_of(TrackKind::Audio)
                .map(|t| {
                    let id = t.id;
                    let name = [t.title.as_str(), t.language.as_str()]
                        .into_iter()
                        .find(|n| !n.is_empty())
                        .map_or_else(|| t!("Track {}", id), language_name);
                    line(name, Default::default(), move |a| {
                        a.play.with(|m| m.audio_track(id));
                    })
                    .on(t.selected)
                })
                .collect()
        };
        self.sub_menu(t!("Sound language"), l);
    }
    pub fn set_equalizer(&self, g: [f32; 10]) {
        self.play.with(|m| m.equalizer(&g));
        self.set(|s| s.equalizer = if g.iter().all(|x| *x == 0.0) { Vec::new() } else { g.to_vec() });
    }
    fn equalizer_menu(self: &Rc<Self>) {
        let now: [f32; 10] = self.settings.get().equalizer.try_into().unwrap_or_default();
        let mut l: Vec<Line> = PRESETS
            .iter()
            .map(|(n, g)| line(tr(n), Default::default(), move |a| a.set_equalizer(*g)).on(now == *g))
            .collect();
        l.push(line(t!("Set it yourself…"), icon!(self, tune), |a| a.open_settings("Equalizer")).apart());
        self.sub_menu(t!("Equalizer"), l);
    }
    fn sleep_menu(self: &Rc<Self>) {
        let now = self.play.sleep.get();
        let mut l = vec![line(t!("Off"), Default::default(), |a| a.play.sleep.set(Sleep::Off)).on(now == Sleep::Off)];
        for m in [15u64, 30, 45, 60] {
            l.push(line(t!("{} minutes", m), Default::default(), move |a| a.sleep_in(m)));
        }
        l.push(
            line(t!("At the end of this one"), Default::default(), |a| a.play.sleep.set(Sleep::EndOfVideo))
                .on(now == Sleep::EndOfVideo),
        );
        l.push(line(t!("Another time…"), icon!(self, edit), |a| {
            let mut q = Question::new(t!("Sleep timer"), t!("Pause after how many minutes?"), t!("Start"));
            q.field = Some((t!("Minutes"), "90".into()));
            a.ask(q, |a, r| match r.value.parse::<u64>() {
                Ok(n) if (1..=1440).contains(&n) => {
                    a.sleep_in(n);
                    Ok(())
                }
                _ => Err(t!("A number from 1 to 1440.")),
            });
        }));
        self.sub_menu(t!("Sleep timer"), l);
    }
    fn sleep_in(&self, minutes: u64) {
        self.play.sleep.set(Sleep::At(Instant::now() + Duration::from_secs(minutes * 60)));
        self.toast(t!("Pauses in {} minutes", minutes));
    }
    fn picture_menu(self: &Rc<Self>) {
        let (fit, z, r) = (self.play.fit.get(), self.play.zoom.get().0, self.play.turned.get());
        let set = |f: Fit| {
            move |a: &Rc<App>| {
                a.play.fit.set(f);
                a.play.with(|m| m.fit(f));
                a.play.with(|m| m.redraw());
            }
        };
        let zoom = |z: f32| {
            move |a: &Rc<App>| {
                // mpv doesn't zoom a stretched picture.
                if z != 1.0 && a.play.fit.get() == Fit::Stretch {
                    a.play.fit.set(Fit::Whole);
                    a.play.with(|m| m.fit(Fit::Whole));
                }
                a.play.zoom.set((z, 0.0, 0.0));
                a.play.with(|m| m.zoom(z, 0.0, 0.0));
                a.play.with(|m| m.redraw());
            }
        };
        let mut l = vec![
            line(t!("Whole picture"), icon!(self, fit_screen), set(Fit::Whole)).on(fit == Fit::Whole),
            line(t!("Fill, cut the edges"), icon!(self, crop_square), set(Fit::Crop)).on(fit == Fit::Crop),
            line(t!("Stretch"), icon!(self, crop_square), set(Fit::Stretch)).on(fit == Fit::Stretch),
        ];
        for (i, v) in [1.0f32, 1.5, 2.0, 3.0].into_iter().enumerate() {
            let x = line(
                if v == 1.0 { t!("No zoom") } else { t!("Zoom {} (drag to move)", speed_text(v)) },
                icon!(self, search),
                zoom(v),
            )
            .on(z == v);
            l.push(if i == 0 { x.apart() } else { x });
        }
        l.push(
            line(t!("Turn right"), icon!(self, screen_rotation), move |a| {
                a.play.turned.set((r + 90) % 360);
                a.play.with(|m| m.rotate(r + 90));
            })
            .apart(),
        );
        self.sub_menu(t!("Picture"), l);
    }
    fn end_menu(self: &Rc<Self>) {
        let now = self.settings.get().video_end_mode;
        let l = VideoEndMode::ALL
            .iter()
            .map(|m| line(tr(m.label()), Default::default(), move |a| a.set(|s| s.video_end_mode = *m)).on(*m == now))
            .collect();
        self.sub_menu(t!("When a video ends"), l);
    }

    // A picture of the pointed moment.

    fn point_at(self: &Rc<Self>, x: f32) {
        let p = self.ui.global::<Player>();
        let long = self.play.with(|m| m.state().duration_ms).unwrap_or(0);
        if long <= 0 {
            return;
        }
        let ms = (f64::from(x) * long as f64) as i64;
        p.set_preview_time(format::duration(ms / 1000).into());
        let c = self
            .play
            .now
            .borrow()
            .as_ref()
            .and_then(|n| n.chapters.iter().rev().find(|c| c.start_ms <= ms).map(|c| c.title.clone()))
            .unwrap_or_default();
        p.set_preview_chapter(c.into());
        // One picture for every hundredth of the video, at least two seconds apart.
        let step = (long / 100).max(2000);
        let slot = ms / step;
        if let Some((_, i)) = self
            .play
            .frames
            .borrow()
            .iter()
            .min_by_key(|(s, _)| (s - slot).abs())
            .filter(|(s, _)| (s - slot).abs() <= 1)
        {
            p.set_preview(i.clone());
            if self.play.frames.borrow().iter().any(|(s, _)| *s == slot) {
                return;
            }
        }
        let me = Rc::downgrade(self);
        self.play.hover.start(slint::TimerMode::SingleShot, Duration::from_millis(70), move || {
            if let Some(a) = me.upgrade() {
                a.fetch_frame(slot, step);
            }
        });
    }
    fn fetch_frame(self: &Rc<Self>, slot: i64, step: i64) {
        let Some(src) = self.play.now.borrow().as_ref().and_then(|n| n.frames.clone()) else { return };
        if self.play.frame_busy.replace(true) {
            return;
        }
        let turn = self.play.turn.get();
        self.task(frame_at(src, slot * step), move |a, b| {
            a.play.frame_busy.set(false);
            if a.play.turn.get() != turn {
                return;
            }
            if let Some(i) = b.and_then(|b| a.image(&b)) {
                a.play.frames.borrow_mut().push((slot, i.clone()));
                a.ui.global::<Player>().set_preview(i);
            }
        });
    }

    // Media keys and the desktop's own player panel.

    fn start_media_keys(self: &Rc<Self>) {
        use souvlaki::{MediaControlEvent as E, MediaControls, PlatformConfig, SeekDirection};
        if std::env::var_os("QT_NO_MEDIA_KEYS").is_some() {
            return;
        }
        let config = PlatformConfig {
            dbus_name: "quicktube_desktop",
            display_name: "QuickTube Desktop",
            hwnd: self.window_handle(),
        };
        let Ok(mut c) = MediaControls::new(config) else { return };
        let ok = c.attach(|e| {
            app::on_ui(move |a| match e {
                E::Play => {
                    a.play.with(|m| m.pause(false));
                }
                E::Pause => {
                    a.play.with(|m| m.pause(true));
                }
                E::Toggle => a.player_run("toggle"),
                E::Next => a.player_run("next"),
                E::Previous => a.player_run("previous"),
                E::Stop | E::Quit => a.player_run("stop"),
                E::Seek(d) => a.player_run(if d == SeekDirection::Forward { "forward" } else { "back" }),
                E::SeekBy(d, t) => {
                    let ms = t.as_millis() as i64;
                    a.seek_to(a.play.position() + if d == SeekDirection::Forward { ms } else { -ms }, true);
                }
                E::SetPosition(p) => a.seek_to(p.0.as_millis() as i64, true),
                E::SetVolume(v) => a.set_volume((v * 100.0) as i32),
                E::Raise => {
                    use slint::winit_030::WinitWindowAccessor;
                    a.ui.window().with_winit_window(|w| w.focus_window());
                }
                E::OpenUri(u) => a.submit(&u),
                _ => {}
            });
        });
        if ok.is_ok() {
            *self.play.media.borrow_mut() = Some(c);
        }
    }
    /// The window's connection to a Linux desktop.
    #[cfg(target_os = "linux")]
    fn display(&self) -> qt_player::Display {
        use slint::winit_030::{
            WinitWindowAccessor,
            winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle},
        };
        let of = self.ui.window().with_winit_window(|w| match w.display_handle().map(|h| h.as_raw()) {
            Ok(RawDisplayHandle::Wayland(h)) => qt_player::Display::Wayland(h.display.as_ptr()),
            Ok(RawDisplayHandle::Xlib(h)) => {
                qt_player::Display::X11(h.display.map_or(std::ptr::null_mut(), |p| p.as_ptr()))
            }
            _ => qt_player::Display::Other,
        });
        of.unwrap_or(qt_player::Display::Other)
    }
    #[cfg(not(target_os = "linux"))]
    fn display(&self) -> qt_player::Display {
        qt_player::Display::Other
    }
    #[cfg(windows)]
    fn window_handle(&self) -> Option<*mut std::ffi::c_void> {
        use slint::winit_030::{
            WinitWindowAccessor,
            winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
        };
        self.ui
            .window()
            .with_winit_window(|w| match w.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(h)) => Some(h.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            })
            .flatten()
    }
    #[cfg(not(windows))]
    fn window_handle(&self) -> Option<*mut std::ffi::c_void> {
        None
    }
    fn tell_desktop(&self, s: &qt_player::State) {
        use souvlaki::{MediaMetadata, MediaPlayback, MediaPosition};
        let mut media = self.play.media.borrow_mut();
        let Some(c) = media.as_mut() else { return };
        let Some(i) = self.play.item() else { return };
        let mut told = self.play.told.borrow_mut();
        let name = format!("{}|{}|{}", i.url, i.title, s.duration_ms / 1000);
        if told.0 != name {
            let cover = i.thumbnail.filter(|t| urls::is_web_link(t));
            let _ = c.set_metadata(MediaMetadata {
                title: Some(&i.title),
                artist: Some(&i.uploader),
                album: None,
                cover_url: cover.as_deref(),
                duration: (s.duration_ms > 0).then(|| Duration::from_millis(s.duration_ms as u64)),
            });
            told.0 = name;
            told.2 = -1;
        }
        // The place only when it isn't where the desktop would expect it.
        if told.1 != !s.paused || told.2 < 0 || (s.position_ms - told.2).abs() > 2500 {
            let progress = Some(MediaPosition(Duration::from_millis(s.position_ms.max(0) as u64)));
            let _ = c.set_playback(if s.paused {
                MediaPlayback::Paused { progress }
            } else {
                MediaPlayback::Playing { progress }
            });
        }
        (told.1, told.2) = (!s.paused, s.position_ms);
    }

    pub fn show_song(self: &Rc<Self>) {
        let g = self.ui.global::<Song>();
        let at = self.play.queue.borrow().at;
        g.set_index(at as i32);
        self.show_bar();
    }
}

/// "en" → "English"; names stay.
fn language_name(s: &str) -> String {
    let known = [
        ("en", "English"),
        ("eng", "English"),
        ("bn", "বাংলা"),
        ("ben", "বাংলা"),
        ("hi", "हिन्दी"),
        ("hin", "हिन्दी"),
        ("es", "Español"),
        ("spa", "Español"),
        ("fr", "Français"),
        ("fre", "Français"),
        ("fra", "Français"),
        ("de", "Deutsch"),
        ("ger", "Deutsch"),
        ("deu", "Deutsch"),
        ("ar", "العربية"),
        ("ara", "العربية"),
        ("pt", "Português"),
        ("por", "Português"),
        ("ru", "Русский"),
        ("rus", "Русский"),
        ("ja", "日本語"),
        ("jpn", "日本語"),
        ("ko", "한국어"),
        ("kor", "한국어"),
        ("zh", "中文"),
        ("chi", "中文"),
        ("zho", "中文"),
        ("it", "Italiano"),
        ("ita", "Italiano"),
        ("ur", "اردو"),
        ("urd", "اردو"),
        ("tr", "Türkçe"),
        ("tur", "Türkçe"),
        ("id", "Indonesia"),
        ("ind", "Indonesia"),
    ];
    let base = s.split('-').next().unwrap_or(s).to_lowercase();
    known.iter().find(|k| k.0 == base && s.len() <= 7).map_or_else(|| s.to_string(), |k| k.1.to_string())
}

fn file_item(f: &Path, known: Option<&qt_model::DownloadTask>) -> MediaItem {
    let stem = f.file_stem().unwrap_or_default().to_string_lossy().replace(qt_common::branding::FILE_SUFFIX, "");
    let path = f.to_string_lossy().into_owned();
    MediaItem {
        title: known.map_or(stem, |d| d.title.clone()),
        thumbnail: known
            .and_then(|d| d.thumbnail.clone())
            .filter(|t| urls::is_web_link(t))
            .or_else(|| Some(format!("file:{path}"))),
        duration_sec: known.map_or(-1, |d| d.duration_sec),
        url: path,
        ..Default::default()
    }
}

/// One small picture at that moment, as JPEG.
async fn frame_at(src: String, ms: i64) -> Option<Vec<u8>> {
    let program = qt_download::ffmpeg::program().ok()?;
    let mut c = tokio::process::Command::new(program);
    c.args([
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-ss",
        &format!("{:.2}", ms as f64 / 1000.0),
        "-i",
        &src,
    ]);
    c.args(["-map", "0:v:0", "-an", "-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "5", "-f", "mjpeg", "pipe:1"]);
    c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let out = tokio::time::timeout(Duration::from_secs(12), c.output()).await.ok()?.ok()?;
    (out.stdout.len() > 200).then_some(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn o(height: i32, codec: &str, url: &str) -> DownloadOption {
        DownloadOption { height, codec: codec.into(), url: url.into(), ..Default::default() }
    }
    #[test]
    fn chooses_the_quality() {
        assert_eq!(choose(&[o(1440, "VP9", "a"), o(720, "H.264", "b")], 1080).unwrap().url, "b");
        let l = [o(2160, "VP9", "a"), o(1080, "AV1", "b"), o(1080, "H.264", "c"), o(720, "H.264", "d")];
        assert_eq!(choose(&l, 1080).unwrap().url, "c");
        assert_eq!(choose(&l, 4320).unwrap().url, "a");
        assert_eq!(choose(&l, 144).unwrap().url, "d");
        assert!(choose(&[], 1080).is_none());
    }
    #[test]
    fn finds_the_same_stream_again() {
        let d = VideoDetails {
            options: vec![DownloadOption {
                audio_url: Some("https://g/v?itag=140&clen=9&s=2".into()),
                ..o(720, "", "https://g/v?itag=136&clen=5&s=2")
            }],
            ..Default::default()
        };
        assert_eq!(
            same_stream(&d, "https://g/v?s=1&itag=140&clen=9").as_deref(),
            Some("https://g/v?itag=140&clen=9&s=2")
        );
        assert_eq!(same_stream(&d, "https://g/v?itag=136&clen=6"), None);
        assert_eq!(same_stream(&d, "https://g/v?itag=22"), None);
    }
    #[test]
    fn words() {
        assert_eq!(
            (speed_text(1.0).as_str(), speed_text(1.25).as_str(), speed_text(0.5).as_str()),
            ("1×", "1.25×", "0.5×")
        );
        assert_eq!((language_name("en-US").as_str(), language_name("Commentary").as_str()), ("English", "Commentary"));
    }
}
