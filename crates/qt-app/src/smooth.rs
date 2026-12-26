//! Keeps video smooth on any computer and network: watches for pictures left out and for waits, and then asks less of the
//! computer or takes a smaller picture, without stopping it. The next video starts in the chosen quality again.
use crate::app::App;
use crate::text::t;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const WEEK: i64 = 7 * 24 * 3600;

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
    /// This video is drawn in fewer lines.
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
    pub fn new_video(&self) {
        self.small.set(false);
        self.told.set(false);
        self.waits.borrow_mut().clear();
    }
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
        if s.easy_until > now() { s.easy_level.min(2) } else { 0 }
    }
    /// A quality chosen by hand: forget what was learned.
    pub fn try_everything(&self) {
        self.smooth_watch().new_video();
        self.settings.update(|s| (s.easy_level, s.easy_until) = (0, 0));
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
        if s.buffering && s.loaded && !s.paused {
            return self.waiting_for_network(s.starved);
        }
        // A window nobody sees leaves pictures out on purpose.
        if s.paused
            || s.ended
            || !s.loaded
            || !s.has_video()
            || s.swap == qt_player::Swap::Going
            || self.painted_ago() > Duration::from_millis(1500)
        {
            return w.disturbed();
        }
        w.wait.set(None);
        if w.quiet_since.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let rate = s.fps * f64::from(self.play.speed_now(self.settings.get().hold_speed));
        if too_many_late(more, rate, self.screen_rate()) {
            w.good.set(0);
            // A program starting beside it is over in a few seconds; what nobody can watch isn't waited for as long.
            let bad = if more as f64 > rate / 2.0 { 2 } else { 1 };
            w.slow.set(w.slow.get() + bad);
            if w.slow.get() >= if self.smooth_watch().small.get() { 8 } else { 4 } {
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

    fn waiting_for_network(self: &Rc<Self>, starved: bool) {
        let w = self.smooth_watch();
        if w.quiet_since.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let began = w.wait.get();
        if began.is_none() {
            w.wait.set(Some(Instant::now()));
            // Moving to another place takes its time too; that alone says nothing about the network.
            let mut l = w.waits.borrow_mut();
            l.retain(|t| t.elapsed() < Duration::from_secs(60));
            if starved {
                l.push(Instant::now());
            }
        }
        let often = w.waits.borrow().len() >= 3;
        if often || began.is_some_and(|t| t.elapsed() > Duration::from_secs(6)) {
            self.make_easier(Trouble::Network);
        }
    }

    fn make_easier(self: &Rc<Self>, why: Trouble) {
        let w = self.smooth_watch();
        let level = self.easy_level();
        let heights = self.heights();
        log::info!("not smooth ({why:?}), level {level}, {:?}", heights.as_ref().map(|h| h.2));
        // Leaving things out costs next to nothing visible and needs no other stream, so that comes first.
        if why == Trouble::Computer && (level == 0 || !w.small.get()) {
            w.slow.set(0);
            if level == 0 {
                self.settings.update(|s| (s.easy_level, s.easy_until) = (1, now() + WEEK));
                return self.ease(1);
            }
            w.small.set(true);
            return;
        }
        w.disturbed();
        w.waits.borrow_mut().clear();
        let Some((all, by_hand, shown)) = heights else {
            // A file has no smaller form: only every second picture.
            if why == Trouble::Computer && level == 1 {
                self.settings.update(|s| (s.easy_level, s.easy_until) = (2, now() + WEEK));
                self.reopen();
            }
            return;
        };
        // A stream too big for the connection is far too big; one step down would only stall again.
        let below = if why == Trouble::Network { shown * 2 / 3 } else { shown };
        let Some(next) = lower(&all, below).or_else(|| lower(&all, shown)) else { return };
        // Chosen by hand just now: only an offer. Otherwise it is offered as the choice for every video. Once a video.
        if by_hand {
            if !w.told.replace(true) {
                let text = match why {
                    Trouble::Computer => t!("This quality is too much for this computer"),
                    Trouble::Network => t!("This quality is too much for the connection"),
                };
                self.toast_with(text, &t!("Use {}p", next), move |a| a.lower_picture(next));
            }
            return;
        }
        self.toast_with(t!("{}p for this video, so that it plays smoothly", next), &t!("Always {}p", next), move |a| {
            a.set(|s| s.play_height = qt_model::default_quality::usual(next));
        });
        self.lower_picture(next);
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
