//! For looking at the app from a script: `QT_SNAPSHOT=file.png` saves the window after `QT_WAIT` milliseconds and quits.
//! Several steps: `QT_STEPS="wait 900; run go downloads; key Ctrl+J; shot a.png; quit"`.
use crate::app::{self, App};
use slint::ComponentHandle;
use std::rc::Rc;
use std::time::Duration;

pub fn plan(_a: &Rc<App>) {
    let steps = std::env::var("QT_STEPS").ok().or_else(|| {
        let file = std::env::var("QT_SNAPSHOT").ok()?;
        let wait = std::env::var("QT_WAIT").unwrap_or_else(|_| "2500".into());
        Some(format!("wait {wait}; shot {file}; quit"))
    });
    let Some(steps) = steps else { return };
    let steps: Vec<String> = steps.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    next(steps, 0, 0);
}

fn next(steps: Vec<String>, i: usize, tries: u32) {
    let Some(s) = steps.get(i).cloned() else { return };
    let (what, arg) = s.split_once(' ').unwrap_or((&s, ""));
    let mut pause = 60;
    if let Some(a) = app::get() {
        match what {
            // `wheel X Y DELTA TIMES`: turns the wheel that often, every 16 ms.
            "wheel" => {
                let n: Vec<f32> = arg.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if let [x, y, by, times] = n[..] {
                    a.ui.window().dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                        position: slint::LogicalPosition::new(x, y),
                        delta_x: 0.0,
                        delta_y: by,
                    });
                    if tries + 1 < times as u32 {
                        slint::Timer::single_shot(Duration::from_millis(16), move || next(steps, i, tries + 1));
                        return;
                    }
                }
            }
            "wait" => pause = arg.parse().unwrap_or(500),
            "shot" => shot(a.ui.window(), arg),
            "run" => {
                let (name, rest) = arg.split_once(' ').unwrap_or((arg, ""));
                a.run(name, rest);
            }
            "play" => a.player_run(arg),
            // `menu more 900 300`: a menu of the player.
            "menu" => {
                let mut w = arg.split(' ');
                let name = w.next().unwrap_or_default();
                let mut n = || w.next().and_then(|n| n.parse().ok()).unwrap_or(300.0);
                a.ui.global::<crate::ui::Player>().invoke_menu(name.into(), n(), n());
            }
            // `pick 720p`: the line of the open menu that starts with it.
            "pick" => {
                use slint::Model;
                let p = a.ui.global::<crate::ui::Popup>();
                match p.get_items().iter().position(|i| i.text.starts_with(arg)) {
                    Some(n) => {
                        p.set_open(false);
                        p.invoke_chosen(n as i32);
                    }
                    None => println!("never in the menu: {arg}"),
                }
            }
            // `dl delete 7`: a button of the downloads page.
            "dl" => {
                let (what, id) = arg.split_once(' ').unwrap_or((arg, "*"));
                a.ui.global::<crate::ui::Dl>().invoke_act(what.into(), id.into());
            }
            // `answer 1234 1234`: fills the open question in and agrees.
            "answer" => {
                let q = a.ui.global::<crate::ui::Ask>();
                let (one, two) = arg.split_once(' ').unwrap_or((arg, ""));
                if !one.is_empty() {
                    q.set_value(one.into());
                    q.set_value_2(two.into());
                }
                a.answered(true);
            }
            // `setting import`: a button of the settings pages. `links FILE`: the bulk page's list.
            "setting" => a.ui.global::<crate::ui::Setup>().invoke_press(arg.into()),
            "links" => a.bulk_with(&std::fs::read_to_string(arg).unwrap_or_default()),
            "backup" => a.write_backup(arg.into()),
            "restore" => a.read_backup(arg.into()),
            "seek" => a.seek_part(arg.parse().unwrap_or(0.0), true),
            // `small toggle`: a button of the small window. `smallshot a.png`: its picture.
            "small" => match a.mini_window() {
                Some(m) => m.invoke_run(arg.into()),
                None => println!("never opened: the small window"),
            },
            "smallshot" => match a.mini_window() {
                Some(m) => shot(m.window(), arg),
                None => println!("never opened: the small window"),
            },
            "minimise" => a.ui.window().set_minimized(arg != "0"),
            // One setting as it stands in settings.json: `set accent "ROSE"`.
            "set" => {
                let (key, value) = arg.split_once(' ').unwrap_or((arg, ""));
                let mut all = serde_json::to_value(a.settings.get()).unwrap_or_default();
                all[key] = serde_json::from_str(value).unwrap_or_else(|_| value.into());
                match serde_json::from_value(all) {
                    Ok(new) => {
                        a.settings.update(|s| *s = new);
                        let s = a.settings.get();
                        crate::text::set_language(&s.language);
                        a.apply_theme(&s);
                    }
                    Err(e) => println!("never set: {e}"),
                }
            }
            "go" => {
                let (page, rest) = arg.split_once(' ').unwrap_or((arg, ""));
                a.go(page, rest);
            }
            // Waits (20 s at most) until what `say` tells contains the words: `until player playing=true`.
            "until" => {
                let (what, words) = arg.split_once(' ').unwrap_or((arg, ""));
                if !a.tell(what).contains(words) && tries < 200 {
                    slint::Timer::single_shot(Duration::from_millis(100), move || next(steps, i, tries + 1));
                    return;
                }
                if tries >= 200 {
                    println!("never came: {arg}; {}", a.tell(what));
                }
            }
            "key" => a.press(arg),
            "type" => arg.chars().for_each(|c| a.send_key(&c.to_string())),
            "click" | "move" | "right" | "double" | "press" | "lift" => a.mouse(what, arg),
            "size" => a.resize(arg),
            "say" => println!("{arg}: {}", a.tell(arg)),
            "quit" => {
                let _ = slint::quit_event_loop();
            }
            other => eprintln!("unknown step {other}"),
        }
    }
    slint::Timer::single_shot(Duration::from_millis(pause), move || next(steps, i + 1, 0));
}

fn shot(w: &slint::Window, path: &str) {
    match w.take_snapshot() {
        Ok(b) => {
            let img = image::RgbaImage::from_raw(b.width(), b.height(), b.as_bytes().to_vec());
            if let Some(Err(e)) = img.map(|i| image::DynamicImage::ImageRgba8(i).into_rgb8().save(path)) {
                eprintln!("snapshot: {e}");
            }
        }
        Err(e) => eprintln!("snapshot: {e}"),
    }
}

/// Whether a script drives the app.
pub fn scripted() -> bool {
    static YES: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("QT_STEPS").is_some());
    *YES
}
