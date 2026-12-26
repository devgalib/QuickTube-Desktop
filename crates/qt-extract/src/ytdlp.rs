//! yt-dlp: the official standalone program, for the 1800+ sites without a reader of their own.
use crate::{facebook::without_counts, resolver::title_for};
use futures_util::StreamExt;
use qt_common::{dirs, re};
use qt_model::*;
use qt_net::{Headers, Http, header_of, json::Jx};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::{io::AsyncReadExt, io::AsyncWriteExt, process::Command, sync::Mutex};

const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
const DAY_MS: i64 = 24 * 3600 * 1000;

fn asset() -> &'static str {
    if cfg!(windows) {
        "yt-dlp.exe"
    } else if cfg!(target_os = "macos") {
        "yt-dlp_macos"
    } else if cfg!(target_arch = "aarch64") {
        "yt-dlp_linux_aarch64"
    } else {
        "yt-dlp_linux"
    }
}

/// Remembered between runs, beside the program.
#[derive(Default, Clone, PartialEq, Debug)]
struct Stamp {
    etag: String,
    checked: i64,
}

#[derive(Clone)]
pub struct YtDlp {
    http: Http,
    sessions: Option<Sessions>,
    dir: Arc<PathBuf>,
    lock: Arc<Mutex<()>>,
}

/// Gives the `Cookie` header of the site an address is on, when the user signed in there with the app's browser.
pub type Sessions = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

impl YtDlp {
    pub fn with_sessions(self, sessions: Option<Sessions>) -> Self {
        Self { sessions, ..self }
    }
    pub fn session(&self, url: &str) -> Option<String> {
        self.sessions.as_ref()?(url)
    }

    pub fn new(http: Http) -> Self {
        Self { http, sessions: None, dir: Arc::new(dirs::bin()), lock: Arc::default() }
    }

    fn own(&self) -> PathBuf {
        self.dir.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" })
    }

    /// The app's own copy, or one on PATH that really runs (a broken one is common: error pages saved as the program).
    async fn program(&self) -> Option<PathBuf> {
        let own = self.own();
        if own.is_file() {
            return Some(own);
        }
        let found = dirs::find_tool("yt-dlp")?;
        version_of(&found).await.map(|_| found)
    }

    pub async fn version(&self) -> Option<String> {
        version_of(&self.program().await?).await
    }

    fn stamp(&self) -> Stamp {
        let t = std::fs::read_to_string(self.dir.join("yt-dlp.stamp")).unwrap_or_default();
        let (checked, etag) = t.split_once(' ').unwrap_or_default();
        Stamp { etag: etag.trim().into(), checked: checked.parse().unwrap_or(0) }
    }

    fn save_stamp(&self, s: &Stamp) {
        let _ = std::fs::create_dir_all(&*self.dir);
        let _ = std::fs::write(self.dir.join("yt-dlp.stamp"), format!("{} {}", s.checked, s.etag));
    }

    /// Once a day, or at first use.
    pub async fn update_if_due(&self) {
        if self.own().is_file() && now_ms() - self.stamp().checked > DAY_MS {
            let _ = self.update().await;
        }
    }

    /// Fetches the newest release when there is one. Its published SHA-256 must match before it is ever run.
    pub async fn update(&self) -> Result<String, String> {
        let _one = self.lock.lock().await;
        let mut stamp = self.stamp();
        let own = self.own();
        let mut h = Headers::new();
        if own.is_file() && !stamp.etag.is_empty() {
            h.push(("If-None-Match".into(), stamp.etag.clone()));
        }
        let r = self.http.send(&format!("{RELEASES}{}", asset()), &h).await.map_err(|e| e.to_string())?;
        stamp.checked = now_ms();
        if r.status().as_u16() == 304 {
            self.save_stamp(&stamp);
            return version_of(&own).await.ok_or("yt-dlp doesn't start".into());
        }
        if !r.status().is_success() {
            self.save_stamp(&stamp);
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        stamp.etag = r.headers().get("etag").and_then(|e| e.to_str().ok()).unwrap_or_default().into();
        let sums = self.http.get_text(&format!("{RELEASES}SHA2-256SUMS"), &[]).await.map_err(|e| e.to_string())?;
        let want = sums
            .lines()
            .filter_map(|l| l.split_once(char::is_whitespace))
            .find(|(_, n)| n.trim().trim_start_matches('*') == asset())
            .map(|(s, _)| s.to_lowercase())
            .ok_or("The release has no checksum for this system")?;
        self.install(r, &want, &own).await?;
        self.save_stamp(&stamp);
        version_of(&own).await.ok_or("yt-dlp doesn't start on this computer".into())
    }

    /// Saves a program only when its bytes have the published checksum.
    async fn install(&self, r: qt_net::reqwest::Response, want: &str, to: &Path) -> Result<(), String> {
        std::fs::create_dir_all(&*self.dir).map_err(|e| e.to_string())?;
        let new = to.with_extension(format!("{}.new", std::process::id()));
        let result = async {
            let mut f = tokio::fs::File::create(&new).await.map_err(|e| e.to_string())?;
            let (mut sum, mut body, mut size) = (Sha256::new(), r.bytes_stream(), 0usize);
            while let Some(b) = body.next().await {
                let b = b.map_err(|e| qt_net::Error::from(e).to_string())?;
                size += b.len();
                if size > 200 * 1024 * 1024 {
                    return Err("The file is too large".to_string());
                }
                sum.update(&b);
                f.write_all(&b).await.map_err(|e| e.to_string())?;
            }
            f.sync_all().await.map_err(|e| e.to_string())?;
            let got: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if got != want { Err("The checksum doesn't match, so the file was thrown away".into()) } else { Ok(()) }
        }
        .await;
        if let Err(e) = result {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&new, to).map_err(|e| e.to_string())
    }

    /// The JavaScript engine yt-dlp needs for YouTube, fetched when there is none.
    pub async fn need_js(&self) -> Result<String, String> {
        let _one = self.lock.lock().await;
        if let Some(rt) = js_runtime() {
            return Ok(rt);
        }
        let (name, sum) = quickjs();
        let r = self.http.send(&format!("{QUICKJS}{name}"), &[]).await.map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        self.install(r, sum, &self.dir.join(if cfg!(windows) { "qjs.exe" } else { "qjs" })).await?;
        js_runtime().ok_or("The JavaScript engine doesn't start".into())
    }

    /// The information of one video. Fetches yt-dlp at first use, and a newer one when the site can't be read.
    async fn info(&self, url: &str, extra: &[(String, String)]) -> Result<Value, String> {
        if self.program().await.is_none() {
            self.update().await.map_err(|e| format!("yt-dlp couldn't be fetched: {e}"))?;
        }
        let why = match self.info_once(url, extra).await {
            Ok(v) => return Ok(v),
            Err(why) => why,
        };
        // A newer yt-dlp often knows a changed site again; it can't open what needs an account or is gone.
        let hopeless = ["sign-in", "removed", "DRM", "country"].iter().any(|k| why.contains(k));
        if hopeless || now_ms() - self.stamp().checked < 3600 * 1000 || self.update().await.is_err() {
            return Err(why);
        }
        self.info_once(url, extra).await
    }

    async fn info_once(&self, url: &str, extra: &[(String, String)]) -> Result<Value, String> {
        let mut args: Vec<String> = ["--dump-single-json", "--no-playlist"].map(Into::into).into();
        if let Some(ua) = header_of(extra, "User-Agent") {
            args.extend(["--user-agent".into(), ua.into()]);
        }
        if let Some(r) = header_of(extra, "Referer") {
            args.extend(["--referer".into(), r.into()]);
        }
        let v: Value = serde_json::from_str(&self.run(args, url, header_of(extra, "Cookie")).await?)
            .map_err(|_| NOTHING.to_string())?;
        Ok(v)
    }

    async fn run(&self, mut args: Vec<String>, url: &str, cookie: Option<&str>) -> Result<String, String> {
        if !qt_common::urls::is_web_link(url) {
            return Err("This isn't a web link".into());
        }
        args.extend(["--no-warnings", "--socket-timeout", "20"].map(Into::into));
        if let Some(rt) = js_runtime() {
            args.extend(["--js-runtimes".into(), rt]);
        }
        let program = self.program().await.ok_or("yt-dlp isn't there yet")?;
        let ask = async |cookie: Option<&str>| {
            // Cookies go through a private file: other users can read a program's arguments.
            let jar = cookie.and_then(|c| cookie_file(c, url));
            let mut args = args.clone();
            if let Some(j) = &jar {
                args.extend(["--cookies".into(), j.path().to_string_lossy().into_owned()]);
            }
            args.extend(["--".into(), url.into()]);
            output(&program, &args, Duration::from_secs(90)).await
        };
        let own = if cookie.is_none() { self.session(url) } else { None };
        // YouTube works without an account; one is used only for a video that asks for it.
        if own.is_some() && qt_youtube::is_youtube(url) {
            let first = ask(None).await;
            return match &first {
                Err(why) if why.contains("sign-in") => ask(own.as_deref()).await,
                _ => first,
            };
        }
        ask(cookie.or(own.as_deref())).await
    }

    pub async fn extract(&self, url: &str, extra: &[(String, String)]) -> Result<ExtractedPage, String> {
        self.extract_all(url, extra).await?.into_iter().next().ok_or(NOTHING.into())
    }

    /// Every video of a post, in its order; never empty.
    pub async fn extract_all(&self, url: &str, extra: &[(String, String)]) -> Result<Vec<ExtractedPage>, String> {
        let v = self.info(url, extra).await?;
        let entries = v.list("entries");
        let pages: Vec<_> = if entries.is_empty() {
            to_page(&v).into_iter().collect()
        } else {
            entries.iter().filter_map(to_page).collect()
        };
        if pages.is_empty() { Err(NOTHING.into()) } else { Ok(pages) }
    }

    /// The posts of a profile, or the entries of a playlist.
    pub async fn list(
        &self,
        url: &str,
        cookie: Option<&str>,
        max: usize,
    ) -> Result<(Option<String>, Vec<MediaItem>), String> {
        if self.program().await.is_none() {
            self.update().await?;
        }
        let args = ["--dump-single-json", "--flat-playlist", "--playlist-end", &max.to_string()].map(Into::into).into();
        let v: Value = serde_json::from_str(&self.run(args, url, cookie).await?).map_err(|_| NOTHING.to_string())?;
        let items = v
            .list("entries")
            .iter()
            .filter_map(|e| {
                let url =
                    e.text("webpage_url").or_else(|| e.text("url")).filter(|u| qt_common::urls::is_web_link(u))?;
                Some(MediaItem {
                    title: e.text("title").unwrap_or_else(|| title_of_address(&url)),
                    thumbnail: e.text("thumbnail").or_else(|| e.list("thumbnails").last()?.text("url")),
                    uploader: e.text("uploader").or_else(|| e.text("channel")).unwrap_or_default(),
                    duration_sec: e.num("duration").map_or(-1, |d| d as i64),
                    view_count: e.int("view_count").unwrap_or(-1),
                    url,
                    ..Default::default()
                })
            })
            .collect();
        Ok((v.text("title"), items))
    }
}

impl qt_youtube::StreamHelper for YtDlp {
    fn streams<'a>(&'a self, url: &'a str) -> futures_util::future::BoxFuture<'a, Result<(Value, String), String>> {
        Box::pin(async move {
            self.need_js().await?;
            let v = self.info(url, &[]).await?;
            let info = v.list("entries").iter().find(|e| e.is_object()).cloned().unwrap_or(v);
            let ua = info.list("formats").iter().find_map(|f| f.text("http_headers/User-Agent"));
            let v = to_player(&info);
            // YouTube opens the plain addresses a few seconds after giving them out.
            let from = info.list("formats").iter().filter(|f| f.text("protocol").as_deref() == Some("https"));
            let wait = from.filter_map(|f| f.int("available_at")).max().unwrap_or(0) * 1000 - now_ms();
            if wait > 0 {
                tokio::time::sleep(Duration::from_millis(wait.min(10_000) as u64)).await;
            }
            Ok((v, ua.unwrap_or(qt_net::DESKTOP_UA.into())))
        })
    }
}

/// yt-dlp's facts about a YouTube video in the shape of YouTube's own player answer.
fn to_player(info: &Value) -> Value {
    let codec = |f: &Value, k: &str| f.text(k).filter(|c| c != "none");
    let mut formats = Vec::new();
    for f in info.list("formats") {
        let id = f.text("format_id").unwrap_or_default();
        let (video, audio) = (codec(f, "vcodec"), codec(f, "acodec"));
        // "-drc" is the same sound with its loud parts lowered.
        if f.text("protocol").as_deref() != Some("https")
            || id.contains("drc")
            || video.is_none() && audio.is_none()
            || f.flag("has_drm")
        {
            continue;
        }
        let Ok(itag) = id.split('-').next().unwrap_or_default().parse::<i64>() else { continue };
        let container = if f.text("ext").as_deref() == Some("webm") { "webm" } else { "mp4" };
        let codecs = [video.clone(), audio].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let mut o = serde_json::json!({
            "itag": itag,
            "url": f.at("url"),
            "mimeType": format!("{}/{container}; codecs=\"{codecs}\"", if video.is_some() { "video" } else { "audio" }),
            "bitrate": f.num("tbr").unwrap_or(0.0) as i64 * 1000,
        });
        for (to, from) in [("width", "width"), ("height", "height"), ("fps", "fps"), ("contentLength", "filesize")] {
            if let Some(n) = f.num(from) {
                o[to] = (n as i64).into();
            }
        }
        if video.is_none()
            && let Some(l) = f.text("language")
        {
            let name = f.text("format_note").unwrap_or_default();
            let original = f.int("language_preference").is_some_and(|p| p >= 10);
            let kind = if original {
                "4"
            } else if name.contains("descriptive") {
                "2"
            } else {
                "3"
            };
            let name = name.split(',').next().unwrap_or_default().replace(" (default)", "");
            o["audioTrack"] =
                serde_json::json!({"id": format!("{l}.{kind}"), "displayName": name, "audioIsDefault": original});
        }
        formats.push(o);
    }
    let mut captions = Vec::new();
    for (key, auto) in [("subtitles", false), ("automatic_captions", true)] {
        for (lang, list) in info.at(key).as_object().into_iter().flatten() {
            // Automatic captions come in 150 machine translations: only the spoken language's own.
            let plain = lang.strip_suffix("-orig");
            if auto && plain.is_none() {
                continue;
            }
            let Some(t) = list.as_array().and_then(|l| {
                l.iter().find(|t| {
                    t.text("ext").as_deref() == Some("vtt") && !t.text("url").is_some_and(|u| u.contains("/hls_"))
                })
            }) else {
                continue;
            };
            captions.push(serde_json::json!({"baseUrl": t.at("url"), "languageCode": plain.unwrap_or(lang),
                "name": {"simpleText": t.text("name").unwrap_or(lang.clone())}, "kind": if auto { "asr" } else { "" }}));
        }
    }
    serde_json::json!({
        "videoDetails": {
            "title": info.at("title"), "author": info.at("channel"), "channelId": info.at("channel_id"),
            "viewCount": info.at("view_count"), "lengthSeconds": info.at("duration"), "isLive": info.flag("is_live"),
            "shortDescription": info.at("description"),
        },
        "streamingData": {"adaptiveFormats": formats},
        "captions": {"playerCaptionsTracklistRenderer": {"captionTracks": captions}},
    })
}

/// Some lists give only addresses: "/band/world-on-fire" → "world on fire".
fn title_of_address(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    path.rsplit('/').next().unwrap_or_default().replace(['-', '_'], " ").trim().to_string()
}

async fn version_of(program: &Path) -> Option<String> {
    let v = output(program, &["--version".into()], Duration::from_secs(20)).await.ok()?;
    let v = v.trim().to_string();
    re!(r"^\d{4}\.\d{2}").is_match(&v).then_some(v)
}

/// A small JavaScript engine, fetched when the computer has none. A fixed version with the checksums its release
/// publishes.
const QUICKJS: &str = "https://github.com/quickjs-ng/quickjs/releases/download/v0.19.0/";
fn quickjs() -> (&'static str, &'static str) {
    if cfg!(windows) {
        ("qjs-windows-x86_64.exe", "b1315b129faab4fd7fa466946289f33446917476e86cbb5ad523124318e6628c")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        ("qjs-darwin-arm64", "7d5cb645b74e3c3f69b5b3b1c0467851d8d6e597c6edff12f60492a5af09e662")
    } else if cfg!(target_os = "macos") {
        ("qjs-darwin-x86_64", "e1238931b00aa6957cd47d87708d01004c316be42e35bc973e54b519f75ea0a1")
    } else if cfg!(target_arch = "aarch64") {
        ("qjs-linux-aarch64", "c2169b136a273bd2663285eced4f6a192ed2d1786bc29e3e24b723dbd4ddbf12")
    } else {
        ("qjs-linux-x86_64", "a3ccc5e977de30b9441a9100fa07479f2e307330d9df6cd62dec0ea7e14393cb")
    }
}

/// yt-dlp needs one for YouTube: "name:path" of the first found, fastest first.
pub fn js_runtime() -> Option<String> {
    [("deno", "deno"), ("node", "node"), ("bun", "bun"), ("quickjs", "qjs")]
        .into_iter()
        .find_map(|(name, exe)| dirs::find_tool(exe).map(|p| format!("{name}:{}", p.display())))
}

/// Cookies in yt-dlp's file format, only for the link's own site.
fn cookie_file(cookie: &str, url: &str) -> Option<tempfile::NamedTempFile> {
    use std::io::Write;
    let host = qt_common::urls::host(url)?;
    let site: Vec<&str> = host.rsplitn(3, '.').take(2).collect();
    let domain = site.into_iter().rev().collect::<Vec<_>>().join(".");
    let mut f = tempfile::NamedTempFile::new().ok()?;
    writeln!(f, "# Netscape HTTP Cookie File").ok()?;
    for (k, v) in cookie.split(';').filter_map(|c| c.trim().split_once('=')) {
        if !format!("{k}{v}").contains(['\t', '\n', '\r']) {
            writeln!(f, ".{domain}\tTRUE\t/\tTRUE\t{}\t{k}\t{v}", now_ms() / 1000 + 86400).ok()?;
        }
    }
    Some(f)
}

const NOTHING: &str = "No video found";

/// What a program printed, or why not. It is stopped when it takes too long or the caller goes away.
async fn output(program: &Path, args: &[String], limit: Duration) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let mut child = cmd.spawn().map_err(|_| "yt-dlp doesn't start")?;
    let (Some(mut out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else { return Err(NOTHING.into()) };
    let work = async {
        let (mut text, mut problem) = (Vec::new(), Vec::new());
        let (a, _) = tokio::join!(out.read_to_end(&mut text), err.read_to_end(&mut problem));
        let ok = a.is_ok() && child.wait().await.is_ok_and(|s| s.success());
        if ok && text.len() < 100 << 20 {
            return Ok(String::from_utf8_lossy(&text).into_owned());
        }
        let why = problem_of(&String::from_utf8_lossy(&problem));
        log::info!("yt-dlp: {why}");
        Err(why.to_string())
    };
    tokio::time::timeout(limit, work).await.unwrap_or(Err("The site took too long to answer".into()))
}

/// yt-dlp's error in the app's words. Its own text can hold the address, so it is never logged.
fn problem_of(text: &str) -> &'static str {
    let t = text.lines().filter(|l| l.starts_with("ERROR")).collect::<Vec<_>>().join(" ").to_lowercase();
    let t = re!(r"https?://\S+").replace_all(&t, "");
    let has = |w: &[&str]| w.iter().any(|w| t.contains(w));
    match () {
        _ if has(&["drm"]) => "Protected video (DRM)",
        _ if has(&["not available in your", "geo restrict", "geo-restrict", "your country"]) => {
            "Not available in your country"
        }
        _ if has(&[
            "private",
            "removed",
            "deleted",
            "no longer available",
            "does not exist",
            "404",
            "video unavailable",
        ]) =>
        {
            "This video was removed or is private"
        }
        _ if has(&["log in", "login", "sign in", "logged-in", "authentication", "cookies", "account"]) => {
            "Needs sign-in on this site"
        }
        _ if has(&["429", "too many requests"]) => "The site asks to wait a while (429)",
        _ if has(&["resolve", "connection", "network", "timed out", "unreachable"]) => "The site couldn't be reached",
        _ if has(&["403", "forbidden"]) => "The site refused this app (403)",
        _ => NOTHING,
    }
}

// ---- yt-dlp's formats → choices ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Video {
    H264,
    Unknown,
    H265,
    Av1,
    Vp9,
    Other,
}
fn video(codec: Option<&str>) -> Video {
    let Some(c) = codec.map(str::to_lowercase) else { return Video::Unknown };
    match qt_youtube::codec_name(&c) {
        "H.264" => Video::H264,
        "HEVC" => Video::H265,
        "AV1" => Video::Av1,
        "VP9" | "VP8" => Video::Vp9,
        _ => Video::Other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Audio {
    Aac,
    Opus,
    Unknown,
    Other,
}
fn audio(codec: Option<&str>, ext: &str) -> Audio {
    match (codec.map(qt_youtube::codec_name), ext) {
        (None, "m4a") | (Some("AAC"), _) => Audio::Aac,
        (None, "webm") | (Some("Opus" | "Vorbis"), _) => Audio::Opus,
        (None, _) => Audio::Unknown,
        _ => Audio::Other,
    }
}

#[derive(Debug, Clone)]
struct F {
    url: String,
    ext: String,
    width: i32,
    height: i32,
    fps: i32,
    has_v: bool,
    has_a: bool,
    proto: StreamProtocol,
    size: i64,
    abr: f64,
    tbr: f64,
    note: Option<String>,
    vcodec: Option<String>,
    acodec: Option<String>,
    id: Option<String>,
    quality: f64,
}

pub fn to_page(info: &Value) -> Option<ExtractedPage> {
    let id = info.text("id").unwrap_or("video".into());
    let title = without_counts(&info.text("title").unwrap_or_else(|| id.clone()));
    let title = if title.trim().is_empty() { id } else { title };
    let duration = info.num("duration");
    let one = [info.clone()];
    let formats = if info.list("formats").is_empty() { &one[..] } else { info.list("formats") };
    let codec = |f: &Value, k: &str| f.text(k).filter(|c| c != "none");
    let fs: Vec<F> = formats
        .iter()
        .filter_map(|f| {
            let p = f.text("protocol").unwrap_or_default();
            let proto = match () {
                _ if p.starts_with("http") && !p.contains("dash") => StreamProtocol::Http,
                _ if p.starts_with("m3u8") => StreamProtocol::Hls,
                _ => return None,
            };
            let ext = f.text("ext").unwrap_or("mp4".into());
            if ext == "mhtml" || f.flag("has_drm") {
                return None;
            }
            let (vcodec, acodec) = (codec(f, "vcodec"), codec(f, "acodec"));
            let none = f.text("vcodec").is_none() && f.text("acodec").is_none();
            let kbps = f.num("tbr").or(f.num("vbr")).or(f.num("abr"));
            Some(F {
                url: f.text("url")?,
                width: f.num("width").unwrap_or(0.0) as i32,
                height: f.num("height").unwrap_or(0.0) as i32,
                fps: f.num("fps").unwrap_or(0.0) as i32,
                // No codec named at all: a video file means picture and sound.
                has_v: vcodec.is_some()
                    || vcodec.is_none()
                        && acodec.is_none()
                        && (f.num("height").is_some()
                            || none && ["mp4", "webm", "mov", "flv", "3gp", "mkv", "m4v"].contains(&ext.as_str())),
                has_a: acodec.is_some() || vcodec.is_none() && acodec.is_none(),
                proto,
                size: f
                    .int("filesize")
                    .or(f.int("filesize_approx"))
                    .or_else(|| Some((kbps? * 125.0 * duration?) as i64))
                    .unwrap_or(-1),
                abr: f.num("abr").unwrap_or(0.0),
                tbr: f.num("tbr").unwrap_or(0.0),
                note: f.text("format_note"),
                vcodec,
                acodec,
                id: f.text("format_id"),
                quality: f.num("quality").unwrap_or(0.0),
                ext,
            })
        })
        .collect();
    let mut options = Vec::new();
    let mut sounds: Vec<&F> = fs.iter().filter(|f| f.has_a && !f.has_v).collect();
    sounds.sort_by(|a, b| b.abr.total_cmp(&a.abr));
    // Sound that fits beside a video in the given container.
    let sound_for = |proto: StreamProtocol, webm: bool| {
        sounds.iter().copied().find(|a| {
            a.proto == proto
                && match audio(a.acodec.as_deref(), &a.ext) {
                    Audio::Aac => !webm,
                    Audio::Opus => webm,
                    Audio::Unknown => !webm && (a.ext == "m4a" || a.ext == "mp4" || proto == StreamProtocol::Hls),
                    Audio::Other => false,
                }
        })
    };
    let mut seen = Vec::new();
    for a in &sounds {
        let key = (a.ext.clone(), (a.abr / 8.0) as i32);
        if seen.contains(&key) || seen.len() == 8 {
            continue;
        }
        seen.push(key);
        let name = if a.ext == "m4a" { "M4A".into() } else { a.ext.to_uppercase() };
        options.push(DownloadOption {
            id: format!("ya{}", seen.len() - 1),
            kind: FormatKind::Audio,
            title: if a.abr > 0.0 { format!("{name} ({}K)", a.abr as i32) } else { name },
            info: "Audio".into(),
            ext: if a.proto == StreamProtocol::Hls { "m4a".into() } else { a.ext.clone() },
            mime_type: match a.ext.as_str() {
                "mp3" => "audio/mpeg",
                "webm" => "audio/webm",
                "ogg" | "opus" => "audio/ogg",
                _ => "audio/mp4",
            }
            .into(),
            url: a.url.clone(),
            size_bytes: a.size,
            bitrate: a.abr as i32,
            protocol: a.proto,
            codec: a.acodec.as_deref().map(qt_youtube::codec_name).unwrap_or("").into(),
            ..Default::default()
        });
    }

    // One choice per height: a file with sound, else video + sound. Files of unknown height can't be compared, so each
    // one that has its own sound is offered.
    let mut groups: Vec<(String, Vec<&F>)> = Vec::new();
    for f in fs.iter().filter(|f| f.has_v) {
        let key = if f.height > 0 || !f.has_a {
            format!("h{}", f.height)
        } else {
            format!("x{}", f.id.as_ref().unwrap_or(&f.url))
        };
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(f),
            None => groups.push((key, vec![f])),
        }
    }
    let mut videos: Vec<(&F, Option<&F>)> = Vec::new();
    for (_, list) in &groups {
        let mut whole: Vec<&F> =
            list.iter().copied().filter(|f| f.has_a && video(f.vcodec.as_deref()) != Video::Other).collect();
        whole.sort_by(|a, b| {
            let k = |f: &F| (f.proto != StreamProtocol::Http, f.ext != "mp4", video(f.vcodec.as_deref()));
            k(a).cmp(&k(b)).then(b.tbr.total_cmp(&a.tbr))
        });
        if let Some(f) = whole.first() {
            videos.push((f, None));
            continue;
        }
        let mut silent: Vec<&F> = list
            .iter()
            .copied()
            .filter(|f| {
                !f.has_a
                    && video(f.vcodec.as_deref()) != Video::Other
                    && (["mp4", "webm"].contains(&f.ext.as_str()) || f.proto == StreamProtocol::Hls)
            })
            .collect();
        silent
            .sort_by(|a, b| video(a.vcodec.as_deref()).cmp(&video(b.vcodec.as_deref())).then(b.tbr.total_cmp(&a.tbr)));
        let pair = silent.iter().find_map(|v| {
            let vp9 = video(v.vcodec.as_deref()) == Video::Vp9;
            sound_for(v.proto, false).or_else(|| sound_for(v.proto, true).filter(|_| vp9)).map(|a| (*v, Some(a)))
        });
        videos.extend(pair);
    }
    videos.sort_by(|a, b| a.0.height.cmp(&b.0.height).then(a.0.quality.total_cmp(&b.0.quality)));
    let name = |f: &F| f.note.clone().or(f.id.clone()).unwrap_or_default().to_lowercase();
    // Several files of unknown size are listed worst to best: named by rank.
    let unsized_ids: Vec<&str> = videos
        .iter()
        .filter(|v| v.0.height == 0 && !["sd", "hd"].contains(&name(v.0).as_str()))
        .map(|v| v.0.url.as_str())
        .collect();
    for (i, (v, a)) in videos.iter().enumerate() {
        let webm = a.map_or(v.ext == "webm", |a| audio(a.acodec.as_deref(), &a.ext) == Audio::Opus);
        let res = if v.width > 0 && v.width < v.height { v.width } else { v.height };
        let title = if v.height > 0 {
            title_for(res, None, "Video")
        } else {
            match (name(v).as_str(), &v.note) {
                ("sd", _) => "Standard (SD)".into(),
                ("hd", _) => "High quality (HD)".into(),
                (_, Some(n)) => n.clone(),
                _ => match unsized_ids.iter().position(|u| *u == v.url) {
                    _ if unsized_ids.len() <= 1 => "Video".into(),
                    None | Some(0) => "Low quality".into(),
                    Some(r) if r == unsized_ids.len() - 1 => "Best quality".into(),
                    Some(_) if unsized_ids.len() == 3 => "Medium quality".into(),
                    Some(r) => format!("Medium quality {r}"),
                },
            }
        };
        options.push(DownloadOption {
            id: format!("yv{i}"),
            title,
            info: format!(
                "{}{}",
                if webm { "WEBM" } else { "MP4" },
                if v.proto == StreamProtocol::Hls { " · HLS" } else { "" }
            ),
            ext: if webm { "webm" } else { "mp4" }.into(),
            mime_type: if webm { "video/webm" } else { "video/mp4" }.into(),
            url: v.url.clone(),
            audio_url: a.map(|a| a.url.clone()),
            size_bytes: v.size,
            audio_size_bytes: a.map_or(-1, |a| a.size),
            height: res,
            fps: v.fps,
            protocol: v.proto,
            codec: v.vcodec.as_deref().map(qt_youtube::codec_name).unwrap_or("").into(),
            label: (res >= 1080).then(|| "HD".into()),
            ..Default::default()
        });
    }
    if sounds.is_empty()
        && let Some((v, _)) = videos.iter().find(|v| v.0.height >= 240 || v.0.height == 0)
        && let Some(o) = options.iter().find(|o| o.url == v.url)
    {
        let s = crate::resolver::sound_of(o);
        options.insert(0, s);
    }
    if options.is_empty() {
        return None;
    }
    let mut h: Headers = info
        .at("http_headers")
        .as_object()
        .or_else(|| formats.iter().find_map(|f| f.at("http_headers").as_object()))
        .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
        .unwrap_or_default();
    h.retain(|(k, _)| {
        !["accept", "accept-encoding", "accept-language", "sec-fetch-mode"].contains(&k.to_lowercase().as_str())
    });
    // Some servers answer only with the cookies the lookup got.
    if let Some(c) =
        info.text("cookies").or_else(|| formats.iter().find_map(|f| f.text("cookies"))).and_then(|c| cookie_header(&c))
    {
        h.push(("Cookie".into(), c));
    }
    Some(ExtractedPage { title, thumbnail: info.text("thumbnail"), duration_sec: duration, options, headers: h })
}

/// "a=1; Domain=.x.com; Path=/; b=2" → "a=1; b=2".
fn cookie_header(raw: &str) -> Option<String> {
    const ATTRIBUTES: [&str; 9] =
        ["domain", "path", "expires", "max-age", "samesite", "secure", "httponly", "comment", "version"];
    let kept: Vec<&str> = raw
        .split(';')
        .map(str::trim)
        .filter(|p| p.split_once('=').is_some_and(|(k, _)| !ATTRIBUTES.contains(&k.to_lowercase().as_str())))
        .collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fmt(id: &str, v: &str, a: &str, ext: &str, height: Option<i32>, tbr: f64, abr: f64) -> Value {
        json!({"format_id": id, "url": format!("https://cdn.example/{id}"), "protocol": "https", "vcodec": v, "acodec": a, "ext": ext, "height": height, "tbr": tbr, "abr": abr})
    }
    fn videos(p: &ExtractedPage) -> Vec<&DownloadOption> {
        p.options.iter().filter(|o| o.kind == FormatKind::Video).collect()
    }

    #[test]
    fn prefers_h264_and_fills_the_rest_with_av1() {
        let info = json!({"title": "Reel", "formats": [
            fmt("a", "none", "mp4a.40.5", "m4a", None, 64.0, 64.0), fmt("av1-360", "av01.0.05M.08", "none", "mp4", Some(640), 300.0, 0.0),
            fmt("h264-360", "avc1.64001F", "none", "mp4", Some(640), 250.0, 0.0), fmt("av1-720", "av01.0.08M.08", "none", "mp4", Some(1280), 900.0, 0.0)]});
        let p = to_page(&info).unwrap();
        let v = videos(&p);
        assert_eq!(
            v.iter().map(|o| (o.height, o.url.as_str())).collect::<Vec<_>>(),
            [(640, "https://cdn.example/h264-360"), (1280, "https://cdn.example/av1-720")]
        );
        assert_eq!(v[0].audio_url.as_deref(), Some("https://cdn.example/a"));
    }

    #[test]
    fn vp9_goes_with_aac_as_mp4() {
        let info = json!({"title": "x", "formats": [fmt("o", "none", "opus", "webm", None, 128.0, 128.0), fmt("aac", "none", "mp4a.40.2", "m4a", None, 128.0, 128.0),
            fmt("vp9", "vp09.00.40.08", "none", "webm", Some(1080), 2000.0, 0.0)]});
        let p = to_page(&info).unwrap();
        assert_eq!(
            (videos(&p)[0].ext.as_str(), videos(&p)[0].audio_url.as_deref()),
            ("mp4", Some("https://cdn.example/aac"))
        );
    }

    #[test]
    fn plain_files_without_codecs_are_videos() {
        let info = json!({"title": "x", "formats": [fmt("a", "none", "mp4a.40.5", "m4a", None, 77.6, 77.6),
            {"format_id": "sd", "url": "https://cdn.example/sd", "protocol": "https", "ext": "mp4", "quality": -3},
            {"format_id": "hd", "url": "https://cdn.example/hd", "protocol": "https", "ext": "mp4", "quality": -2},
            fmt("av1-640", "av01.0.01M.08", "none", "mp4", Some(640), 207.0, 0.0)]});
        let p = to_page(&info).unwrap();
        assert_eq!(
            videos(&p).iter().map(|o| o.title.as_str()).collect::<Vec<_>>(),
            ["Standard (SD)", "High quality (HD)", "High quality (640p)"]
        );
        assert_eq!(p.options.iter().filter(|o| o.kind == FormatKind::Audio).count(), 1);
    }

    #[test]
    fn cookies_become_a_header_and_unsized_files_are_ranked() {
        assert_eq!(
            cookie_header(
                "tt_chain_token=abc; Domain=.tiktok.com; Path=/; Secure; Expires=1790000000; ttwid=1%7Cx; HttpOnly"
            )
            .as_deref(),
            Some("tt_chain_token=abc; ttwid=1%7Cx")
        );
        let f = |i: i32| json!({"format_id": i.to_string(), "url": format!("https://cdn.example/{i}"), "protocol": "https", "ext": "mp4"});
        let mut one = f(1);
        one["cookies"] = "k=v; Domain=.example; Path=/".into();
        let p = to_page(&json!({"title": "x", "formats": [one, f(2), f(3)]})).unwrap();
        assert_eq!(header_of(&p.headers, "cookie"), Some("k=v"));
        assert_eq!(
            videos(&p).iter().map(|o| o.title.as_str()).collect::<Vec<_>>(),
            ["Low quality", "Medium quality", "Best quality"]
        );
    }

    #[test]
    fn a_youtube_answer_in_youtubes_own_shape() {
        let f = |id: &str, v: &str, a: &str, extra: Value| {
            let mut o = json!({"format_id": id, "url": format!("https://g/{id}"), "protocol": "https", "vcodec": v, "acodec": a, "ext": "mp4", "tbr": 129.4, "filesize": 1000});
            o.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            o
        };
        let v = to_player(&json!({"title": "T", "duration": 60, "formats": [
            f("140-0", "none", "mp4a.40.2", json!({"language": "ja", "language_preference": -1, "format_note": "Japanese, medium"})),
            f("140-1", "none", "mp4a.40.2", json!({"language": "en", "language_preference": 10, "format_note": "English original (default), medium"})),
            f("140-drc", "none", "mp4a.40.2", json!({"language": "en"})), f("137", "avc1.64", "none", json!({"height": 1080, "width": 1920})),
            f("312", "avc1.64", "none", json!({"protocol": "m3u8_native"}))],
            "subtitles": {"bn": [{"ext": "vtt", "url": "https://s/bn", "name": "Bangla"}]},
            "automatic_captions": {"ar": [{"ext": "vtt", "url": "https://s/ar"}], "en-orig": [{"ext": "vtt", "url": "https://s/en", "name": "English (Original)"}]}}));
        let l = v.list("streamingData/adaptiveFormats");
        assert_eq!(l.iter().map(|f| f.int("itag").unwrap()).collect::<Vec<_>>(), [140, 140, 137]);
        assert_eq!(
            (l[1].text("audioTrack/id").as_deref(), l[1].text("audioTrack/displayName").as_deref()),
            (Some("en.4"), Some("English original"))
        );
        assert_eq!(l[2].text("mimeType").as_deref(), Some("video/mp4; codecs=\"avc1.64\""));
        let c = v.list("captions/playerCaptionsTracklistRenderer/captionTracks");
        assert_eq!(c.iter().map(|c| c.text("languageCode").unwrap()).collect::<Vec<_>>(), ["bn", "en"]);
    }

    #[test]
    fn problems_are_told_apart() {
        for (t, w) in [
            (
                "WARNING: x\nERROR: [Instagram] a: empty media response. If it is not, then use --cookies for the authentication",
                "Needs sign-in on this site",
            ),
            ("ERROR: This video has been removed by the uploader", "This video was removed or is private"),
            ("ERROR: [x] This video is DRM protected", "Protected video (DRM)"),
            ("ERROR: Unsupported URL: https://a/private", NOTHING),
            ("ERROR: something else", NOTHING),
        ] {
            assert_eq!(problem_of(t), w);
        }
        assert_eq!(title_of_address("https://soundcloud.com/band/world-on-fire/?a=1"), "world on fire");
    }

    #[test]
    fn cookies_reach_yt_dlp_for_one_site_only() {
        use std::io::Read;
        let mut f = cookie_file("a=1; b=x=y", "https://www.example.com/v").unwrap();
        let mut t = String::new();
        std::fs::File::open(f.path()).unwrap().read_to_string(&mut t).unwrap();
        assert!(t.contains(".example.com\tTRUE\t/\tTRUE") && t.contains("\tb\tx=y"));
        std::io::Write::flush(&mut f).unwrap();
    }
}
