//! Real playing without a window or sound. Skipped where libmpv or ffmpeg isn't installed.
use qt_player::{Media, Mpv, State, TrackKind};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn player() -> Option<Mpv> {
    let r = Mpv::start(&[("vo", "null"), ("ao", "null")], || {});
    if r.is_err() {
        eprintln!("skipped: no libmpv");
    }
    r.ok()
}
fn sample() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let of = |n: &str| dir.join(format!("{}-{n}", std::process::id()));
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::fs::write(of("c.srt"), "1\n00:00:02,000 --> 00:00:08,000\nHello there\n").unwrap();
        let run = |a: &[&str]| {
            assert!(Command::new("ffmpeg").args(["-y", "-v", "error"]).args(a).status().unwrap().success())
        };
        run(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=10", "-c:v", "mpeg4", of("v.mp4").to_str().unwrap()]);
        run(&["-f", "lavfi", "-i", "sine=d=10", "-c:a", "aac", of("a.m4a").to_str().unwrap()]);
    });
    of("v.mp4")
}
fn until(p: &Mpv, what: &str, f: impl Fn(&State) -> bool) -> State {
    let t = Instant::now();
    loop {
        let s = p.state();
        if f(&s) {
            return s;
        }
        assert!(t.elapsed() < Duration::from_secs(8), "never {what}: {s:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn picture_and_sound_from_two_files_seek_captions_and_end() {
    let Some(p) = player() else { return };
    let v = sample();
    let beside = |n: &str| v.to_str().unwrap().replace("v.mp4", n);
    p.load(&Media {
        url: v.to_str().unwrap().into(),
        audio: Some(beside("a.m4a")),
        start_ms: 3000,
        captions: vec![(beside("c.srt"), "Beside".into(), "en".into())],
        caption: Some(0),
        ..Default::default()
    });
    let s = until(&p, "playing", |s| s.playing() && s.has_video() && s.tracks.len() == 3 && s.position_ms > 3000);
    assert!((s.width, s.height) == (320, 180) && (9900..10200).contains(&s.duration_ms) && s.seekable);
    assert!(s.tracks_of(TrackKind::Audio).any(|t| t.external && t.selected));
    until(&p, "captioned from the start", |s| s.caption == "Hello there");
    p.caption_track(None);
    until(&p, "without captions at first", |s| s.caption.is_empty());
    p.add_caption(&beside("c.srt"), "Mine", "en");
    until(&p, "captioned", |s| s.caption == "Hello there");
    p.caption_track(None);
    until(&p, "without captions", |s| s.caption.is_empty());
    p.pause(true);
    until(&p, "paused", |s| s.paused);
    p.seek(6000, true);
    std::thread::sleep(Duration::from_millis(300));
    assert!((5950..6100).contains(&p.state().position_ms), "{}", p.state().position_ms);
    p.speed(2.0);
    p.volume(140);
    p.equalizer(&[3.0, 0.0, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 5.0]);
    p.seek(9500, true);
    p.pause(false);
    until(&p, "ended", |s| s.ended);
    assert_eq!((p.get("speed").as_deref(), p.get("volume").as_deref()), (Some("2.000000"), Some("140.000000")));
    assert!(p.get("af").unwrap().contains("equalizer"));
    p.toggle();
    until(&p, "playing again", |s| s.playing() && s.position_ms < 3000 && s.position_ms > 0);
    p.stop();
    until(&p, "stopped", |s| !s.active);
}

#[test]
fn a_file_that_cannot_be_played_says_so() {
    let Some(p) = player() else { return };
    p.load(&Media { url: "/nowhere/at,all=[1]%.mp4".into(), ..Default::default() });
    assert_eq!(until(&p, "failed", |s| s.error.is_some()).error.as_deref(), Some("Couldn't play this video"));
    // And the player still works afterwards.
    p.load(&Media {
        url: sample().to_str().unwrap().replace("v.mp4", "a.m4a"),
        sound_only: true,
        paused: true,
        ..Default::default()
    });
    let s = until(&p, "loaded", |s| s.loaded);
    assert!(s.paused && s.error.is_none() && !s.has_video());
}
