use crate::ffi::{self, Handle, Lib, event, format};
use crate::state::{State, Swap, chapters, tracks};
use crate::{BANDS, Error, Fit, Media, Result};
use std::ffi::{CStr, CString, c_char};
use std::sync::{Arc, Mutex, MutexGuard};

pub(crate) struct Core {
    pub lib: &'static Lib,
    pub handle: Handle,
}
// SAFETY: mpv's client functions may be called from any thread at the same time (mpv/client.h, "Threading").
unsafe impl Send for Core {}
// SAFETY: as above.
unsafe impl Sync for Core {}

impl Core {
    fn command<S: AsRef<str>>(&self, args: &[S]) {
        self.numbered(0, args);
    }
    /// mpv answers with the number once the command has run.
    fn numbered<S: AsRef<str>>(&self, number: u64, args: &[S]) {
        let own: Vec<CString> = args.iter().map(|a| c(a.as_ref())).collect();
        let mut l: Vec<*const c_char> = own.iter().map(|a| a.as_ptr()).collect();
        l.push(std::ptr::null());
        // SAFETY: a null-ended list of C strings that outlive the call; mpv copies them.
        let e = unsafe { (self.lib.command_async)(self.handle, number, l.as_ptr()) };
        if e < 0 {
            log::warn!("player: {} refused: {}", args[0].as_ref(), error(self.lib, e));
        }
    }
    fn text(&self, name: &str) -> Option<String> {
        // SAFETY: a live handle and a C string; the answer is ours until freed.
        unsafe {
            let p = (self.lib.get_property_string)(self.handle, c(name).as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.lib.free)(p.cast());
            Some(s)
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // SAFETY: the last user of the handle; the event thread and the renderer each hold their own Arc.
        unsafe { (self.lib.terminate_destroy)(self.handle) }
    }
}

/// The player. Cheap to clone; every call returns at once.
#[derive(Clone)]
pub struct Mpv {
    pub(crate) core: Arc<Core>,
    state: Arc<Mutex<State>>,
    /// Commands for captions that wait until the file is open: mpv takes none before.
    captions: Arc<Mutex<Vec<[String; 5]>>>,
}

/// "2.5" when the library is there and loads.
pub fn library_version() -> Result<String> {
    let l = ffi::lib()?;
    // SAFETY: takes nothing and only returns a number.
    let v = unsafe { (l.client_api_version)() };
    Ok(format!("{}.{}", v >> 16, v & 0xffff))
}

fn c(s: &str) -> CString {
    // A zero byte can't be in an address or a path; anything after one is dropped.
    CString::new(s.split('\0').next().unwrap_or_default()).unwrap_or_default()
}

/// mpv's own quoting: the length first, so nothing in the text means anything.
fn quoted(s: &str) -> String {
    format!("%{}%{s}", s.len())
}

const WATCHED: [(&str, i32); 17] = [
    ("time-pos", format::DOUBLE),
    ("duration", format::DOUBLE),
    ("demuxer-cache-time", format::DOUBLE),
    ("pause", format::FLAG),
    ("paused-for-cache", format::FLAG),
    ("seeking", format::FLAG),
    ("eof-reached", format::FLAG),
    ("seekable", format::FLAG),
    ("dwidth", format::DOUBLE),
    ("dheight", format::DOUBLE),
    ("track-list", format::STRING),
    ("chapter-list", format::STRING),
    ("sub-text", format::STRING),
    ("idle-active", format::FLAG),
    ("frame-drop-count", format::DOUBLE),
    ("decoder-frame-drop-count", format::DOUBLE),
    ("container-fps", format::DOUBLE),
];
/// Marks the answers about a changed picture.
const SWAP: u64 = 1 << 62;
/// Belongs to the player, not to what it plays.
const LASTING: [&str; 2] = ["pause", "idle-active"];

impl Mpv {
    /// `changed` runs on the player's own thread, after every change worth showing.
    pub fn start(options: &[(&str, &str)], changed: impl Fn() + Send + 'static) -> Result<Self> {
        let lib = ffi::lib()?;
        // mpv reads numbers with a dot, whatever the user's country.
        #[cfg(unix)]
        {
            unsafe extern "C" {
                fn setlocale(category: std::ffi::c_int, locale: *const c_char) -> *mut c_char;
            }
            const LC_NUMERIC: std::ffi::c_int = if cfg!(target_os = "macos") { 4 } else { 1 };
            // SAFETY: a constant string; called before the player exists, and nothing here formats numbers with C.
            unsafe { setlocale(LC_NUMERIC, c"C".as_ptr()) };
        }
        // SAFETY: returns a new handle or null, which is checked.
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err(Error::Start("no memory".into()));
        }
        let core = Arc::new(Core { lib, handle });
        let fixed = [
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("terminal", "no"),
            ("vo", "libmpv"),
            ("hwdec", "auto-safe"),
            ("idle", "yes"),
            // The last picture stays, and "eof-reached" says it ended.
            ("keep-open", "yes"),
            ("audio-client-name", "QuickTube"),
            ("volume-max", "150"),
            ("network-timeout", "30"),
            ("cache", "auto"),
            ("cache-secs", "60"),
            ("demuxer-max-bytes", "64MiB"),
            ("demuxer-max-back-bytes", "24MiB"),
            ("demuxer-readahead-secs", "4"),
            // After a stall, enough to go on with; one second at a time looks like a broken film.
            ("cache-pause-wait", "3"),
            // What costs a weak graphics chip most and shows least.
            ("scale", "bicubic_fast"),
            ("cscale", "bilinear"),
            ("dscale", "bilinear"),
            ("dither-depth", "no"),
            ("correct-downscaling", "no"),
            ("linear-downscaling", "no"),
            ("sigmoid-upscaling", "no"),
            ("hdr-compute-peak", "no"),
            // The app draws text captions itself.
            ("sub-auto", "no"),
            ("sub-visibility", "no"),
            ("audio-file-auto", "no"),
            ("audio-display", "no"),
            // A computer without a working sound card still shows the picture.
            ("audio-fallback-to-null", "yes"),
            ("force-seekable", "no"),
            ("tls-verify", "yes"),
        ];
        for (k, v) in fixed.iter().chain(options) {
            // SAFETY: a live handle and two C strings that outlive the call.
            unsafe { (lib.set_option_string)(handle, c(k).as_ptr(), c(v).as_ptr()) };
        }
        #[cfg(debug_assertions)]
        if let Ok(f) = std::env::var("QT_MPV_LOG") {
            // SAFETY: as above.
            unsafe {
                (lib.set_option_string)(handle, c"log-file".as_ptr(), c(&f).as_ptr());
                (lib.set_option_string)(handle, c"msg-level".as_ptr(), c"all=trace".as_ptr());
            }
        }
        // SAFETY: a live handle, not initialized before.
        let e = unsafe { (lib.initialize)(handle) };
        if e < 0 {
            return Err(Error::Start(error(lib, e)));
        }
        for (i, (name, f)) in WATCHED.iter().enumerate() {
            // SAFETY: as above; mpv copies the name.
            unsafe { (lib.observe_property)(handle, i as u64 + 1, c(name).as_ptr(), *f) };
        }
        let me = Self { core, state: Arc::default(), captions: Arc::default() };
        let listener = me.clone();
        std::thread::Builder::new()
            .name("player".into())
            .spawn(move || listener.listen(changed))
            .map_err(|e| Error::Start(e.to_string()))?;
        Ok(me)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn state(&self) -> State {
        self.lock().clone()
    }

    pub(crate) fn command(&self, args: &[&str]) {
        self.core.command(args);
    }
    pub(crate) fn set(&self, name: &str, value: &str) {
        self.command(&["set", name, value]);
    }
    /// A property as text, for details and tests.
    pub fn get(&self, name: &str) -> Option<String> {
        self.core.text(name)
    }

    pub fn load(&self, m: &Media) {
        let load = {
            let mut s = self.lock();
            let load = s.load + 1;
            *s = State {
                active: true,
                buffering: true,
                position_ms: m.start_ms,
                paused: m.paused,
                load,
                ..Default::default()
            };
            load
        };
        let mut o = vec![
            format!("start={:.3}", m.start_ms as f64 / 1000.0),
            format!("vid={}", if m.sound_only { "no" } else { "auto" }),
        ];
        if m.rough {
            o.push("hr-seek=no".into());
        }
        o.extend(m.audio.iter().map(|a| format!("audio-file={}", quoted(a))));
        let ua = m.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent"));
        o.extend(ua.map(|(_, v)| format!("user-agent={}", quoted(v))));
        for (k, v) in m.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("user-agent")) {
            o.push(format!("http-header-fields-append={}", quoted(&format!("{k}: {v}"))));
        }
        *self.captions.lock().unwrap_or_else(|e| e.into_inner()) = m
            .captions
            .iter()
            .enumerate()
            .map(|(n, (url, title, lang))| {
                let how = if m.caption == Some(n) { "select" } else { "auto" };
                ["sub-add", url, how, title, lang].map(String::from)
            })
            .collect();
        self.set("pause", if m.paused { "yes" } else { "no" });
        // mpv 0.38 put a place in the playlist before the options.
        // SAFETY: takes nothing and only returns a number.
        let new = unsafe { (self.core.lib.client_api_version)() } >= (2 << 16 | 3);
        let o = o.join(",");
        // A path that looks like an option or a protocol of mpv is still a path.
        let url = if m.url.contains("://") || m.url.starts_with('/') { m.url.clone() } else { format!("./{}", m.url) };
        let url = if cfg!(windows) && !m.url.contains("://") { m.url.clone() } else { url };
        if new {
            self.core.numbered(load, &["loadfile", &url, "replace", "-1", &o]);
        } else {
            self.core.numbered(load, &["loadfile", &url, "replace", &o]);
        }
    }
    /// Changes the picture to another stream of the same video while the sound plays on. `State::swap` tells how it went.
    pub fn swap_picture(&self, url: &str) {
        let load = {
            let mut s = self.lock();
            s.swap = Swap::Going;
            s.load
        };
        // The new picture begins up to a second beside the sound: it meets it at once, not over five seconds.
        self.set("mc", "0.1");
        self.core.numbered(load | SWAP, &["video-add", url, "auto"]);
    }
    /// Closes the pictures of earlier changes.
    pub fn drop_old_pictures(&self) {
        self.set("mc", "-1");
        for t in self.state().tracks_of(crate::TrackKind::Video).filter(|t| t.external && !t.selected) {
            self.command(&["video-remove", &t.id.to_string()]);
        }
    }
    pub fn stop(&self) {
        {
            let mut s = self.lock();
            *s = State { load: s.load + 1, ..Default::default() };
        }
        self.command(&["stop"]);
    }
    pub fn pause(&self, on: bool) {
        self.set("pause", if on { "yes" } else { "no" });
    }
    /// Play or pause; from the start when it had ended.
    pub fn toggle(&self) {
        let s = self.state();
        if s.ended {
            self.seek(0, true);
            self.pause(false);
        } else {
            self.pause(!s.paused);
        }
    }
    /// `exact`: that very moment, else the key frame before it (at once).
    pub fn seek(&self, ms: i64, exact: bool) {
        let ms = {
            let mut s = self.lock();
            let ms = if s.duration_ms > 0 { ms.clamp(0, s.duration_ms) } else { ms.max(0) };
            s.position_ms = ms;
            s.ended = false;
            ms
        };
        self.command(&[
            "seek",
            &format!("{:.3}", ms as f64 / 1000.0),
            if exact { "absolute+exact" } else { "absolute+keyframes" },
        ]);
    }
    pub fn seek_by(&self, ms: i64) {
        self.seek(self.state().position_ms + ms, true);
    }
    /// 0 to 150 %.
    pub fn volume(&self, v: u32) {
        self.set("volume", &v.min(150).to_string());
    }
    pub fn mute(&self, on: bool) {
        self.set("mute", if on { "yes" } else { "no" });
    }
    pub fn speed(&self, s: f32) {
        self.set("speed", &format!("{:.2}", s.clamp(0.25, 4.0)));
    }
    pub fn repeat(&self, on: bool) {
        self.set("loop-file", if on { "inf" } else { "no" });
    }
    pub fn audio_track(&self, id: i64) {
        self.set("aid", &id.to_string());
    }
    /// None = no captions. Drawn ones (ASS, pictures) are shown by mpv, plain text by the app.
    pub fn caption_track(&self, id: Option<i64>) {
        let s = self.state();
        let codec = id
            .and_then(|i| s.tracks_of(crate::TrackKind::Caption).find(|t| t.id == i))
            .map(|t| t.codec.clone())
            .unwrap_or_default();
        self.set("sub-visibility", if drawn(&codec) { "yes" } else { "no" });
        self.set("sid", &id.map_or("no".into(), |i| i.to_string()));
    }
    pub fn add_caption(&self, url: &str, title: &str, lang: &str) {
        self.command(&["sub-add", url, "select", title, lang]);
    }
    pub fn fit(&self, f: Fit) {
        self.set("keepaspect", if f == Fit::Stretch { "no" } else { "yes" });
        self.set("panscan", if f == Fit::Crop { "1" } else { "0" });
    }
    /// Shows the same moment again: mpv takes a new zoom or shape in only with the next picture, which never comes while
    /// it is paused.
    pub fn redraw(&self) {
        if self.state().paused {
            self.core.command(&["seek", "0", "relative+exact"]);
        }
    }
    /// 1.0 = as it fits; the shift is in parts of the picture.
    pub fn zoom(&self, scale: f32, x: f32, y: f32) {
        self.set("video-zoom", &format!("{:.3}", scale.clamp(0.25, 8.0).log2()));
        self.set("video-pan-x", &format!("{x:.4}"));
        self.set("video-pan-y", &format!("{y:.4}"));
    }
    pub fn rotate(&self, degrees: i32) {
        self.set("video-rotate", &degrees.rem_euclid(360).to_string());
    }
    pub fn sound_only(&self, on: bool) {
        self.set("vid", if on { "no" } else { "auto" });
    }
    /// Shows the first picture track again when the file lost it for want of a surface.
    pub fn picture_back(&self) {
        let s = self.state();
        if s.active && s.loaded && !s.tracks_of(crate::TrackKind::Video).any(|t| t.selected) {
            // The newest one, when the quality was changed.
            let id = s.tracks_of(crate::TrackKind::Video).filter(|t| t.external).last().map_or(1, |t| t.id);
            self.set("vid", &id.to_string());
        }
    }
    /// For computers that can't keep up: 0 = everything, 1 = without the filter for block edges between key pictures,
    /// 2 = without it at all and only every second picture where the format allows it. Counts from the next `load`.
    pub fn ease(&self, level: u8) {
        self.set("vd-lavc-skiploopfilter", ["default", "nonref", "all"][level.min(2) as usize]);
        self.set("vd-lavc-skipframe", if level > 1 { "nonref" } else { "default" });
        self.ease_now(level);
    }
    /// The part of it that can change while playing. The decoder's own settings would make it start again.
    pub fn ease_now(&self, level: u8) {
        self.set("framedrop", if level > 0 { "decoder+vo" } else { "vo" });
        self.set("scale", if level > 0 { "bilinear" } else { "bicubic_fast" });
    }
    /// Loudness per band in dB; all zero turns it off.
    pub fn equalizer(&self, gains: &[f32; 10]) {
        let chain: Vec<String> = BANDS
            .iter()
            .zip(gains)
            .filter(|(_, g)| g.abs() > 0.05)
            .map(|(f, g)| format!("equalizer=f={f}:t=o:w=1:g={:.1}", g.clamp(-12.0, 12.0)))
            .collect();
        let v = if chain.is_empty() { String::new() } else { format!("@eq:lavfi=[{}]", chain.join(",")) };
        self.set("af", &v);
    }

    fn listen(self, changed: impl Fn()) {
        let core = self.core.clone();
        // Until something else holds the player, this thread alone doesn't keep it alive.
        let state = Arc::downgrade(&self.state);
        let captions = self.captions.clone();
        drop(self);
        loop {
            // SAFETY: only this thread waits for events; the event stays valid until the next call.
            let e = unsafe { &*(core.lib.wait_event)(core.handle, 0.5) };
            let Some(state) = state.upgrade() else { return };
            // mpv only reports what changed. A new video with the size and tracks of the last one brings no report, so at
            // these moments everything is asked for. Not under the lock: mpv may be waiting for the window.
            let facts = if matches!(e.id, event::FILE_LOADED | event::VIDEO_RECONFIG | event::PLAYBACK_RESTART) {
                WATCHED.iter().filter(|w| !LASTING.contains(&w.0)).map(|w| (w, core.text(w.0))).collect()
            } else {
                Vec::new()
            };
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            let show = match e.id {
                event::NONE => false,
                event::SHUTDOWN => return,
                // Only what comes after the newest load was taken in is about the newest video.
                event::COMMAND_REPLY => {
                    if e.reply == s.load | SWAP {
                        s.swap = if e.error < 0 { Swap::Failed } else { Swap::Done };
                        drop(s);
                        // Only now, when the stream is open: until then the old picture plays on.
                        let all = tracks(&core.text("track-list").unwrap_or_default());
                        if let Some(t) = all.iter().rev().find(|t| t.kind == crate::TrackKind::Video && t.external) {
                            core.command(&["set", "vid", &t.id.to_string()]);
                        }
                        changed();
                        continue;
                    }
                    s.taken |= e.reply != 0 && e.reply == s.load;
                    if e.reply == s.load && e.error < 0 {
                        s.error = Some("Couldn't play this video".into());
                        s.buffering = false;
                    }
                    e.error < 0
                }
                event::START_FILE => {
                    s.ours = s.taken;
                    s.loaded = false;
                    false
                }
                event::FILE_LOADED | event::END_FILE | event::VIDEO_RECONFIG | event::PLAYBACK_RESTART if !s.ours => {
                    false
                }
                event::VIDEO_RECONFIG | event::PLAYBACK_RESTART => {
                    take(&mut s, facts);
                    true
                }
                event::FILE_LOADED => {
                    (s.loaded, s.buffering, s.error) = (true, false, None);
                    for c in std::mem::take(&mut *captions.lock().unwrap_or_else(|e| e.into_inner())) {
                        core.command(&c);
                    }
                    take(&mut s, facts);
                    true
                }
                event::END_FILE => {
                    // SAFETY: mpv gives this event a pointer to its own struct.
                    let end = unsafe { &*e.data.cast::<ffi::EndFile>() };
                    // 4 = an error; a stop or the next file isn't one.
                    if end.reason == 4 && s.active {
                        log::info!("playing failed: {}", error(core.lib, end.error));
                        s.error = Some("Couldn't play this video".into());
                        (s.buffering, s.loaded) = (false, false);
                    }
                    true
                }
                // SAFETY: mpv gives this event a pointer to its own struct, whose data has the format it names.
                event::PROPERTY => unsafe {
                    let p = &*e.data.cast::<ffi::Property>();
                    let name = WATCHED.get(e.reply as usize - 1).map_or("", |w| w.0);
                    let number = (p.format == format::DOUBLE).then(|| *p.data.cast::<f64>());
                    let flag = p.format == format::FLAG && *p.data.cast::<i32>() != 0;
                    let text = if p.format == format::STRING {
                        CStr::from_ptr(*p.data.cast::<*const c_char>()).to_string_lossy().into_owned()
                    } else {
                        String::new()
                    };
                    (s.ours || LASTING.contains(&name)) && apply(&mut s, name, number, flag, &text)
                },
                _ => false,
            };
            drop(s);
            if show {
                changed();
            }
        }
    }
}

/// Captions mpv must draw itself.
fn drawn(codec: &str) -> bool {
    matches!(codec, "ass" | "ssa" | "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub")
}

fn take(s: &mut State, facts: Vec<(&(&str, i32), Option<String>)>) {
    for ((name, kind), text) in facts {
        let text = text.unwrap_or_default();
        let number = (*kind == format::DOUBLE).then(|| text.parse().ok()).flatten();
        apply(s, name, number, text == "yes", &text);
    }
}

/// Whether the change is worth showing.
fn apply(s: &mut State, name: &str, number: Option<f64>, flag: bool, text: &str) -> bool {
    let ms = number.map(|n| (n * 1000.0) as i64);
    let before = (s.buffering, s.ended);
    match name {
        "time-pos" => {
            let Some(ms) = ms.filter(|_| s.loaded) else { return false };
            let old = std::mem::replace(&mut s.position_ms, ms.max(0));
            return old / 250 != s.position_ms / 250;
        }
        "duration" => s.duration_ms = ms.unwrap_or(0),
        "demuxer-cache-time" => {
            let old = std::mem::replace(&mut s.buffered_ms, ms.unwrap_or(0));
            return old / 1000 != s.buffered_ms / 1000;
        }
        "pause" => s.paused = flag,
        "paused-for-cache" | "seeking" => {
            if name == "paused-for-cache" {
                s.starved = flag;
            }
            s.buffering = flag || !s.loaded && s.active && s.error.is_none();
            return s.buffering != before.0;
        }
        "eof-reached" => {
            s.ended = flag && s.loaded;
            return s.ended != before.1;
        }
        "seekable" => s.seekable = flag,
        "frame-drop-count" => {
            s.drawn_late = number.unwrap_or(0.0) as i64;
            return false;
        }
        "decoder-frame-drop-count" => {
            s.decoded_late = number.unwrap_or(0.0) as i64;
            return false;
        }
        "container-fps" => {
            s.fps = number.unwrap_or(0.0);
            return false;
        }
        "dwidth" => s.width = number.unwrap_or(0.0) as i32,
        "dheight" => s.height = number.unwrap_or(0.0) as i32,
        "track-list" => s.tracks = tracks(text),
        "chapter-list" => s.chapters = chapters(text),
        "sub-text" => s.caption = text.trim().to_string(),
        _ => return false,
    }
    true
}

fn error(lib: &Lib, e: i32) -> String {
    // SAFETY: returns a constant string for every number.
    unsafe { CStr::from_ptr((lib.error_string)(e)) }.to_string_lossy().into_owned()
}
