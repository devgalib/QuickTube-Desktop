//! Every kind of output, made by the real ffmpeg from small made-up videos and checked with ffprobe.
mod common;
use common::*;
use qt_extract::Found;
use qt_model::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

/// 12 seconds of test picture and tone, made once.
fn sources() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("media-sources-1");
        if dir.join("ready").exists() {
            return dir;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let picture = ["-f", "lavfi", "-i", "testsrc2=s=320x180:r=25:d=12"];
        let tone = |f: &str| ["-f".to_string(), "lavfi".into(), "-i".into(), format!("sine=f={f}:d=12:r=48000")];
        let make = |args: Vec<String>| {
            let ok = Command::new("ffmpeg")
                .current_dir(&dir)
                .args(["-y", "-v", "error"])
                .args(&args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "{args:?}");
        };
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Fedora's ffmpeg has the one, everyone else's the other.
        let has = Command::new("ffmpeg").args(["-v", "error", "-encoders"]).output().unwrap().stdout;
        let x264 = String::from_utf8_lossy(&has).contains(" libx264 ");
        let h264 = ["-c:v", if x264 { "libx264" } else { "libopenh264" }, "-b:v", "300k", "-g", "25"];
        make([s(&picture), s(&h264), s(&["v.mp4"])].concat());
        make([tone("440").to_vec(), s(&["-c:a", "aac", "-b:a", "96k", "a.m4a"])].concat());
        make([tone("880").to_vec(), s(&["-c:a", "aac", "-b:a", "96k", "b.m4a"])].concat());
        make([tone("440").to_vec(), s(&["-c:a", "libopus", "a.webm"])].concat());
        make(
            [
                s(&picture),
                s(&["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-b:v", "200k", "v.webm"]),
            ]
            .concat(),
        );
        make(s(&["-i", "v.mp4", "-i", "a.m4a", "-c", "copy", "va.mp4"]));
        make(s(&["-i", "va.mp4", "-c", "copy", "-hls_time", "2", "-hls_list_size", "0", "ts.m3u8"]));
        make(s(&[
            "-i",
            "va.mp4",
            "-c",
            "copy",
            "-hls_time",
            "2",
            "-hls_list_size",
            "0",
            "-hls_segment_type",
            "fmp4",
            "-hls_fmp4_init_filename",
            "fi.mp4",
            "-hls_segment_filename",
            "f%d.m4s",
            "f.m3u8",
        ]));
        std::fs::write(dir.join("k.bin"), b"0123456789abcdef").unwrap();
        std::fs::write(dir.join("k.info"), "k.bin\nk.bin\n").unwrap();
        make(s(&[
            "-i",
            "va.mp4",
            "-c",
            "copy",
            "-hls_time",
            "2",
            "-hls_list_size",
            "0",
            "-hls_key_info_file",
            "k.info",
            "-hls_segment_filename",
            "e%d.ts",
            "e.m3u8",
        ]));
        for (n, size) in [(0, "300x500"), (1, "500x300"), (2, "400x400")] {
            make(s(&["-f", "lavfi", "-i", &format!("color=c=red:s={size}"), "-frames:v", "1", &format!("p{n}.jpg")]));
        }
        std::fs::write(dir.join("ready"), "").unwrap();
        dir
    })
}

struct Probe(serde_json::Value);
impl Probe {
    fn of(file: &str) -> Self {
        let o = Command::new("ffprobe")
            .args(["-v", "error", "-show_streams", "-show_format", "-of", "json", file])
            .output()
            .unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
        // Every packet can be decoded.
        let d = Command::new("ffmpeg")
            .args(["-v", "error", "-xerror", "-i", file, "-map", "0:v?", "-map", "0:a?", "-f", "null", "-"])
            .output()
            .unwrap();
        assert!(d.status.success(), "{}", String::from_utf8_lossy(&d.stderr));
        Self(serde_json::from_slice(&o.stdout).unwrap())
    }
    /// "h264 aac aac mov_text", covers left out.
    fn codecs(&self) -> String {
        let l = self.0["streams"].as_array().unwrap().iter().filter(|s| s["disposition"]["attached_pic"] != 1);
        l.map(|s| s["codec_name"].as_str().unwrap()).collect::<Vec<_>>().join(" ")
    }
    fn cover(&self) -> bool {
        self.0["streams"].as_array().unwrap().iter().any(|s| s["disposition"]["attached_pic"] == 1)
    }
    fn seconds(&self) -> f64 {
        self.0["format"]["duration"].as_str().map_or(0.0, |d| d.parse().unwrap())
    }
    fn tag(&self, k: &str) -> String {
        let of = |t: &serde_json::Value| {
            t["tags"].as_object().and_then(|t| {
                t.iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(k))
                    .map(|(_, v)| v.as_str().unwrap_or_default().to_string())
            })
        };
        of(&self.0["format"]).or_else(|| of(&self.0["streams"][0])).unwrap_or_default()
    }
    fn languages(&self) -> Vec<String> {
        self.0["streams"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["codec_type"] != "video")
            .map(|s| s["tags"]["language"].as_str().unwrap_or("-").to_string())
            .collect()
    }
}

struct Set {
    b: Bench,
    s: Server,
    _dir: tempfile::TempDir,
}
impl Set {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let s = Server::start().await;
        let src = tokio::task::spawn_blocking(sources).await.unwrap();
        for e in std::fs::read_dir(src).unwrap().flatten() {
            s.put(
                &e.file_name().to_string_lossy(),
                File { data: Arc::new(std::fs::read(e.path()).unwrap()), ..Default::default() },
            );
        }
        Self { b: bench(dir.path(), is_online), s, _dir: dir }
    }
    fn req(&self, ext: &str, url: &str, audio: Option<&str>) -> DownloadRequest {
        let mime = qt_download::library::mime_of(&format!("x.{ext}")).unwrap();
        DownloadRequest {
            title: "Some One - A Song".into(),
            url: self.s.url(url),
            audio_url: audio.map(|a| self.s.url(a)),
            ext: ext.into(),
            mime_type: mime.into(),
            duration_sec: 12,
            thumbnail: Some(self.s.url("p1.jpg")),
            quality: Some(if mime.starts_with("audio") {
                format!("{} 128K", ext.to_uppercase())
            } else {
                "180p".into()
            }),
            headers: vec![("Cookie".into(), "id=secret".into())],
            ..Default::default()
        }
    }
    async fn get(&self, r: DownloadRequest) -> (DownloadTask, Probe) {
        let id = self.b.engine.enqueue(&r).unwrap();
        let t = self.b.done(id).await;
        let p = Probe::of(&t.file_path);
        assert_eq!(std::fs::metadata(&t.file_path).unwrap().len() as i64, t.total_bytes);
        (t, p)
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.35
}

#[tokio::test(flavor = "multi_thread")]
async fn picture_and_sound_become_one_file() {
    let x = Set::new().await;
    for (ext, v, a, want) in [
        ("mp4", "v.mp4", Some("a.m4a"), "h264 aac"),
        ("mp4", "va.mp4", None, "h264 aac"),
        ("mp4", "v.mp4", Some("a.webm"), "h264 opus"),
        ("webm", "v.webm", Some("a.webm"), "vp9 opus"),
        // WebM can't hold AAC: converted.
        ("webm", "v.webm", Some("a.m4a"), "vp9 opus"),
        ("mkv", "v.webm", Some("a.m4a"), "vp9 aac"),
        // No sound at all is fine.
        ("mp4", "v.mp4", None, "h264"),
    ] {
        let (_, p) = x.get(x.req(ext, v, a)).await;
        assert_eq!(p.codecs(), want);
        assert!(near(p.seconds(), 12.0), "{}", p.seconds());
        assert_eq!((p.tag("title").as_str(), p.tag("artist").as_str()), ("A Song", "Some One"), "{ext}");
        assert!(p.tag("comment").contains("edureminder"), "{ext}: {:?}", p.0["format"]["tags"]);
    }
    assert!(x.s.log.lock().unwrap().iter().filter(|r| !r.0.ends_with(".jpg")).all(|r| r.2 == "id=secret"));
    // The thumbnail's server isn't sent the site's cookies.
    assert!(x.s.log.lock().unwrap().iter().filter(|r| r.0.ends_with(".jpg")).all(|r| r.2.is_empty()));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_sound_format() {
    let x = Set::new().await;
    for (ext, src, extract, want, cover) in [
        ("m4a", "a.m4a", false, "aac", true),
        ("webm", "a.webm", false, "opus", false),
        ("mp3", "a.m4a", false, "mp3", true),
        ("aac", "a.m4a", false, "aac", true),
        ("opus", "a.webm", false, "opus", true),
        ("ogg", "a.webm", false, "opus", true),
        ("flac", "a.m4a", false, "flac", true),
        ("wav", "a.m4a", false, "pcm_s16le", true),
        ("mp3", "va.mp4", true, "mp3", true),
        ("m4a", "va.mp4", true, "aac", true),
    ] {
        let mut r = x.req(ext, src, None);
        r.extract_audio = extract;
        if ext == "webm" {
            r.mime_type = "audio/webm".into();
        }
        let (_, p) = x.get(r).await;
        assert_eq!(p.codecs(), want, "{ext}");
        assert!(near(p.seconds(), 12.0) || ext == "aac", "{ext} {}", p.seconds());
        assert_eq!(p.cover(), cover, "{ext} cover");
        if ext != "aac" {
            assert_eq!((p.tag("title").as_str(), p.tag("artist").as_str()), ("A Song", "Some One"), "{ext}");
        }
        if ext == "mp3" {
            let rate: i64 = p.0["streams"][0]["bit_rate"].as_str().unwrap().parse().unwrap();
            assert_eq!(rate, 128_000);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_in_pieces() {
    let x = Set::new().await;
    for list in ["ts.m3u8", "f.m3u8", "e.m3u8"] {
        let (_, p) = x.get(DownloadRequest { protocol: StreamProtocol::Hls, ..x.req("mp4", list, None) }).await;
        assert_eq!(p.codecs(), "h264 aac", "{list}");
        assert!(near(p.seconds(), 12.0), "{list} {}", p.seconds());
    }
    let (_, p) = x
        .get(DownloadRequest { protocol: StreamProtocol::Hls, extract_audio: true, ..x.req("mp3", "ts.m3u8", None) })
        .await;
    assert_eq!(p.codecs(), "mp3");
    // Picture as a stream, sound as another.
    let (_, p) =
        x.get(DownloadRequest { protocol: StreamProtocol::Hls, ..x.req("mp4", "ts.m3u8", Some("f.m3u8")) }).await;
    assert_eq!(p.codecs(), "h264 aac");
    // A stream still running, and one that needs a licence.
    let text = String::from_utf8(std::fs::read(sources().join("ts.m3u8")).unwrap()).unwrap();
    x.s.put("live.m3u8", File { data: Arc::new(text.replace("#EXT-X-ENDLIST", "").into()), ..Default::default() });
    x.s.put(
        "drm.m3u8",
        File {
            data: Arc::new(text.replacen("#EXTINF", "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n#EXTINF", 1).into()),
            ..Default::default()
        },
    );
    for (list, want) in [("live.m3u8", "Live streams can't be downloaded"), ("drm.m3u8", "Protected video (DRM)")] {
        let id =
            x.b.engine.enqueue(&DownloadRequest { protocol: StreamProtocol::Hls, ..x.req("mp4", list, None) }).unwrap();
        assert_eq!(x.b.end(id).await.error.as_deref(), Some(want));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_part() {
    let x = Set::new().await;
    let cut = |r| qt_download::choices::cut(r, 4_000, 9_000);
    // The picture can only start at a key frame, one each second here.
    let (t, p) = x.get(cut(x.req("mp4", "v.mp4", Some("a.m4a")))).await;
    assert_eq!((p.codecs().as_str(), t.title.as_str()), ("h264 aac", "Some One - A Song (cut 4s-9s)"));
    assert!((4.9..6.2).contains(&p.seconds()), "{}", p.seconds());
    let (_, p) = x.get(cut(DownloadRequest { protocol: StreamProtocol::Hls, ..x.req("mp4", "ts.m3u8", None) })).await;
    assert!((4.9..6.2).contains(&p.seconds()), "{}", p.seconds());
    let asked = |n: &str| x.s.log.lock().unwrap().iter().any(|r| r.0 == n);
    assert!(asked("ts2.ts") && !asked("ts0.ts") && !asked("ts5.ts"), "only the pieces needed");
    let (_, p) = x.get(cut(x.req("mp3", "a.m4a", None))).await;
    assert!(p.codecs() == "mp3" && near(p.seconds(), 5.0), "{}", p.seconds());
}

#[tokio::test(flavor = "multi_thread")]
async fn languages_captions_and_thumbnail_inside() {
    let x = Set::new().await;
    let page = "https://www.youtube.com/watch?v=H3Kzh6RrnMc";
    let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello\n\n00:00:05.000 --> 00:00:07.000\nBye\n";
    x.s.put("en.vtt", File { data: Arc::new(vtt.into()), ..Default::default() });
    let track =
        SubtitleTrack { language: "en".into(), label: "English".into(), url: x.s.url("en.vtt"), auto_generated: false };
    x.b.pages.0.lock().unwrap().insert(page.into(), Found { subtitles: vec![track], ..Default::default() });
    x.b.settings.update(|s| s.save_subtitles = true);
    let extras = DownloadExtras {
        main_language: Some("es".into()),
        audio: vec![ExtraAudio { url: x.s.url("b.m4a"), language: "hi".into(), label: "Hindi".into(), size_bytes: -1 }],
        save_thumbnail: true,
        embed_subtitles: true,
    };
    for (ext, v, a, want) in
        [("mp4", "v.mp4", "a.m4a", "h264 aac aac mov_text"), ("webm", "v.webm", "a.webm", "vp9 opus opus webvtt")]
    {
        let r = DownloadRequest { page_url: Some(page.into()), extras: Some(extras.clone()), ..x.req(ext, v, Some(a)) };
        let (t, p) = x.get(r).await;
        assert_eq!((p.codecs().as_str(), p.languages()), (want, ["spa", "hin", "eng"].map(String::from).to_vec()));
        let srt = std::fs::read_to_string(Path::new(&t.file_path).with_extension("en.srt")).unwrap();
        assert!(srt.contains("00:00:05,000 --> 00:00:07,000\nBye"));
        assert!(Path::new(&t.file_path).with_extension("jpg").exists());
        assert_eq!(p.cover(), ext == "mp4");
    }
    // A part's captions start with it.
    let r = DownloadRequest { page_url: Some(page.into()), ..x.req("mp4", "v.mp4", Some("a.m4a")) };
    let (t, _) = x.get(qt_download::choices::cut(r, 4_000, 9_000)).await;
    let srt = std::fs::read_to_string(Path::new(&t.file_path).with_extension("en.srt")).unwrap();
    assert_eq!(srt, "1\n00:00:01,000 --> 00:00:03,000\nBye\n\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn photos_with_music_become_a_video() {
    let x = Set::new().await;
    let r = DownloadRequest {
        images: ["p0.jpg", "p1.jpg", "p2.jpg"].map(|p| x.s.url(p)).to_vec(),
        ..x.req("mp4", "a.m4a", None)
    };
    let (_, p) = x.get(r).await;
    assert_eq!(p.codecs(), "h264 aac");
    let v = &p.0["streams"][0];
    assert_eq!((v["width"].as_i64(), v["height"].as_i64()), (Some(300), Some(500)));
    assert!(near(p.seconds(), 12.0), "{}", p.seconds());
}
