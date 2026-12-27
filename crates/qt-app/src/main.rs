#![cfg_attr(windows, windows_subsystem = "windows")]
//! QuickTube for computers.
mod actions;
mod app;
mod browser;
mod cards;
mod downloads;
mod home;
mod keys;
mod lists;
mod mini;
mod pictures;
mod plain;
mod playback;
mod popups;
mod settings;
mod sheet;
mod single;
mod smooth;
mod snapshot;
mod system;
mod text;
mod theme;
mod ui;
mod usage;
mod video;

fn main() {
    let started = std::time::Instant::now();
    qt_player::memory::few_pools();
    log_to_file();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("QuickTube Desktop {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--check") {
        std::process::exit(parts_work());
    }
    let link = args.iter().find(|a| !a.starts_with('-')).cloned();
    // A second start hands its link to the window that is already open.
    let Some(only) = single::first(link.as_deref()) else { return };
    usage::watch_crashes();
    if let Err(e) = app::run(link, only, started) {
        log::error!("the window doesn't open: {e}");
        eprintln!("QuickTube Desktop can't open its window: {e}");
        std::process::exit(1);
    }
    usage::ended_well();
}

/// `--check`: whether the parts made by others can be used on this computer. 0 when they can.
fn parts_work() -> i32 {
    // The player has to start, not only load.
    let player = qt_player::library_version()
        .and_then(|v| qt_player::Mpv::start(&[("vo", "null"), ("ao", "null")], || {}).map(|_| v))
        .map_err(|e| e.to_string());
    let ffmpeg = tokio::runtime::Runtime::new()
        .map_err(|e| e.to_string())
        .and_then(|r| r.block_on(qt_download::ffmpeg::version()).ok_or_else(|| "missing or doesn't start".into()));
    let mut bad = 0;
    for (name, r) in [("player", player), ("ffmpeg", ffmpeg)] {
        match r {
            Ok(v) => println!("{name}: {v}"),
            Err(e) => {
                println!("{name}: {e}");
                bad = 1;
            }
        }
    }
    bad
}

/// A small log for bug reports: no addresses, titles, file names or cookies are ever written to it.
fn log_to_file() {
    use std::io::Write;
    use std::sync::Mutex;
    struct File(Mutex<Option<std::fs::File>>, bool);
    impl log::Log for File {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.target().starts_with("qt_") || m.target().starts_with("quicktube") || m.level() <= log::Level::Error
        }
        fn log(&self, r: &log::Record) {
            if !self.enabled(r.metadata()) {
                return;
            }
            let line = format!(
                "{} {:5} {}: {}\n",
                chrono::Local::now().format("%m-%d %H:%M:%S%.3f"),
                r.level(),
                r.target(),
                r.args()
            );
            if self.1 {
                eprint!("{line}");
            }
            if let Some(f) = self.0.lock().ok().as_mut().and_then(|f| f.as_mut()) {
                let _ = f.write_all(line.as_bytes());
            }
        }
        fn flush(&self) {}
    }
    let dir = qt_common::dirs::data();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("log.txt");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(&path, dir.join("log.old.txt"));
    }
    let file = std::fs::File::options().create(true).append(true).open(path).ok();
    let show = std::env::var_os("QT_LOG").is_some();
    if log::set_boxed_logger(Box::new(File(Mutex::new(file), show))).is_ok() {
        log::set_max_level(if show { log::LevelFilter::Debug } else { log::LevelFilter::Info });
    }
}
