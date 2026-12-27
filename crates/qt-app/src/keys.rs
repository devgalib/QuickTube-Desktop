//! The keyboard. Letters only get here when no text field has the focus.
use crate::app::App;
use crate::system;
use crate::ui::{self, Cards, Dl, Player, Popup};
use qt_common::urls;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, SharedString};
use std::rc::Rc;

fn is(text: &str, k: Key) -> bool {
    SharedString::from(k) == text
}

impl App {
    pub fn wire_keys(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.ui.on_key(move |t, ctrl, shift, alt, repeat| {
            me.upgrade().is_some_and(|a| a.key(&t, ctrl, shift, alt, repeat))
        });
    }

    fn key(self: &Rc<Self>, t: &str, ctrl: bool, shift: bool, alt: bool, repeat: bool) -> bool {
        let low = t.to_lowercase();
        if ctrl {
            match low.as_str() {
                "l" | "k" => self.focus_search(),
                "v" => self.paste(),
                "d" => return self.download_playing(),
                "j" => self.go("downloads", ""),
                "," => self.go("settings", ""),
                "a" => {
                    if self.on_page("downloads") {
                        self.ui.global::<Dl>().invoke_act("all".into(), "*".into());
                    } else {
                        self.run("pick-all", "");
                    }
                }
                "q" => self.ui.window().dispatch_event(WindowEvent::CloseRequested),
                _ => return false,
            }
            return true;
        }
        if alt {
            return if is(t, Key::LeftArrow) {
                self.back()
            } else if is(t, Key::RightArrow) {
                self.step(1)
            } else {
                false
            };
        }
        if is(t, Key::Escape) {
            return self.escape();
        }
        if is(t, Key::F11) {
            self.player_run("full");
            return true;
        }
        if t == "?" {
            self.show_keys();
            return true;
        }
        if t == "/" {
            self.focus_search();
            return true;
        }
        if !self.play.active() {
            return false;
        }
        let what = match low.as_str() {
            " " | "k" if repeat => return true,
            " " | "k" => "toggle",
            "j" => "back-10",
            "l" => "forward-10",
            "m" => "mute",
            "f" => "full",
            "t" => "theatre",
            "c" => "captions",
            "i" => "mini",
            "<" => "slower",
            ">" => "faster",
            "n" if shift => "next",
            "p" if shift => "previous",
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                self.seek_part(f32::from(d.as_bytes()[0] - b'0') / 10.0, true);
                return true;
            }
            _ if is(t, Key::LeftArrow) => "back-5",
            _ if is(t, Key::RightArrow) => "forward-5",
            // On a page that scrolls the arrows scroll; in the player they change the volume.
            _ if is(t, Key::UpArrow) && self.player_big() => "louder",
            _ if is(t, Key::DownArrow) && self.player_big() => "quieter",
            _ => return false,
        };
        self.player_run(what);
        true
    }
    /// In the small window only the keys of the player count.
    pub fn mini_key(self: &Rc<Self>, t: &str, ctrl: bool, shift: bool, alt: bool, repeat: bool) -> bool {
        if is(t, Key::Escape) {
            self.player_run("mini");
            return true;
        }
        if is(t, Key::UpArrow) || is(t, Key::DownArrow) {
            self.player_run(if is(t, Key::UpArrow) { "louder" } else { "quieter" });
            return true;
        }
        !ctrl && !alt && t != "/" && self.key(t, false, shift, false, repeat)
    }
    fn player_big(&self) -> bool {
        let p = self.ui.global::<Player>();
        p.get_full() || self.on_page("video") || self.on_page("song")
    }

    fn escape(self: &Rc<Self>) -> bool {
        let p = self.ui.global::<Player>();
        if self.ui.global::<Popup>().get_open() {
            self.ui.global::<Popup>().set_open(false);
        } else if p.get_full() {
            self.player_run("full");
        } else if self.ui.global::<Cards>().get_picked() > 0 {
            self.pick_none();
        } else if self.ui.global::<Dl>().get_picked() > 0 {
            self.ui.global::<Dl>().invoke_act("none".into(), "*".into());
        } else if self.ui.global::<Dl>().get_panel() {
            self.run("panel", "");
        } else if self.ui.get_drawer() {
            self.ui.set_drawer(false);
        } else {
            return self.back();
        }
        true
    }

    fn paste(self: &Rc<Self>) {
        self.blocking(system::clipboard, |a, t| {
            let Some(t) = t.filter(|t| !t.trim().is_empty()) else { return };
            let links = urls::extract_urls(&t);
            match links.len() {
                0 => {
                    a.ui.global::<ui::Search>()
                        .set_text(t.lines().next().unwrap_or_default().chars().take(200).collect::<String>().into());
                    a.focus_search();
                }
                1 => a.open_link(&links[0]),
                _ => a.bulk_with(&t),
            }
        });
    }

    fn show_keys(self: &Rc<Self>) {
        use crate::text::t;
        let l = [
            ("Ctrl+L", t!("Search, or paste a link")),
            ("Ctrl+V", t!("Open the link you copied")),
            ("Ctrl+D", t!("Download this video")),
            ("Ctrl+J", t!("Downloads")),
            ("Ctrl+,", t!("Settings")),
            ("Alt+← →", t!("Back and forward")),
            ("Space, K", t!("Play or pause")),
            ("← →", t!("5 seconds back or forward")),
            ("J  L", t!("10 seconds back or forward")),
            ("↑ ↓", t!("Volume")),
            ("M", t!("Mute")),
            ("F, F11", t!("Full screen")),
            ("T", t!("Wide view")),
            ("I", t!("Small window")),
            ("C", t!("Captions")),
            ("<  >", t!("Slower or faster")),
            ("0 – 9", t!("Jump to a part of the video")),
            ("Shift+N  P", t!("Next or previous")),
            ("Esc", t!("Close, or go back")),
        ];
        let lines = l.into_iter().map(|(k, w)| crate::popups::line(w, Default::default(), |_| {}).hint(k)).collect();
        let s = self.ui.window().size().to_logical(self.ui.window().scale_factor());
        self.menu_at((s.width / 2.0 - 150.0).max(8.0), 60.0, &t!("Keyboard shortcuts"), lines);
    }

    // For tests: the same events the window system sends.

    pub fn send_key(&self, t: &str) {
        let w = self.ui.window();
        w.dispatch_event(WindowEvent::KeyPressed { text: t.into() });
        w.dispatch_event(WindowEvent::KeyReleased { text: t.into() });
    }
    /// "Ctrl+J", "Escape", "Shift+N".
    pub fn press(&self, combo: &str) {
        let w = self.ui.window();
        let mut held: Vec<SharedString> = Vec::new();
        for part in combo.split('+') {
            let k = match part {
                "Ctrl" => Key::Control.into(),
                "Shift" => Key::Shift.into(),
                "Alt" => Key::Alt.into(),
                "Escape" => Key::Escape.into(),
                "Return" => Key::Return.into(),
                "Tab" => Key::Tab.into(),
                "Space" => " ".into(),
                "Left" => Key::LeftArrow.into(),
                "Right" => Key::RightArrow.into(),
                "Up" => Key::UpArrow.into(),
                "Down" => Key::DownArrow.into(),
                "PageDown" => Key::PageDown.into(),
                "End" => Key::End.into(),
                "Home" => Key::Home.into(),
                "Menu" => Key::Menu.into(),
                "F11" => Key::F11.into(),
                "Delete" => Key::Delete.into(),
                k => SharedString::from(k),
            };
            w.dispatch_event(WindowEvent::KeyPressed { text: k.clone() });
            held.push(k);
        }
        for k in held.into_iter().rev() {
            w.dispatch_event(WindowEvent::KeyReleased { text: k });
        }
    }
    pub fn mouse(&self, what: &str, arg: &str) {
        let n: Vec<f32> = arg.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let [x, y, ..] = n[..] else { return };
        let (w, position) = (self.ui.window(), LogicalPosition::new(x, y));
        w.dispatch_event(WindowEvent::PointerMoved { position });
        let button = if what == "right" { PointerEventButton::Right } else { PointerEventButton::Left };
        for _ in 0..match what {
            "move" => 0,
            "double" => 2,
            _ => 1,
        } {
            // `press X Y` … `lift X Y`: the button stays down in between.
            if what != "lift" {
                w.dispatch_event(WindowEvent::PointerPressed { position, button });
            }
            if what != "press" {
                w.dispatch_event(WindowEvent::PointerReleased { position, button });
            }
        }
    }
    /// A fact about the app for a test script.
    pub fn tell(&self, what: &str) -> String {
        let p = self.ui.global::<Player>();
        match what {
            "page" => self.ui.global::<ui::App>().get_page().into(),
            "arg" => self.route().map(|r| r.arg.clone()).unwrap_or_default(),
            "list" => format!(
                "{} {} cards, {} shelves",
                self.ui.global::<ui::List>().get_state(),
                self.ui.global::<ui::List>().get_count(),
                slint::Model::row_count(&self.ui.global::<ui::List>().get_shelves())
            ),
            "player" => format!(
                "active={} playing={} video={} buffering={} time={} of {} quality={} error={:?} queue={} caption={:?}",
                p.get_active(),
                p.get_playing(),
                p.get_video(),
                p.get_buffering(),
                p.get_time(),
                p.get_length(),
                p.get_quality(),
                p.get_error(),
                p.get_queue(),
                p.get_caption()
            ),
            "sheet" => format!(
                "open={} {} {}",
                self.ui.global::<ui::Sheet>().get_open(),
                self.ui.global::<ui::Sheet>().get_state(),
                self.ui.global::<ui::Sheet>().get_button()
            ),
            "downloads" => format!(
                "{} listed, {} running",
                self.ui.global::<Dl>().get_count(),
                self.ui.global::<Dl>().get_running()
            ),
            "toast" => {
                format!("{} {}", self.ui.global::<ui::Toast>().get_on(), self.ui.global::<ui::Toast>().get_text())
            }
            // Since the last time asked: frames of the window, the longest wait between two, the longest work on one.
            "frames" => {
                let f = self.play.frames_seen.replace(Default::default());
                let mpv = |n: &str| self.play.with(|m| m.get(n)).flatten().unwrap_or_default();
                let times = std::mem::take(&mut *self.play.rhythm.borrow_mut());
                let mut gaps: Vec<f64> = times.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
                gaps.sort_by(f64::total_cmp);
                let part = |p: f64| gaps.get((gaps.len() as f64 * p) as usize).copied().unwrap_or(0.0);
                println!(
                    "rhythm: {} pictures; ms between them: 1% {:.0}, half {:.0}, 95% {:.0}, 99% {:.0}, most {:.0}; over 60 ms: {}",
                    times.len(),
                    part(0.01),
                    part(0.5),
                    part(0.95),
                    part(0.99),
                    gaps.last().unwrap_or(&0.0),
                    gaps.iter().filter(|g| **g > 60.0).count()
                );
                format!(
                    "{} frames, longest gap {:?}, longest work {:?}; video fps {} dropped {} late {} decoder {}",
                    f.0,
                    f.1,
                    f.2,
                    mpv("estimated-vf-fps"),
                    mpv("frame-drop-count"),
                    mpv("vo-delayed-frame-count"),
                    mpv("hwdec-current")
                )
            }
            "stream" => {
                let mpv = |n: &str| self.play.with(|m| m.get(n)).flatten().unwrap_or_default();
                let s = self.play.with(|m| m.state()).unwrap_or_default();
                format!(
                    "at {} buffered to {} stalled {} vid {} aid {} {}x{} {} speed {} avsync {} cache {} eof {} shown {} video {}",
                    s.position_ms,
                    s.buffered_ms,
                    s.buffering,
                    mpv("vid"),
                    mpv("aid"),
                    s.width,
                    s.height,
                    mpv("video-codec"),
                    mpv("speed"),
                    mpv("avsync"),
                    mpv("cache-speed"),
                    mpv("eof-reached"),
                    self.ui.global::<Player>().get_quality(),
                    self.ui.global::<Player>().get_video(),
                )
            }
            "uptime" => format!("{:?}", self.started.elapsed()),
            _ => String::new(),
        }
    }
}
