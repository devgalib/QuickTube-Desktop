//! Keeps video smooth on any computer and network: watches for pictures left out and for waits, and then asks less of the
//! computer or takes a smaller picture. What was learned about the computer is kept for a week.
use crate::app::App;
use crate::text::t;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const WEEK: i64 = 7 * 24 * 3600;
/// The automatic quality never goes above this.
const FULL: i32 = 1080;

#[derive(Default)]
pub struct Watch {
    timer: slint::Timer,
    /// Opened, moved or paused then: waits and gaps right after that are normal.
    quiet_since: Cell<Option<Instant>>,
    late: Cell<i64>,
    slow: Cell<u8>,
    good: Cell<u32>,
    wait: Cell<Option<Instant>>,
    waits: RefCell<Vec<Instant>>,
    /// The highest automatic quality the network carried, since the app was opened.
    network: Cell<Option<i32>>,
    small: Cell<bool>,
    told: Cell<bool>,
    /// Where and when a stream last ended early.
    cut: Cell<Option<(Instant, i64)>>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Trouble {
    Computer,
    Network,
}

impl Watch {
    pub fn disturbed(&self) {
        self.quiet_since.set(Some(Instant::now()));
        self.slow.set(0);
        self.wait.set(None);
    }
    /// The size to draw the picture in; the window stretches it.
    pub fn drawn_size(&self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.small.get() && h > 480 { (w * 480 / h, 480) } else { (w, h) }
    }
}

/// More than one picture in eight left out is visible to everyone. What the screen can't show anyway doesn't count: a
/// video of 60 pictures a second at double speed has 120, and most screens show 60. `rate`: pictures a second as played.
pub fn too_many_late(late: i64, rate: f64, screen: f64) -> bool {
    let rate = if rate > 1.0 { rate } else { 25.0 };
    let shown = rate.min(screen);
    late as f64 > (rate - shown) * 1.1 + shown / 8.0
}
/// The next lower quality worth having.
pub fn lower(heights: &[i32], now: i32) -> Option<i32> {
    heights.iter().copied().filter(|h| *h < now && *h >= 144).max()
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl App {
    pub fn easy_level(&self) -> u8 {
        let s = self.settings.get();
        let level = if s.easy_until > now() { s.easy_level.min(2) } else { 0 };
        self.smooth_watch().small.set(level > 0);
        level
    }
    pub fn automatic_height(&self) -> i32 {
        let s = self.settings.get();
        let computer = if s.easy_until > now() && s.easy_height > 0 { s.easy_height } else { FULL };
        computer.min(self.smooth_watch().network.get().unwrap_or(FULL))
    }
    /// "Automatic" chosen by hand: forget what was learned.
    pub fn try_everything(&self) {
        self.smooth_watch().network.set(None);
        self.settings.update(|s| (s.easy_level, s.easy_height, s.easy_until) = (0, 0, 0));
    }

    /// Called whenever something is opened.
    pub fn watch_smoothness(self: &Rc<Self>) {
        let w = self.smooth_watch();
        w.disturbed();
        w.late.set(0);
        w.good.set(0);
        if w.timer.running() {
            return;
        }
        let me = Rc::downgrade(self);
        w.timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(a) = me.upgrade() {
                a.look_at_smoothness();
            }
        });
    }

    /// Pictures a second the screen shows.
    fn screen_rate(&self) -> f64 {
        use slint::winit_030::WinitWindowAccessor;
        let of = self.ui.window().with_winit_window(|w| w.current_monitor()?.refresh_rate_millihertz());
        of.flatten().filter(|r| *r > 10_000).map_or(60.0, |r| f64::from(r) / 1000.0)
    }

    fn look_at_smoothness(self: &Rc<Self>) {
        let w = self.smooth_watch();
        let Some(s) = self.play.with(|m| m.state()).filter(|s| s.active && s.error.is_none()) else {
            w.timer.stop();
            return;
        };
        let late = s.drawn_late + s.decoded_late;
        let more = late - w.late.replace(late);
        // A window nobody sees leaves pictures out on purpose.
        if s.paused || s.ended || !s.loaded || !s.has_video() || self.painted_ago() > Duration::from_millis(1500) {
            if s.buffering && s.loaded && !s.paused {
                self.waiting_for_network();
            } else {
                w.disturbed();
            }
            return;
        }
        if s.buffering {
            return self.waiting_for_network();
        }
        w.wait.set(None);
        if w.quiet_since.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let rate = s.fps * f64::from(self.play.speed_now(self.settings.get().hold_speed));
        if too_many_late(more, rate, self.screen_rate()) {
            w.good.set(0);
            w.slow.set(w.slow.get() + 1);
            if w.slow.get() >= 3 {
                self.make_easier(Trouble::Computer);
            }
        } else {
            w.slow.set(w.slow.get().saturating_sub(1));
            w.good.set(w.good.get() + 1);
            if w.good.get() == 30 {
                self.plays_well();
            }
        }
    }

    fn waiting_for_network(self: &Rc<Self>) {
        let w = self.smooth_watch();
        if w.quiet_since.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let began = w.wait.get();
        if began.is_none() {
            w.wait.set(Some(Instant::now()));
            let mut l = w.waits.borrow_mut();
            l.retain(|t| t.elapsed() < Duration::from_secs(60));
            l.push(Instant::now());
        }
        let often = w.waits.borrow().len() >= 2;
        if often || began.is_some_and(|t| t.elapsed() > Duration::from_secs(4)) {
            self.make_easier(Trouble::Network);
        }
    }

    fn make_easier(self: &Rc<Self>, why: Trouble) {
        let w = self.smooth_watch();
        w.disturbed();
        w.waits.borrow_mut().clear();
        let level = self.easy_level();
        let heights = self.heights();
        log::info!("not smooth ({why:?}), level {level}, {:?}", heights.as_ref().map(|h| h.2));
        // Leaving things out costs nothing visible, so that comes first.
        if why == Trouble::Computer && (level == 0 || level == 1 && heights.is_none()) {
            self.settings.update(|s| (s.easy_level, s.easy_until) = (level + 1, now() + WEEK));
            return self.reopen();
        }
        let Some((all, by_hand, shown)) = heights else { return };
        // A stream too big for the connection is far too big; one step down would only stall again.
        let below = if why == Trouble::Network { shown * 2 / 3 } else { shown };
        let Some(next) = lower(&all, below).or_else(|| lower(&all, shown)) else { return };
        if by_hand {
            // Chosen by hand: only an offer, and only once.
            if !w.told.replace(true) {
                let text = match why {
                    Trouble::Computer => t!("This quality is too much for this computer"),
                    Trouble::Network => t!("This quality is too much for the connection"),
                };
                self.toast_with(text, &t!("Automatic quality"), move |a| {
                    a.use_automatic();
                    a.limit(why, next);
                    a.reopen();
                });
            }
            return;
        }
        self.limit(why, next);
        self.toast(t!("{}p now, so that it plays smoothly", next));
        self.reopen();
    }
    fn limit(&self, why: Trouble, height: i32) {
        match why {
            Trouble::Computer => self.settings.update(|s| (s.easy_height, s.easy_until) = (height, now() + WEEK)),
            Trouble::Network => self.smooth_watch().network.set(Some(height)),
        }
    }

    /// The stream ended long before the video does: the connection was lost. Goes on from there.
    pub fn cut_short(self: &Rc<Self>, s: &qt_player::State) -> bool {
        if self.play.file().is_some() || s.duration_ms <= 0 || s.position_ms > s.duration_ms - 8_000 {
            return false;
        }
        // Twice at the same place: that is all there is.
        let last = self.smooth_watch().cut.replace(Some((Instant::now(), s.position_ms)));
        if last.is_some_and(|(t, at)| t.elapsed() < Duration::from_secs(10) || (at - s.position_ms).abs() < 2_000) {
            return false;
        }
        log::info!("the stream ended early");
        self.reopen();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_what_is_not_smooth() {
        assert!(!too_many_late(2, 60.0, 60.0) && too_many_late(20, 60.0, 60.0));
        assert!(too_many_late(5, 0.0, 60.0) && !too_many_late(3, 30.0, 60.0));
        // Faster than the screen: only what is missing beyond that.
        assert!(!too_many_late(16, 75.0, 60.0) && !too_many_late(62, 120.0, 60.0) && too_many_late(90, 120.0, 60.0));
        assert!(!too_many_late(11, 60.0, 50.0));
    }
    #[test]
    fn takes_the_next_lower_quality() {
        let l = [2160, 1080, 720, 480, 360, 144, 0];
        assert_eq!((lower(&l, 1080), lower(&l, 480), lower(&l, 144)), (Some(720), Some(360), None));
    }
}
