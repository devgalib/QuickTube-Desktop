//! Lets ffmpeg and the player read a stream through this computer (127.0.0.1): the site's cookies and headers are added
//! here, so they never show up in a program's arguments, a cut connection goes on where it stopped, and an expired
//! address is replaced while playing.
use crate::{Error, Headers, Http, Result, reqwest::Response};
use futures_util::{StreamExt, future::BoxFuture};
use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Asks for a working address again; gets the one that was refused.
pub type Renew = Arc<dyn Fn(String) -> BoxFuture<'static, Option<String>> + Send + Sync>;

/// Bytes asked for at once, before and after an address was renewed.
const PIECE: u64 = 256 << 10;
const LATER_PIECE: u64 = 8 << 20;

/// A connection that gives nothing for this long is given up and asked again.
const STALLED: Duration = Duration::from_secs(10);
/// About two minutes without a network; the player waits meanwhile and goes on where it was.
const TRIES: u32 = 40;

struct Route {
    url: Mutex<String>,
    headers: Headers,
    renew: Option<Renew>,
    /// It has its complete address now.
    renewed: AtomicBool,
}
impl Route {
    fn url(&self) -> String {
        self.url.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

struct Inner {
    http: Http,
    port: u16,
    routes: Mutex<HashMap<String, Arc<Route>>>,
}

#[derive(Clone)]
pub struct Relay(Arc<Inner>);

/// Closed when dropped.
pub struct Line {
    relay: Relay,
    key: String,
    pub url: String,
}
impl Drop for Line {
    fn drop(&mut self) {
        self.relay.0.routes.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
    }
}

/// 128 bits no other program on this computer can guess.
fn secret() -> String {
    let n = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", n(), n())
}

impl Relay {
    pub async fn start(http: Http) -> Result<Self> {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| Error::Bad(e.to_string()))?;
        let port = l.local_addr().map_err(|e| Error::Bad(e.to_string()))?.port();
        let r = Self(Arc::new(Inner { http, port, routes: Mutex::default() }));
        let weak = Arc::downgrade(&r.0);
        tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                let Some(inner) = weak.upgrade() else { return };
                tokio::spawn(async move {
                    let _ = answer(inner, s).await;
                });
            }
        });
        Ok(r)
    }

    pub fn open(&self, url: &str, headers: &[(String, String)], renew: Option<Renew>) -> Line {
        let key = secret();
        let route =
            Route { url: Mutex::new(url.into()), headers: headers.to_vec(), renew, renewed: AtomicBool::new(false) };
        self.0.routes.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone(), Arc::new(route));
        Line { url: format!("http://127.0.0.1:{}/{key}", self.0.port), key, relay: self.clone() }
    }
}

async fn answer(inner: Arc<Inner>, mut s: TcpStream) -> std::io::Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 || s.read_buf(&mut head).await? == 0 {
            return Ok(());
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut words = head.split_whitespace();
    let (method, path) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let route = inner.routes.lock().unwrap_or_else(|e| e.into_inner()).get(path.trim_start_matches('/')).cloned();
    let (Some(route), "GET" | "HEAD") = (route, method) else {
        return s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    };
    let range = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("range").then(|| v.trim().strip_prefix("bytes=").map(str::to_string))?
    });
    let (from, to) = match range.as_deref().and_then(|r| r.split_once('-')) {
        Some((a, b)) => (a.parse::<u64>().unwrap_or(0), b.parse::<u64>().ok()),
        None => (0, None),
    };
    // Asked for piece by piece: some servers refuse an open range but give the same bytes in smaller ones.
    let piece = |at: u64, end: Option<u64>| {
        let size = if route.renewed.load(Ordering::Relaxed) { LATER_PIECE } else { PIECE };
        let last = if route.renew.is_some() { Some(at + size - 1) } else { None };
        match (last, end) {
            (Some(l), Some(e)) => Some(l.min(e)),
            (l, e) => l.or(e),
        }
    };
    let first = match fetch(&inner.http, &route, from, piece(from, to)).await {
        Ok(r) => r,
        Err(e) => {
            let code = if let Error::Http(c) = e { c } else { 502 };
            return s
                .write_all(
                    format!("HTTP/1.1 {code} Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes(),
                )
                .await;
        }
    };
    let head = |n: &str| first.headers().get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
    let line = |n: &str| head(n).map(|v| format!("{n}: {v}\r\n")).unwrap_or_default();
    let resumable = first.status().as_u16() == 206;
    let total = head("content-range").and_then(|c| c.rsplit('/').next()?.parse::<u64>().ok());
    // The first byte after what was asked for.
    let end = match (resumable, total) {
        (true, Some(t)) => Some(to.map_or(t, |x| (x + 1).min(t))),
        _ => first.content_length().map(|n| from + n),
    };
    let mut out = line("content-type");
    if let Some(e) = end {
        out += &format!("Content-Length: {}\r\n", e.saturating_sub(from));
    }
    if resumable {
        out += "Accept-Ranges: bytes\r\n";
    }
    let status = if range.is_some() && resumable { 206 } else { 200 };
    if let (206, Some(e), Some(t)) = (status, end, total) {
        out += &format!("Content-Range: bytes {from}-{}/{t}\r\n", e.saturating_sub(1));
    }
    s.write_all(format!("HTTP/1.1 {status} OK\r\n{out}Connection: close\r\n\r\n").as_bytes()).await?;
    if method == "HEAD" {
        return Ok(());
    }
    // The next piece is asked for while this one still comes in: on a connection with long ways, waiting for each answer
    // would cost most of the speed.
    let ahead = |from: u64, r: &Response| -> Option<(u64, Ahead)> {
        let next = from + r.content_length()?;
        if route.renew.is_none() || end.is_none_or(|e| next >= e) {
            return None;
        }
        let (http, route2, to) = (inner.http.clone(), route.clone(), piece(next, end.map(|e| e - 1)));
        let task = tokio::spawn(async move { fetch(&http, &route2, next, to).await });
        Some((next, Ahead(task)))
    };
    let mut next = if resumable { ahead(from, &first) } else { None };
    let (mut at, mut body, mut failures) = (from, first.bytes_stream(), 0u32);
    loop {
        match tokio::time::timeout(STALLED, body.next()).await {
            Ok(Some(Ok(b))) => {
                #[cfg(debug_assertions)]
                bad_network(b.len()).await;
                s.write_all(&b).await?;
                at += b.len() as u64;
                failures = 0;
                continue;
            }
            Ok(None) if end.is_none_or(|e| at >= e) => return Ok(()),
            // The next piece.
            Ok(None) if resumable && failures == 0 => {}
            // Cut off: ask for the rest.
            _ => {
                let pause = tokio::time::sleep(Duration::from_millis(400 * u64::from(failures.min(8))));
                tokio::select! {
                    () = pause => {}
                    // Nobody listens any more.
                    n = async { let mut b = [0u8; 1]; s.read(&mut b).await } => if !matches!(n, Ok(1)) { return Ok(()) },
                }
            }
        }
        failures += 1;
        if !resumable || failures > TRIES {
            return Ok(());
        }
        let ready = match next.take() {
            Some((from, mut a)) if from == at => (&mut a.0).await.unwrap_or(Err(Error::Http(0))),
            _ => fetch(&inner.http, &route, at, piece(at, end.map(|e| e - 1))).await,
        };
        if let Ok(r) = ready
            && r.status().as_u16() == 206
        {
            next = ahead(at, &r);
            body = r.bytes_stream();
        }
    }
}

/// For trying the app on a bad connection (development builds only): `QT_SLOW=150` lets 150 KB a second through, `QT_CUT=12-24`
/// nothing at all in those seconds after the start.
#[cfg(debug_assertions)]
async fn bad_network(bytes: usize) {
    use std::sync::LazyLock;
    static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    static SLOW: LazyLock<Option<u64>> = LazyLock::new(|| std::env::var("QT_SLOW").ok()?.parse().ok());
    static CUT: LazyLock<Option<(u64, u64)>> = LazyLock::new(|| {
        let v = std::env::var("QT_CUT").ok()?;
        let (a, b) = v.split_once('-')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    });
    let now = START.elapsed().as_secs();
    if let Some((_, b)) = CUT.filter(|(a, b)| (*a..*b).contains(&now)) {
        tokio::time::sleep(Duration::from_secs(b - now)).await;
    }
    if let Some(kb) = *SLOW {
        tokio::time::sleep(Duration::from_millis(bytes as u64 / kb)).await;
    }
}

/// A request already on its way; dropped with whoever wanted it.
struct Ahead(tokio::task::JoinHandle<Result<Response>>);
impl Drop for Ahead {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Always asks with a range, so the server says whether seeking works. A refused address is renewed once.
async fn fetch(http: &Http, route: &Route, from: u64, to: Option<u64>) -> Result<Response> {
    let mut renewed = false;
    loop {
        let url = route.url();
        let mut h = route.headers.clone();
        h.push(("Range".into(), format!("bytes={from}-{}", to.map(|t| t.to_string()).unwrap_or_default())));
        let r = http.send(&url, &h).await?;
        let code = r.status().as_u16();
        if r.status().is_success() {
            return Ok(r);
        }
        if matches!(code, 403 | 410)
            && !renewed
            && let Some(f) = &route.renew
            && let Some(new) = f(url).await
        {
            *route.url.lock().unwrap_or_else(|e| e.into_inner()) = new;
            route.renewed.store(true, Ordering::Relaxed);
            renewed = true;
            continue;
        }
        return Err(Error::Http(code));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every answer is cut in the middle, and for a second there is no answer at all.
    #[tokio::test]
    async fn goes_on_after_a_bad_connection() {
        let data: Arc<Vec<u8>> = Arc::new((0..900_000u32).map(|n| (n * 13 / 7) as u8).collect());
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = l.local_addr().unwrap().port();
        let (mine, start) = (data.clone(), std::time::Instant::now());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    s.read_buf(&mut head).await.unwrap();
                }
                if (300..1300).contains(&start.elapsed().as_millis()) {
                    continue;
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let r = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap();
                let (a, b) = r.split_once('-').unwrap();
                let a: usize = a.parse().unwrap();
                let b = b.parse().unwrap_or(usize::MAX).min(mine.len() - 1);
                let h = format!(
                    "HTTP/1.1 206 OK\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    mine.len(),
                    b - a + 1
                );
                let _ = s.write_all(h.as_bytes()).await;
                let _ = s.write_all(&mine[a..=b.min(a + 150_000)]).await;
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let http = Http::new().unwrap();
        let relay = Relay::start(http.clone()).await.unwrap();
        let renew: Renew = Arc::new(|_| Box::pin(async { None }));
        let line = relay.open(&format!("http://127.0.0.1:{port}/a"), &[], Some(renew));
        let r = http.send(&line.url, &[]).await.unwrap();
        assert!(r.bytes().await.unwrap()[..] == data[..]);
    }

    /// Serves `data`; "/first" refuses pieces over 1 MiB and everything after 3 MiB, as YouTube's first addresses do.
    async fn site(data: Arc<Vec<u8>>) -> u16 {
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let data = data.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        s.read_buf(&mut head).await.unwrap();
                    }
                    let head = String::from_utf8_lossy(&head).to_lowercase();
                    let r = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap();
                    let (a, b) = r.split_once('-').unwrap();
                    let a: usize = a.parse().unwrap();
                    let b = b.parse().unwrap_or(usize::MAX).min(data.len() - 1);
                    let refused = head.starts_with("get /first") && (b - a >= 1 << 20 || b >= 3 << 20);
                    let answer = if refused {
                        b"HTTP/1.1 403 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                    } else {
                        let h = format!(
                            "HTTP/1.1 206 OK\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(),
                            b - a + 1
                        );
                        [h.as_bytes(), &data[a..=b]].concat()
                    };
                    let _ = s.write_all(&answer).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn pieces_and_a_renewed_address_give_the_whole_file() {
        let data: Arc<Vec<u8>> = Arc::new((0..(7 << 20) + 123u32).map(|n| (n * 7 / 5) as u8).collect());
        let port = site(data.clone()).await;
        let http = Http::new().unwrap();
        let relay = Relay::start(http.clone()).await.unwrap();
        let renew: Renew = Arc::new(move |old| Box::pin(async move { Some(old.replace("/first", "/complete")) }));
        let line = relay.open(&format!("http://127.0.0.1:{port}/first"), &[], Some(renew));
        let all = http.send(&line.url, &[]).await.unwrap();
        assert_eq!((all.status().as_u16(), all.content_length()), (200, Some(data.len() as u64)));
        assert!(all.bytes().await.unwrap()[..] == data[..]);
        // From the middle to the end, and a part.
        for (range, want) in [("bytes=5000000-", 5_000_000..data.len()), ("bytes=10-2500000", 10..2_500_001)] {
            let r = http.send(&line.url, &[("Range".into(), range.into())]).await.unwrap();
            let place = r.headers()["content-range"].to_str().unwrap().to_string();
            assert_eq!(place, format!("bytes {}-{}/{}", want.start, want.end - 1, data.len()));
            assert!(r.bytes().await.unwrap()[..] == data[want]);
        }
    }
}
