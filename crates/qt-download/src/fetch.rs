//! Files and HLS streams from the network to the disk: in pieces, over several connections, and never twice.
use crate::{Error, Result, chunks};
use futures_util::{StreamExt, TryStreamExt, stream};
use qt_net::{Http, hls, reqwest::Response, total_length};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TRIES: u32 = 5;
/// A server that sends nothing for this long has hung up.
const SILENCE: Duration = Duration::from_secs(30);
/// So much of a piece at most is fetched again after a crash; a pause loses nothing.
const NOTE_EVERY: u64 = 1024 * 1024;

/// How far a piece is. What is there is noted on the way, and at the end even if the download is stopped from outside.
struct Place<F: Fn(u64) -> std::io::Result<()>> {
    at: u64,
    end: u64,
    noted: u64,
    note: F,
}
impl<F: Fn(u64) -> std::io::Result<()>> Place<F> {
    fn write(&mut self) -> std::io::Result<()> {
        if self.at > self.noted {
            (self.note)(self.at)?;
            self.noted = self.at;
        }
        Ok(())
    }
}
impl<F: Fn(u64) -> std::io::Result<()>> Drop for Place<F> {
    fn drop(&mut self) {
        let _ = self.write();
    }
}

/// Bytes here and bytes in all (-1 unknown).
#[derive(Debug)]
pub struct Counter {
    pub done: AtomicI64,
    pub total: AtomicI64,
}
impl Counter {
    pub fn new(total: i64) -> Self {
        Self { done: AtomicI64::new(0), total: AtomicI64::new(total) }
    }
}

/// The speed limit shared by every connection of every download.
#[derive(Default)]
pub struct Limiter {
    per_sec: AtomicI64,
    /// When the bytes already allowed will have been "paid" for.
    until: Mutex<Option<Instant>>,
}
impl Limiter {
    /// 0 = no limit.
    pub fn set(&self, bytes_per_sec: i64) {
        self.per_sec.store(bytes_per_sec, Ordering::Relaxed);
    }
    async fn take(&self, n: usize) {
        let limit = self.per_sec.load(Ordering::Relaxed);
        if limit <= 0 {
            return;
        }
        let wait = {
            let mut until = self.until.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let from = until.unwrap_or(now).max(now);
            *until = Some(from + Duration::from_secs_f64(n as f64 / limit as f64));
            from - now
        };
        tokio::time::sleep(wait).await;
    }
}

#[derive(Clone)]
pub struct Fetcher {
    pub http: Http,
    pub limiter: Arc<Limiter>,
}

#[cfg(unix)]
fn write_at(f: &File, b: &[u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, b, at)
}
#[cfg(windows)]
fn write_at(f: &File, mut b: &[u8], mut at: u64) -> std::io::Result<()> {
    while !b.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(f, b, at)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        b = &b[n..];
        at += n as u64;
    }
    Ok(())
}

/// Whether trying the same address again can help.
fn passing(e: &Error) -> bool {
    match e {
        Error::Net(qt_net::Error::Http(c)) => *c == 429 || *c >= 500,
        Error::Net(e) => !matches!(e, qt_net::Error::TooLarge | qt_net::Error::Bad(_)),
        Error::Broken(_) => true,
        _ => false,
    }
}

/// Waits a little longer after each failure in a row; the error itself once there were too many.
async fn again(e: Error, failures: &mut u32) -> Result<()> {
    *failures += 1;
    if !passing(&e) || *failures > TRIES {
        return Err(e);
    }
    tokio::time::sleep(Duration::from_millis(1000 * u64::from(*failures))).await;
    Ok(())
}

impl Fetcher {
    async fn get(&self, url: &str, headers: &[(String, String)], range: Option<String>) -> Result<Response> {
        let mut h = headers.to_vec();
        if let Some(r) = range {
            h.push(("Range".into(), r));
        }
        if qt_net::header_of(headers, "User-Agent").is_none() {
            h.push(("User-Agent".into(), qt_net::DESKTOP_UA.into()));
        }
        let r = self.http.send(url, &h).await?;
        if r.status().is_success() { Ok(r) } else { Err(qt_net::Error::Http(r.status().as_u16()).into()) }
    }

    /// The body's next piece, within the speed limit.
    async fn next(
        &self,
        body: &mut (impl futures_util::Stream<Item = qt_net::reqwest::Result<impl AsRef<[u8]>>> + Unpin),
    ) -> Result<Option<Vec<u8>>> {
        match tokio::time::timeout(SILENCE, body.next()).await {
            Err(_) => Err(qt_net::Error::Timeout.into()),
            Ok(None) => Ok(None),
            Ok(Some(Err(e))) => Err(qt_net::Error::from(e).into()),
            Ok(Some(Ok(b))) => {
                self.limiter.take(b.as_ref().len()).await;
                Ok(Some(b.as_ref().to_vec()))
            }
        }
    }

    /// The full size (-1 unknown) and whether the server sends single ranges.
    pub async fn probe(&self, url: &str, headers: &[(String, String)]) -> Result<(i64, bool)> {
        let mut failures = 0;
        loop {
            match self.get(url, headers, Some("bytes=0-0".into())).await {
                Ok(r) => {
                    let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default();
                    // A sign-in or error page instead of the file.
                    if kind.starts_with("text/html") {
                        return Err(Error::Expired);
                    }
                    return Ok((total_length(&r), r.status().as_u16() == 206));
                }
                // "Range not satisfiable" for the first byte: an empty file.
                Err(Error::Net(qt_net::Error::Http(416))) => return Err(Error::Broken("The file is empty".into())),
                Err(e) => again(e, &mut failures).await?,
            }
        }
    }

    /// Downloads `url` into `part`: in ranges when the server allows it, else front to back. Finished pieces are kept,
    /// so calling it again after a stop goes on where it was.
    pub async fn file(&self, url: &str, headers: &[(String, String)], part: &Path, counter: &Counter) -> Result<()> {
        // Everything is there already (the app was closed while it was put together): nothing to ask the site.
        let expected = counter.total.load(Ordering::Relaxed);
        if expected > 0 && chunks::complete(part, expected as u64) {
            counter.done.store(expected, Ordering::Relaxed);
            return Ok(());
        }
        let (total, ranges) = self.probe(url, headers).await?;
        counter.total.store(total, Ordering::Relaxed);
        if total <= 0 || !ranges {
            return self.whole(url, headers, part, counter, total).await;
        }
        let size = total as u64;
        crate::check_space(part, size.saturating_sub(on_disk(part)))?;
        let mut state = chunks::State::load(part, size);
        let out = OpenOptions::new().create(true).truncate(false).write(true).open(part)?;
        if out.metadata()?.len() != size {
            out.set_len(size)?;
            state = chunks::State::load(part, size);
        }
        counter.done.store(state.done_bytes() as i64, Ordering::Relaxed);
        let pending = state.pending();
        // After a failure nothing new is asked for, but what is on its way may finish: it is kept for the next try.
        let shared = Mutex::new((state, None::<Error>));
        let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
        stream::iter(pending)
            .for_each_concurrent(chunks::connections(size), |(i, have)| {
                let (out, lock) = (&out, &lock);
                async move {
                    if lock().1.is_some() {
                        return;
                    }
                    let r = chunks::range(i, size);
                    let start = r.start;
                    let place = Place {
                        at: start + have,
                        end: r.end,
                        noted: start + have,
                        note: |at| lock().0.reached(i, at - start),
                    };
                    let got = self.range(url, headers, out, place, size, counter).await;
                    let mut s = lock();
                    s.1 = s.1.take().or(got.err());
                }
            })
            .await;
        if let Some(e) = lock().1.take() {
            return Err(e);
        }
        out.sync_all()?;
        Ok(())
    }

    async fn range(
        &self,
        url: &str,
        headers: &[(String, String)],
        out: &File,
        mut p: Place<impl Fn(u64) -> std::io::Result<()>>,
        size: u64,
        counter: &Counter,
    ) -> Result<()> {
        let (end, mut failures) = (p.end, 0);
        while p.at < end {
            let before = p.at;
            let got: Result<()> = async {
                let a = self.get(url, headers, Some(format!("bytes={}-{}", p.at, end - 1))).await?;
                if a.status().as_u16() != 206 {
                    return Err(Error::Broken("The server stopped sending parts".into()));
                }
                if total_length(&a) != size as i64 {
                    return Err(Error::Changed);
                }
                let mut body = a.bytes_stream();
                while let Some(b) = self.next(&mut body).await? {
                    // Never past this piece, whatever the server sends.
                    let n = (b.len() as u64).min(end - p.at) as usize;
                    write_at(out, &b[..n], p.at)?;
                    p.at += n as u64;
                    counter.done.fetch_add(n as i64, Ordering::Relaxed);
                    if p.at - p.noted >= NOTE_EVERY {
                        p.write()?;
                    }
                    if p.at >= end {
                        break;
                    }
                }
                if p.at < end { Err(Error::Broken("The connection was cut".into())) } else { Ok(()) }
            }
            .await;
            if let Err(e) = got {
                if p.at > before {
                    failures = 0;
                }
                again(e, &mut failures).await?;
            }
        }
        Ok(p.write()?)
    }

    /// One plain connection, for servers without ranges. A retry starts over unless the server can go on after all.
    async fn whole(
        &self,
        url: &str,
        headers: &[(String, String)],
        part: &Path,
        counter: &Counter,
        total: i64,
    ) -> Result<()> {
        let mut failures = 0;
        if total > 0 {
            crate::check_space(part, total as u64)?;
        }
        loop {
            let got: Result<()> = async {
                let r = self.get(url, headers, None).await?;
                counter.done.store(0, Ordering::Relaxed);
                let out = File::create(part)?;
                let (mut body, mut at) = (r.bytes_stream(), 0u64);
                while let Some(b) = self.next(&mut body).await? {
                    write_at(&out, &b, at)?;
                    at += b.len() as u64;
                    counter.done.store(at as i64, Ordering::Relaxed);
                }
                if at == 0 || total > 0 && at != total as u64 {
                    return Err(Error::Broken("The file came incomplete".into()));
                }
                out.sync_all()?;
                Ok(())
            }
            .await;
            match got {
                Ok(()) => return Ok(()),
                Err(e) => again(e, &mut failures).await?,
            }
        }
    }

    /// The pieces of an HLS stream into `dir`, and a playlist of them for ffmpeg. Pieces already there are kept.
    /// `only`: just the pieces that cover these seconds; the second answer is where the first of them starts.
    pub async fn hls(
        &self,
        url: &str,
        headers: &[(String, String)],
        dir: &Path,
        only: Option<(f64, f64)>,
        counter: &Counter,
    ) -> Result<(PathBuf, f64)> {
        std::fs::create_dir_all(dir)?;
        let m = self.http.media_playlist(url, headers).await?;
        if m.segments.is_empty() {
            return Err(Error::Broken("The stream is empty".into()));
        }
        if !m.end_list {
            return Err(Error::Live);
        }
        // Keys that need a licence server are DRM; AES-128 is part of the HLS standard.
        if m.segments.iter().filter_map(|s| s.key.as_ref()).any(|k| k.method != "AES-128" && k.method != "NONE") {
            return Err(Error::Drm);
        }
        let mut wanted: Vec<(usize, &hls::Segment)> = Vec::new();
        let (mut at, mut starts) = (0.0, 0.0);
        for (i, s) in m.segments.iter().enumerate() {
            if only.is_none_or(|(from, to)| at + s.duration_sec > from && at < to) {
                if wanted.is_empty() {
                    starts = at;
                }
                wanted.push((i, s));
            }
            at += s.duration_sec;
        }
        let Some(&(first, _)) = wanted.first() else { return Err(Error::Broken("Nothing in this part".into())) };
        let mut keys: Vec<String> = Vec::new();
        for (_, s) in &wanted {
            if let Some(u) = s.key.as_ref().and_then(|k| k.url.as_ref()).filter(|u| !keys.contains(u)) {
                self.piece(u, None, headers, &dir.join(format!("key{}", keys.len())), counter).await?;
                keys.push(u.clone());
            }
        }
        if let Some(i) = &m.init {
            self.piece(&i.url, i.byte_range.clone(), headers, &dir.join("init.mp4"), counter).await?;
        }
        let (count, finished) = (wanted.len() as i64, AtomicI64::new(0));
        stream::iter(wanted.iter().map(Ok::<_, Error>))
            .try_for_each_concurrent(6, |(i, s)| {
                let (finished, to) = (&finished, dir.join(format!("{i:05}.seg")));
                async move {
                    match std::fs::metadata(&to) {
                        Ok(m) if m.len() > 0 => {
                            counter.done.fetch_add(m.len() as i64, Ordering::Relaxed);
                        }
                        _ => self.piece(&s.url, s.byte_range.clone(), headers, &to, counter).await?,
                    }
                    // The size isn't known before the end: guessed from the pieces so far.
                    let n = finished.fetch_add(1, Ordering::Relaxed) + 1;
                    counter.total.store(counter.done.load(Ordering::Relaxed) / n * count, Ordering::Relaxed);
                    Ok(())
                }
            })
            .await?;
        // ffmpeg goes by the name's ending.
        let mut head = [0u8; 12];
        let _ = std::io::Read::read(&mut File::open(dir.join(format!("{first:05}.seg")))?, &mut head)?;
        let clear = wanted[0].1.key.as_ref().is_none_or(|k| k.method == "NONE");
        let ext = match &head {
            _ if m.init.is_some() || matches!(&head[4..8], b"styp" | b"moof" | b"ftyp" | b"sidx") => "m4s",
            [0xff, b, ..] if clear && b & 0xe0 == 0xe0 => "aac",
            [b'I', b'D', b'3', ..] if clear => "aac",
            _ => "ts",
        };
        let mut list = format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:{}\n",
            wanted.iter().map(|(_, s)| s.duration_sec.ceil() as u64).max().unwrap_or(10),
            m.media_sequence + first as u64
        );
        if m.init.is_some() {
            list += "#EXT-X-MAP:URI=\"init.mp4\"\n";
        }
        let mut key_now = None;
        for (i, s) in &wanted {
            if s.key != key_now {
                key_now = s.key.clone();
                match s.key.as_ref().and_then(|k| Some((k, keys.iter().position(|x| Some(x) == k.url.as_ref())?))) {
                    Some((k, n)) => {
                        let iv = k
                            .iv
                            .map(|iv| format!(",IV=0x{}", iv.iter().map(|b| format!("{b:02x}")).collect::<String>()));
                        list += &format!("#EXT-X-KEY:METHOD=AES-128,URI=\"key{n}\"{}\n", iv.unwrap_or_default());
                    }
                    None => list += "#EXT-X-KEY:METHOD=NONE\n",
                }
            }
            let name = format!("{i:05}.{ext}");
            let link = dir.join(&name);
            if !link.exists() {
                std::fs::hard_link(dir.join(format!("{i:05}.seg")), &link)
                    .or_else(|_| std::fs::copy(dir.join(format!("{i:05}.seg")), &link).map(drop))?;
            }
            list += &format!("#EXTINF:{:.6},\n{name}\n", s.duration_sec);
        }
        list += "#EXT-X-ENDLIST\n";
        let playlist = dir.join("local.m3u8");
        std::fs::write(&playlist, list)?;
        Ok((playlist, starts))
    }

    /// One small file, written under another name first: a file with the real name is always whole.
    async fn piece(
        &self,
        url: &str,
        range: Option<std::ops::Range<u64>>,
        headers: &[(String, String)],
        to: &Path,
        counter: &Counter,
    ) -> Result<()> {
        let tmp = to.with_extension("tmp");
        let mut failures = 0;
        loop {
            let mut here = 0i64;
            let got: Result<()> = async {
                let r = self
                    .get(url, headers, range.as_ref().map(|r| format!("bytes={}-{}", r.start, r.end.saturating_sub(1))))
                    .await?;
                let want = r.content_length();
                let mut out = File::create(&tmp)?;
                let mut body = r.bytes_stream();
                while let Some(b) = self.next(&mut body).await? {
                    std::io::Write::write_all(&mut out, &b)?;
                    here += b.len() as i64;
                    counter.done.fetch_add(b.len() as i64, Ordering::Relaxed);
                }
                if here == 0 || want.is_some_and(|w| w as i64 != here) {
                    return Err(Error::Broken("A piece came incomplete".into()));
                }
                std::fs::rename(&tmp, to)?;
                Ok(())
            }
            .await;
            match got {
                Ok(()) => return Ok(()),
                Err(e) => {
                    counter.done.fetch_sub(here, Ordering::Relaxed);
                    again(e, &mut failures).await?;
                }
            }
        }
    }
}

/// Blocks really used, not the length: part files are made at full length first.
fn on_disk(p: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(p).map_or(0, |m| m.blocks() * 512)
    }
    #[cfg(not(unix))]
    std::fs::metadata(p).map_or(0, |m| m.len())
}
