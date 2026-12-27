use crate::app::App;
use crate::ui::{self, Theme};
use qt_model::{AppSettings, ThemeAccent, ThemeMode};
use slint::{Color, ComponentHandle};

/// Accent on dark, on light, and its partner in gradients: the same seven as the phone app.
pub fn accent(a: ThemeAccent) -> (u32, u32, u32) {
    match a {
        ThemeAccent::Mint => (0x1DD8B8, 0x00A38A, 0x6C8CFF),
        ThemeAccent::Ocean => (0x5AA9FF, 0x1B6FE0, 0x39D5E8),
        ThemeAccent::Violet => (0xAE94FF, 0x6E48E8, 0xFF7AC6),
        ThemeAccent::Sunset => (0xFF9257, 0xE5541B, 0xFF5C8A),
        ThemeAccent::Rose => (0xFF7AA8, 0xD02A68, 0xB98CFF),
        ThemeAccent::Lime => (0xB3EE4A, 0x4F8A00, 0x2FD3A7),
        ThemeAccent::Gold => (0xFFCB52, 0xB07A00, 0xFF8A3D),
    }
}
pub fn rgb(c: u32) -> Color {
    Color::from_argb_encoded(0xFF00_0000 | c)
}

fn light(c: u32) -> f64 {
    let f = |v: u32| {
        let v = f64::from(v & 255) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c >> 16) + 0.7152 * f(c >> 8) + 0.0722 * f(c)
}
pub fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (light(a) + 0.05, light(b) + 0.05);
    a.max(b) / a.min(b)
}
/// Darker step by step until it can be read on `back`.
pub fn readable(c: u32, back: u32) -> u32 {
    let mut c = c;
    while contrast(c, back) < 4.6 && c != 0 {
        c = [16, 8, 0].into_iter().fold(0, |o, s| o | ((c >> s & 255) * 94 / 100) << s);
    }
    c
}
/// Black or white on top of a colour, whichever reads better.
pub fn on(c: u32) -> u32 {
    if contrast(0x0B0F14, c) >= contrast(0xFFFFFF, c) { 0x0B0F14 } else { 0xFFFFFF }
}

impl App {
    pub fn apply_theme(&self, s: &AppSettings) {
        let system_dark = self.ui.window().with_winit_dark();
        let dark = match s.theme_mode {
            ThemeMode::System => system_dark,
            m => m == ThemeMode::Dark,
        };
        let (d, l, partner) = accent(s.accent);
        let a = if dark { d } else { l };
        // Each window has its own set of colours.
        let small = self.mini_window().map(|m| m.global::<Theme>());
        for t in std::iter::once(self.ui.global::<Theme>()).chain(small) {
            t.set_dark(dark);
            t.set_black(s.amoled);
            t.set_accent(rgb(a));
            t.set_accent_2(rgb(partner));
            t.set_on_accent(rgb(on(a)));
            t.set_accent_text(rgb(if dark { d } else { readable(l, 0xE4EFEE) }));
            // Bengali letters are more detailed: at the same size they are hard to read.
            let script = if s.language == "bn" { 1.1 } else { 1.0 };
            t.set_scale(s.text_scale.clamp(1.0, 1.5) * script);
            t.set_calm(s.reduce_motion || self.calm.get());
        }
        let list = ThemeAccent::ALL.iter().map(|x| ui::Accent {
            name: crate::text::tr(x.label()).into(),
            a: rgb(accent(*x).0),
            b: rgb(accent(*x).2),
            on: *x == s.accent,
        });
        self.ui.global::<ui::Setup>().set_accents(slint::ModelRc::new(slint::VecModel::from_iter(list)));
    }
}

pub trait WinitDark {
    fn with_winit_dark(&self) -> bool;
}
impl WinitDark for slint::Window {
    /// What the desktop prefers; dark when it doesn't say.
    fn with_winit_dark(&self) -> bool {
        use slint::winit_030::{WinitWindowAccessor, winit};
        self.with_winit_window(|w| w.theme() != Some(winit::window::Theme::Light)).unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_accent_is_readable_in_both_themes() {
        for a in ThemeAccent::ALL {
            let (d, l, _) = accent(*a);
            assert!(contrast(d, 0x161B22) >= 4.5, "{a:?} dark");
            assert!(
                contrast(readable(l, 0xE4EFEE), 0xE4EFEE) >= 4.5 && contrast(readable(l, 0xE4EFEE), 0xFFFFFF) >= 4.5,
                "{a:?} light"
            );
            assert!(contrast(on(d), d) >= 4.5 && contrast(on(l), l) >= 4.3, "{a:?} button");
        }
        assert!(contrast(0x98A2AE, 0x1D232B) >= 4.5 && contrast(0x5D6873, 0xF2F4F7) >= 4.5);
    }
}
