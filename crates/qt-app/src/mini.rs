//! The small window: only the video moves into it. The app's own window stays as it is and can be used meanwhile.
//!
//! mpv draws into one window at a time. So the window that has the picture gives its drawing up first (`leave`), and
//! then the other one takes it.
use crate::app::{self, App};
use crate::ui::{MiniWindow, Player};
use slint::{ComponentHandle, LogicalSize};
use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::time::Duration;

#[derive(Default)]
pub struct Mini {
    window: OnceCell<MiniWindow>,
    was_full: Cell<bool>,
    pub size: Cell<(u32, u32)>,
}

impl App {
    pub fn mini_on(&self) -> bool {
        self.ui.global::<Player>().get_mini()
    }
    pub fn mini_window(&self) -> Option<&MiniWindow> {
        self.play.mini.window.get()
    }
    /// The window the video is shown in.
    pub fn video_window(&self) -> &slint::Window {
        match self.mini_window() {
            Some(m) if self.mini_on() => m.window(),
            _ => self.ui.window(),
        }
    }

    pub fn small_window(self: &Rc<Self>, on: bool) {
        let p = self.ui.global::<Player>();
        if on == p.get_mini() || on && (!self.play.active() || self.play.is_song()) {
            return;
        }
        if on { self.open_mini() } else { self.close_mini(true) }
    }

    fn open_mini(self: &Rc<Self>) {
        let m = match self.mini_window() {
            Some(m) => m,
            None => {
                let m = match MiniWindow::new() {
                    Ok(m) => m,
                    Err(e) => return log::error!("no small window: {e}"),
                };
                self.wire_mini(&m);
                self.play.mini.window.get_or_init(|| m)
            }
        };
        let p = self.ui.global::<Player>();
        self.play.mini.was_full.set(p.get_full());
        if p.get_full() {
            self.full_screen(false);
        }
        p.set_mini(true);
        self.apply_theme(&self.settings.get());
        self.mini_shows();
        m.set_awake(true);
        if let Err(e) = m.show() {
            log::error!("no small window: {e}");
            p.set_mini(false);
            return;
        }
        self.ui.window().request_redraw();
        slint::Timer::single_shot(Duration::from_millis(150), || {
            if let Some(a) = app::get().filter(|a| a.mini_on()) {
                a.place_mini();
            }
        });
    }

    /// `back`: the video is shown in the app again, as it was.
    pub fn close_mini(self: &Rc<Self>, back: bool) {
        let Some(m) = self.mini_window().filter(|_| self.mini_on()) else { return };
        self.ui.global::<Player>().set_mini(false);
        // It gives the picture up with its next frame. A window nobody sees gets none: then hiding it does that.
        m.window().request_redraw();
        slint::Timer::single_shot(Duration::from_millis(250), || {
            if let Some(a) = app::get().filter(|a| !a.mini_on()) {
                if let Some(m) = a.mini_window() {
                    let _ = m.hide();
                }
                a.ui.window().request_redraw();
            }
        });
        if back {
            use slint::winit_030::WinitWindowAccessor;
            self.ui.window().set_minimized(false);
            self.ui.window().with_winit_window(|w| w.focus_window());
            #[cfg(target_os = "linux")]
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                // A program can't fetch its own window back from the task bar there.
                std::thread::spawn(|| kwin::run(kwin::BACK).map_err(|e| log::info!("not raised: {e}")));
                slint::Timer::single_shot(Duration::from_millis(1200), || {
                    if let Some(a) = app::get().filter(|a| !a.mini_on() && a.painted_ago() > Duration::from_millis(700))
                    {
                        let shown = a.ui.hide().and_then(|()| a.ui.show());
                        log::info!("window opened anew: {}", shown.is_ok());
                    }
                });
            }
            self.player_run("open");
            if self.play.mini.was_full.take() {
                self.full_screen(true);
            }
        }
        self.ui.window().request_redraw();
        self.ui.invoke_focus_page();
    }

    fn wire_mini(self: &Rc<Self>, m: &MiniWindow) {
        self.draw_video_in(m.window(), true);
        let me = Rc::downgrade(self);
        m.on_run(move |w| {
            if let Some(a) = me.upgrade() {
                a.player_run(&w);
            }
        });
        let me = Rc::downgrade(self);
        m.on_seek(move |x| {
            if let Some(a) = me.upgrade() {
                a.seek_part(x, true);
            }
        });
        let me = Rc::downgrade(self);
        m.on_wheel(move |d| {
            if let Some(a) = me.upgrade() {
                a.ui.global::<Player>().invoke_wheel(d);
            }
        });
        let me = Rc::downgrade(self);
        m.on_key(move |t, ctrl, shift, alt, repeat| {
            me.upgrade().is_some_and(|a| a.mini_key(&t, ctrl, shift, alt, repeat))
        });
        let me = Rc::downgrade(self);
        m.on_view(move |w, h| {
            if let Some(a) = me.upgrade() {
                a.play.mini.size.set((w.max(0.0) as u32, h.max(0.0) as u32));
                a.video_window().request_redraw();
            }
        });
        let me = Rc::downgrade(self);
        m.on_drag(move || {
            use slint::winit_030::WinitWindowAccessor;
            if let Some(a) = me.upgrade() {
                a.video_window().with_winit_window(|w| w.drag_window().ok());
            }
        });
        let me = Rc::downgrade(self);
        m.on_grow(move || {
            use slint::winit_030::{WinitWindowAccessor, winit::window::ResizeDirection};
            if let Some(a) = me.upgrade() {
                a.video_window().with_winit_window(|w| w.drag_resize_window(ResizeDirection::SouthEast).ok());
            }
        });
        let me = Rc::downgrade(self);
        m.window().on_close_requested(move || {
            if let Some(a) = me.upgrade() {
                a.small_window(false);
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// The bottom right corner, above all other windows.
    fn place_mini(self: &Rc<Self>) {
        use slint::winit_030::{WinitWindowAccessor, winit::dpi::PhysicalPosition};
        let Some(m) = self.mini_window() else { return };
        // The video's own shape, about as large as before.
        let s = self.play.shape();
        let (w, _) = {
            let l = m.window().size().to_logical(m.window().scale_factor());
            (l.width.max(256.0), l.height)
        };
        if let Some((vw, vh)) = s {
            let h = (w * vh as f32 / vw as f32).clamp(144.0, 640.0);
            m.window().set_size(LogicalSize::new((h * vw as f32 / vh as f32).max(256.0), h));
        }
        m.window().with_winit_window(|w| {
            let Some(d) = w.current_monitor() else { return };
            let (at, all, own, gap) = (d.position(), d.size(), w.outer_size(), (24.0 * d.scale_factor()) as i32);
            w.set_outer_position(PhysicalPosition::new(
                at.x + all.width as i32 - own.width as i32 - gap,
                at.y + all.height as i32 - own.height as i32 - gap * 3,
            ));
        });
        #[cfg(target_os = "linux")]
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            // On Wayland a program can't put its own window on top; KDE's window manager does it when asked.
            std::thread::spawn(|| {
                // A busy desktop may need a moment until the window is there.
                let mut done = Ok(());
                // The first time it is often put in the middle afterwards, so the corner is asked for twice.
                for (ms, place) in [(0, "true"), (500, "true"), (1500, "false")] {
                    std::thread::sleep(Duration::from_millis(ms));
                    done = kwin::run(&kwin::ABOVE.replace("PLACE", place)).map_err(|e| e.to_string());
                }
                if let Err(e) = done {
                    log::info!("the small window isn't kept above the others: {e}");
                    app::on_ui(|a| {
                        a.toast(crate::text::t!(
                            "If other windows cover it: right-click it in the task bar → keep above others."
                        ));
                    });
                }
            });
        }
    }

    /// What the small window tells about the video.
    pub fn mini_shows(&self) {
        let Some(m) = self.mini_window().filter(|_| self.mini_on()) else { return };
        let p = self.ui.global::<Player>();
        m.set_video(p.get_video());
        m.set_playing(p.get_playing());
        m.set_buffering(p.get_buffering());
        m.set_ended(p.get_ended());
        m.set_error(p.get_error());
        m.set_position(p.get_position());
        m.set_time(slint::format!("{} / {}", p.get_time(), p.get_length()));
        m.set_caption(p.get_caption());
        m.set_cover(p.get_cover());
    }
}

#[cfg(target_os = "linux")]
mod kwin {
    use std::error::Error;
    use zbus::blocking::{Connection, Proxy};

    const EACH: &str = r#"
const all = workspace.windowList ? workspace.windowList() : workspace.clientList();
for (const w of all) {
    if (w.pid !== PID) continue;
    const small = String(w.caption).startsWith("QuickTube Desktop: small window");
"#;
    /// Puts the small window above the others and into the corner.
    pub const ABOVE: &str = r#"
    if (!small || w.keepAbove && !PLACE) continue;
    w.keepAbove = true;
    const area = workspace.clientArea(KWin.MaximizeArea, w);
    const g = Object.assign({}, w.frameGeometry);
    g.x = area.x + area.width - w.frameGeometry.width - 24;
    g.y = area.y + area.height - w.frameGeometry.height - 24;
    w.frameGeometry = g;
}
"#;

    /// Shows the app's own window again, from the task bar too.
    pub const BACK: &str = r#"
    if (small || !w.normalWindow) continue;
    w.minimized = false;
    if (workspace.windowList) workspace.activeWindow = w; else workspace.activeClient = w;
}
"#;

    pub fn run(script: &str) -> Result<(), Box<dyn Error>> {
        let bus = Connection::session()?;
        let kwin = Proxy::new(&bus, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")?;
        let pid = std::process::id();
        let file = tempfile::Builder::new().prefix("quicktube-").suffix(".js").tempfile()?;
        std::fs::write(file.path(), format!("{EACH}{script}").replace("PID", &pid.to_string()))?;
        let name = format!("quicktube-desktop-{pid}-{}", script.len());
        let _: bool = kwin.call("unloadScript", &(&name,)).unwrap_or(false);
        let id: i32 = kwin.call("loadScript", &(file.path().to_string_lossy().as_ref(), &name))?;
        // Plasma 6, then 5.
        let run = [format!("/Scripting/Script{id}"), format!("/{id}")].into_iter().any(|path| {
            Proxy::new(&bus, "org.kde.KWin", path, "org.kde.kwin.Script")
                .is_ok_and(|s| s.call::<_, _, ()>("run", &()).is_ok())
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        let _: bool = kwin.call("unloadScript", &(&name,)).unwrap_or(false);
        if run { Ok(()) } else { Err("the script didn't run".into()) }
    }
}
