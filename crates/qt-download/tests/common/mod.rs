//! A small web server that misbehaves on request.
#![allow(dead_code)]
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Default, Clone)]
pub struct File {
    pub data: Arc<Vec<u8>>,
    pub mime: &'static str,
    pub no_ranges: bool,
    /// Hangs up after so many bytes, this many times.
    pub cut: Option<(usize, u32)>,
    /// Waits after every 64 KB, longer for later pieces.
    pub slow: Option<Duration>,
    /// Refuses with this status after so many answers.
    pub refuse_after: Option<(u32, u16)>,
    pub redirect: Option<String>,
    /// Says another length than it sends.
    pub lies: Option<u64>,
    pub no_length: bool,
}

#[derive(Clone)]
pub struct Server {
    pub port: u16,
    files: Arc<Mutex<HashMap<String, File>>>,
    /// Path and range of every request.
    pub log: Arc<Mutex<Vec<(String, String, String)>>>,
    counts: Arc<Mutex<HashMap<String, Arc<AtomicU32>>>>,
    pub down: Arc<AtomicBool>,
}

impl Server {
    pub async fn start() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let s = Self {
            port: l.local_addr().unwrap().port(),
            files: Arc::default(),
            log: Arc::default(),
            counts: Arc::default(),
            down: Arc::default(),
        };
        let me = s.clone();
        tokio::spawn(async move {
            while let Ok((c, _)) = l.accept().await {
                if me.down.load(Ordering::Relaxed) {
                    continue;
                }
                let me = me.clone();
                tokio::spawn(async move {
                    let _ = me.answer(c).await;
                });
            }
        });
        s
    }
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/{path}", self.port)
    }
    pub fn put(&self, path: &str, f: File) -> String {
        self.files.lock().unwrap().insert(path.into(), f);
        self.url(path)
    }
    /// The ranges asked of one path, without the first look.
    pub fn ranges(&self, path: &str) -> Vec<String> {
        self.log.lock().unwrap().iter().filter(|r| r.0 == path && r.1 != "bytes=0-0").map(|r| r.1.clone()).collect()
    }
    async fn answer(&self, mut c: TcpStream) -> std::io::Result<()> {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            if c.read_buf(&mut head).await? == 0 {
                return Ok(());
            }
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let path = head.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
        let value = |n: &str| {
            head.lines()
                .find_map(|l| l.split_once(':').filter(|x| x.0.eq_ignore_ascii_case(n)).map(|x| x.1.trim().to_string()))
                .unwrap_or_default()
        };
        let range = value("range");
        self.log.lock().unwrap().push((path.clone(), range.clone(), value("cookie")));
        let f = self.files.lock().unwrap().get(path.split('?').next().unwrap_or("")).cloned();
        let Some(f) = f else {
            return c.write_all(b"HTTP/1.1 404 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        };
        let n = self.counts.lock().unwrap().entry(path).or_default().fetch_add(1, Ordering::Relaxed);
        if let Some((_, code)) = f.refuse_after.filter(|x| n >= x.0) {
            return c
                .write_all(format!("HTTP/1.1 {code} No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
                .await;
        }
        if let Some(to) = &f.redirect {
            return c
                .write_all(
                    format!("HTTP/1.1 302 Go\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                )
                .await;
        }
        let len = f.data.len();
        let asked = range.strip_prefix("bytes=").and_then(|r| r.split_once('-')).filter(|_| !f.no_ranges);
        let (from, to) = asked
            .map_or((0, len), |(a, b)| (a.parse().unwrap_or(0), b.parse::<usize>().map_or(len, |b| (b + 1).min(len))));
        let mut h = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\n{}: {}\r\nConnection: close\r\n",
            if asked.is_some() { "206 Part" } else { "200 OK" },
            if f.mime.is_empty() { "application/octet-stream" } else { f.mime },
            if f.no_length { "X-Length" } else { "Content-Length" },
            f.lies.filter(|_| asked.is_none()).unwrap_or((to - from) as u64),
        );
        if asked.is_some() {
            h += &format!("Content-Range: bytes {from}-{}/{len}\r\n", to - 1);
        }
        c.write_all((h + "\r\n").as_bytes()).await?;
        let cut = f.cut.filter(|x| n < x.1 && to - from > x.0).map(|x| x.0);
        for b in f.data[from..cut.map_or(to, |c| from + c)].chunks(64 * 1024) {
            c.write_all(b).await?;
            if let Some(d) = f.slow {
                // Later parts are slower, so not all pieces end at once.
                tokio::time::sleep(d * (2 + (from / (4 << 20)) as u32) / 2).await;
            }
        }
        c.shutdown().await
    }
}

use futures_util::future::BoxFuture;
use qt_download::{Config, Engine, Links};
use qt_extract::Found;
use qt_model::{DownloadStatus, DownloadTask};
use qt_store::{SettingsStore, Store};
use std::path::Path;

/// Answers with what the test put in.
#[derive(Default)]
pub struct Pages(pub Mutex<HashMap<String, Found>>, pub AtomicU32);
impl Links for Pages {
    fn find<'a>(&'a self, url: &'a str, _: &'a [(String, String)], _: bool) -> BoxFuture<'a, Found> {
        self.1.fetch_add(1, Ordering::Relaxed);
        let missing = || Found { error: Some("Video unavailable".into()), ..Default::default() };
        let f = self.0.lock().unwrap().get(url).cloned().unwrap_or_else(missing);
        Box::pin(async { f })
    }
}

pub struct Bench {
    pub engine: Engine,
    pub settings: SettingsStore,
    pub pages: Arc<Pages>,
}
/// An engine whose database, parts and downloads are under `dir`.
pub fn bench(dir: &Path, online: fn() -> BoxFuture<'static, bool>) -> Bench {
    let store = Store::open(&dir.join("q.db")).unwrap();
    let settings = SettingsStore::open(&dir.join("settings.json"));
    let pages = Arc::new(Pages::default());
    let config =
        Config { parts: dir.join("parts"), downloads: dir.join("out"), online, tick: Duration::from_millis(300) };
    let engine = Engine::start(store, settings.clone(), qt_net::Http::new().unwrap(), pages.clone(), config).unwrap();
    Bench { engine, settings, pages }
}
pub fn is_online() -> BoxFuture<'static, bool> {
    Box::pin(async { true })
}

impl Bench {
    pub fn task(&self, id: i64) -> DownloadTask {
        self.engine.store().download(id).unwrap().unwrap()
    }
    pub async fn until(&self, id: i64, what: impl Fn(&DownloadTask) -> bool) -> DownloadTask {
        for _ in 0..600 {
            let t = self.task(id);
            if what(&t) {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("still {:?} after 30 s", self.task(id));
    }
    pub async fn end(&self, id: i64) -> DownloadTask {
        self.until(id, |t| matches!(t.status, DownloadStatus::Completed | DownloadStatus::Failed)).await
    }
    pub async fn done(&self, id: i64) -> DownloadTask {
        let t = self.end(id).await;
        assert_eq!((t.status, &t.error), (DownloadStatus::Completed, &None));
        t
    }
}

/// Bytes that differ everywhere, so a piece in the wrong place shows.
pub fn noise(n: usize) -> Arc<Vec<u8>> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut v = Vec::with_capacity(n + 8);
    while v.len() < n {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.truncate(n);
    Arc::new(v)
}
pub fn hash(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}
