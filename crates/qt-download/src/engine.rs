//! The queue. It lives in the database, so unfinished downloads go on after a restart, a crash or a lost connection.
use crate::fetch::{Counter, Fetcher, Limiter};
use crate::{Error, Result, chunks, finish};
use futures_util::future::BoxFuture;
use qt_common::{branding, dirs, errors, urls};
use qt_extract::{Found, LinkResolver};
use qt_model::*;
use qt_net::{Http, relay::Relay};
use qt_store::{SameAs, SettingsStore, Store};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, OnceCell, watch};
use tokio::task::AbortHandle;

/// Looks a page up. The app uses [`LinkResolver`]; tests use their own.
pub trait Links: Send + Sync + 'static {
    /// `fresh`: earlier answers don't count (their addresses expired).
    fn find<'a>(&'a self, url: &'a str, session: &'a [(String, String)], fresh: bool) -> BoxFuture<'a, Found>;
    /// Only a video's caption tracks.
    fn captions<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Vec<SubtitleTrack>> {
        Box::pin(async { self.find(url, &[], false).await.subtitles })
    }
}
impl Links for LinkResolver {
    fn find<'a>(&'a self, url: &'a str, session: &'a [(String, String)], fresh: bool) -> BoxFuture<'a, Found> {
        if fresh {
            self.youtube.forget(url);
        }
        Box::pin(self.resolve(url, session))
    }
    fn captions<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Vec<SubtitleTrack>> {
        // The quick look has them; the complete one can take five seconds.
        Box::pin(async {
            match self.youtube.quick(url).await {
                Some(d) => d.subtitles,
                None => self.find(url, &[], false).await.subtitles,
            }
        })
    }
}

pub struct Config {
    pub parts: PathBuf,
    /// Where files go when Settings names no folder.
    pub downloads: PathBuf,
    /// Whether the computer is online at all.
    pub online: fn() -> BoxFuture<'static, bool>,
    pub tick: Duration,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            parts: dirs::parts(),
            downloads: dirs::downloads(),
            online: || Box::pin(online()),
            tick: Duration::from_secs(15),
        }
    }
}

async fn online() -> bool {
    let reach = |host: &'static str| async move {
        matches!(
            tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect((host, 443))).await,
            Ok(Ok(_))
        )
    };
    reach("www.youtube.com").await || reach("github.com").await
}

struct Running {
    abort: AbortHandle,
    ended: watch::Receiver<bool>,
}

pub(crate) struct Inner {
    pub(crate) store: Store,
    pub(crate) settings: SettingsStore,
    pub(crate) fetcher: Fetcher,
    pub(crate) links: Arc<dyn Links>,
    pub(crate) config: Config,
    relay: OnceCell<Relay>,
    running: Mutex<HashMap<i64, Running>>,
    speeds: Mutex<HashMap<i64, i64>>,
    wake: Notify,
    /// Choosing a free name and saving it must not be interleaved.
    naming: Mutex<()>,
    finished: tokio::sync::broadcast::Sender<i64>,
    /// Held as long as the engine lives.
    _only: std::fs::File,
}

#[derive(Clone)]
pub struct Engine(pub(crate) Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Inner {
    pub(crate) async fn relay(&self) -> Result<&Relay> {
        Ok(self.relay.get_or_try_init(|| Relay::start(self.fetcher.http.clone())).await?)
    }
    pub(crate) fn part(&self, id: i64, name: &str) -> PathBuf {
        self.config.parts.join(format!("task-{id}{name}"))
    }
    /// Everything a download left in the parts folder.
    pub(crate) fn delete_parts(&self, id: i64) {
        let (dot, dash) = (format!("task-{id}."), format!("task-{id}-"));
        for e in std::fs::read_dir(&self.config.parts).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&dot) || name.starts_with(&dash) {
                let p = e.path();
                let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            }
        }
    }
    /// The download folder, or the usual one when it can't be written to (an unplugged drive).
    pub(crate) fn folder(&self) -> PathBuf {
        let own = self.settings.get().download_dir;
        let dir = PathBuf::from(&own);
        if !own.is_empty() && dir.is_absolute() && std::fs::create_dir_all(&dir).is_ok() && writable(&dir) {
            return dir;
        }
        self.config.downloads.clone()
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".quicktube-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// "a.mp4", "a (1).mp4", … the first name neither on the disk nor promised to another download.
pub(crate) fn free_name(dir: &Path, stem: &str, ext: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let dot = if ext.is_empty() { "" } else { "." };
    (0u32..)
        .map(|n| dir.join(if n == 0 { format!("{stem}{dot}{ext}") } else { format!("{stem} ({n}){dot}{ext}") }))
        .find(|p| !p.exists() && !taken(p))
        .unwrap_or_else(|| dir.join(stem))
}

impl Engine {
    /// Starts the queue: what was running when the app stopped is queued again.
    pub fn start(
        store: Store,
        settings: SettingsStore,
        http: Http,
        links: Arc<dyn Links>,
        config: Config,
    ) -> Result<Self> {
        std::fs::create_dir_all(&config.parts)?;
        let only = std::fs::File::create(config.parts.with_extension("lock"))?;
        fs4::FileExt::try_lock(&only).map_err(|_| Error::Busy)?;
        let limiter = Arc::new(Limiter::default());
        limiter.set(i64::from(settings.get().speed_limit_kbps) * 1024);
        let e = Self(Arc::new(Inner {
            store,
            settings,
            fetcher: Fetcher { http, limiter },
            links,
            config,
            relay: OnceCell::new(),
            running: Mutex::default(),
            speeds: Mutex::default(),
            wake: Notify::new(),
            naming: Mutex::default(),
            finished: tokio::sync::broadcast::channel(64).0,
            _only: only,
        }));
        for t in e.0.store.downloads_by_status(&[
            DownloadStatus::Running,
            DownloadStatus::Merging,
            DownloadStatus::WaitingNetwork,
        ])? {
            e.0.store.set_status(t.id, DownloadStatus::Queued, None)?;
        }
        e.sweep_parts()?;
        tokio::spawn(schedule(Arc::downgrade(&e.0)));
        Ok(e)
    }

    pub fn store(&self) -> &Store {
        &self.0.store
    }
    /// The ids of downloads as they finish or fail.
    pub fn finished(&self) -> tokio::sync::broadcast::Receiver<i64> {
        self.0.finished.subscribe()
    }
    /// Bytes per second right now, over the last two seconds.
    pub fn speed(&self, id: i64) -> i64 {
        lock(&self.0.speeds).get(&id).copied().unwrap_or(0)
    }
    /// After the speed limit or the number of downloads at once was changed.
    pub fn settings_changed(&self) {
        self.0.fetcher.limiter.set(i64::from(self.0.settings.get().speed_limit_kbps) * 1024);
        self.0.wake.notify_one();
    }

    /// Parts whose download is no longer in the list (the app was killed while deleting one).
    fn sweep_parts(&self) -> Result<()> {
        for e in std::fs::read_dir(&self.0.config.parts)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_prefix("task-").and_then(|n| n.split(['.', '-']).next()?.parse::<i64>().ok())
            else {
                continue;
            };
            if self.0.store.download(id)?.is_none_or(|t| t.status == DownloadStatus::Completed) {
                self.0.delete_parts(id);
            }
        }
        Ok(())
    }

    pub fn enqueue(&self, r: &DownloadRequest) -> Result<i64> {
        let i = &self.0;
        let mut dir = i.folder();
        if let Some(f) = r.folder.as_deref().map(|f| urls::safe_file_name(f, 80)).filter(|f| !f.is_empty()) {
            dir.push(f);
        }
        std::fs::create_dir_all(&dir)?;
        let quality = r.quality.as_deref().map(|q| format!("({})", urls::safe_file_name(q, 20))).unwrap_or_default();
        // 255 bytes is the most a file name can have; captions add ".en-US.srt", other copies " (12)".
        let room = 225usize.saturating_sub(quality.len() + branding::FILE_SUFFIX.len() + r.ext.len());
        let stem = branding::file_name(&format!("{}{quality}", urls::safe_file_name(&r.title, room)));
        let _guard = lock(&i.naming);
        let path = free_name(&dir, &stem, &r.ext, |p| i.store.path_taken(&p.to_string_lossy()).unwrap_or(false));
        let id = i.store.save_download(&DownloadTask {
            title: r.title.clone(),
            page_url: r.page_url.clone(),
            source_host: r.page_url.as_deref().or(Some(&r.url)).and_then(urls::host),
            thumbnail: r.thumbnail.clone(),
            url: r.url.clone(),
            audio_url: r.audio_url.clone(),
            file_path: path.to_string_lossy().into_owned(),
            mime_type: r.mime_type.clone(),
            content: ContentType::from_mime(&r.mime_type),
            quality: r.quality.clone(),
            total_bytes: r.size_bytes,
            audio_total_bytes: if r.audio_url.is_some() { r.audio_size_bytes } else { 0 },
            duration_sec: r.duration_sec,
            created_at: now_ms(),
            headers: r.headers.clone(),
            protocol: r.protocol,
            extract_audio: r.extract_audio,
            clip_start_ms: r.clip_start_ms,
            clip_end_ms: r.clip_end_ms,
            slide_images: r.images.clone(),
            start_after: r.start_after,
            extras: r.extras.clone(),
            ..Default::default()
        })?;
        i.wake.notify_one();
        Ok(id)
    }

    /// The same video in the same quality, finished (and its file still there) or on its way.
    pub fn find_existing(&self, r: &DownloadRequest) -> Result<Option<DownloadTask>> {
        let page = r.page_url.as_deref().filter(|p| urls::names_one_media(p));
        let host = r.page_url.as_deref().and_then(urls::host);
        let known = r.page_url.as_deref().is_some_and(urls::has_stable_media_id);
        let title = Some(r.title.as_str()).filter(|t| !known && !urls::is_generic_title(t));
        let file = urls::media_file_key(&r.url);
        let same = self.0.store.find_same(&SameAs {
            page,
            title,
            host: host.as_deref(),
            quality: r.quality.as_deref(),
            file: file.as_deref(),
        })?;
        Ok(same.filter(|t| match t.status {
            DownloadStatus::Completed => Path::new(&t.file_path).exists(),
            DownloadStatus::Failed => false,
            _ => true,
        }))
    }

    pub fn pause(&self, id: i64) -> Result<()> {
        use DownloadStatus::*;
        if self.0.store.move_status(id, &[Queued, Running, Merging, WaitingNetwork], Paused)?
            && let Some(r) = lock(&self.0.running).get(&id)
        {
            r.abort.abort();
        }
        Ok(())
    }
    /// Also "Retry" and "Start now" for a download planned for later.
    pub fn resume(&self, id: i64) -> Result<()> {
        use DownloadStatus::*;
        if let Some(mut t) = self.0.store.download(id)? {
            if t.start_after > 0 {
                t.start_after = 0;
                self.0.store.save_download(&t)?;
            }
            self.0.store.move_status(id, &[Paused, Failed, WaitingNetwork], Queued)?;
            self.0.wake.notify_one();
        }
        Ok(())
    }
    pub fn pause_all(&self) -> Result<()> {
        use DownloadStatus::*;
        for t in self.0.store.downloads_by_status(&[Queued, Running, Merging, WaitingNetwork])? {
            self.pause(t.id)?;
        }
        Ok(())
    }
    pub fn resume_all(&self) -> Result<()> {
        for t in self.0.store.downloads_by_status(&[DownloadStatus::Paused, DownloadStatus::Failed])? {
            self.0.store.move_status(
                t.id,
                &[DownloadStatus::Paused, DownloadStatus::Failed],
                DownloadStatus::Queued,
            )?;
        }
        self.0.wake.notify_one();
        Ok(())
    }

    /// Stops an unfinished download and removes all it left.
    pub async fn cancel(&self, id: i64) -> Result<()> {
        self.pause(id)?;
        self.stopped(id).await;
        if self.0.store.download(id)?.is_some_and(|t| t.status != DownloadStatus::Completed) {
            self.0.store.delete_downloads(&[id])?;
            self.0.delete_parts(id);
        }
        Ok(())
    }

    /// Until nothing writes to this download's files any more.
    async fn stopped(&self, id: i64) {
        let ended = lock(&self.0.running).get(&id).map(|r| r.ended.clone());
        if let Some(mut e) = ended {
            let _ = e.wait_for(|e| *e).await;
        }
    }

    /// Stops everything for closing the app; the queue goes on at the next start.
    pub async fn shut_down(&self) {
        let all: Vec<_> = lock(&self.0.running).values().map(|r| (r.abort.clone(), r.ended.clone())).collect();
        for (a, _) in &all {
            a.abort();
        }
        for (_, mut e) in all {
            let _ = e.wait_for(|e| *e).await;
        }
    }
}

async fn schedule(engine: std::sync::Weak<Inner>) {
    loop {
        let Some(i) = engine.upgrade() else { return };
        if let Err(e) = pump(&i).await {
            log::error!("download queue: {e}");
        }
        let tick = i.config.tick;
        tokio::select! {
            () = i.wake.notified() => {}
            () = tokio::time::sleep(tick) => {}
        }
    }
}

async fn pump(i: &Arc<Inner>) -> Result<()> {
    let waiting = i.store.downloads_by_status(&[DownloadStatus::WaitingNetwork])?;
    if !waiting.is_empty() && (i.config.online)().await {
        for t in waiting {
            i.store.move_status(t.id, &[DownloadStatus::WaitingNetwork], DownloadStatus::Queued)?;
        }
    }
    let max = i.settings.get().max_tasks.clamp(1, 8) as usize;
    let mut queued = i.store.downloads_by_status(&[DownloadStatus::Queued])?;
    queued.sort_by_key(|t| t.id);
    for t in queued {
        let mut running = lock(&i.running);
        if running.len() >= max {
            break;
        }
        // A download paused a moment ago may still be closing its files.
        if running.contains_key(&t.id) || download_later::waiting(t.start_after, now_ms()) {
            continue;
        }
        if !i.store.move_status(t.id, &[DownloadStatus::Queued], DownloadStatus::Running)? {
            continue;
        }
        let (tx, ended) = watch::channel(false);
        let work = tokio::spawn(work(i.clone(), t.id));
        running.insert(t.id, Running { abort: work.abort_handle(), ended });
        drop(running);
        let i = i.clone();
        tokio::spawn(async move {
            if work.await.is_err_and(|e| e.is_panic()) {
                let _ = i.store.set_status(t.id, DownloadStatus::Failed, Some(&errors::friendly("")));
            }
            lock(&i.running).remove(&t.id);
            lock(&i.speeds).remove(&t.id);
            let _ = tx.send(true);
            i.wake.notify_one();
        });
    }
    Ok(())
}

/// One download from start to finish, and its outcome in the database.
async fn work(i: Arc<Inner>, id: i64) {
    let mut renewed = false;
    loop {
        let Ok(Some(task)) = i.store.download(id) else { return };
        let e = match finish::run(&i, &task).await {
            Ok(()) => {
                let _ = i.finished.send(id);
                return;
            }
            Err(e) => e,
        };
        let expired = matches!(e, Error::Expired | Error::Changed | Error::Net(qt_net::Error::Http(403 | 404 | 410)));
        if expired && !renewed && renew(&i, &task).await {
            renewed = true;
            continue;
        }
        let now = [DownloadStatus::Running, DownloadStatus::Merging];
        if matches!(e, Error::Net(qt_net::Error::Offline | qt_net::Error::Timeout)) && !(i.config.online)().await {
            let _ = i.store.move_status(id, &now, DownloadStatus::WaitingNetwork);
            return;
        }
        log::info!("download {id} failed: {}", kind(&e));
        let fail = || -> qt_store::Result<()> {
            if i.store.move_status(id, &now, DownloadStatus::Failed)? {
                i.store.set_status(id, DownloadStatus::Failed, Some(&errors::friendly(&e.to_string())))?;
            }
            Ok(())
        };
        if fail().is_err() {
            // The database is on the full disk too: make room for it.
            i.delete_parts(id);
            let _ = fail();
        }
        let _ = i.finished.send(id);
        return;
    }
}

/// For the log: never an address or a name.
fn kind(e: &Error) -> String {
    match e {
        Error::Net(qt_net::Error::Http(c)) => format!("HTTP {c}"),
        Error::Net(_) => "network".into(),
        Error::Io(e) => format!("disk: {:?}", e.kind()),
        Error::Store(_) => "database".into(),
        e => e.to_string(),
    }
}

/// Looks the page up again and takes the same format's new address. What is downloaded already stays: the pieces are
/// used again when the file has the same size.
async fn renew(i: &Inner, t: &DownloadTask) -> bool {
    let Some(page) = t.page_url.as_deref().filter(|p| urls::is_web_link(p) && *p != t.url) else { return false };
    let cookie: Vec<_> = t.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("cookie")).cloned().collect();
    let found = i.links.find(page, &cookie, true).await;
    let Some(o) = same_format(&found.options, t) else { return false };
    let mut t = t.clone();
    if t.slide_images.is_empty() || !o.images.is_empty() {
        t.url = o.url.clone();
        t.slide_images = o.images.clone();
    }
    if t.audio_url.is_some() {
        t.audio_url = o.audio_url.clone();
    }
    t.protocol = o.protocol;
    if let Some(x) = &mut t.extras {
        let of = |l: &str| found.audio_languages.iter().find(|a| a.language == l).map(|a| a.url.clone());
        for a in &mut x.audio {
            a.url = of(&a.language).unwrap_or(std::mem::take(&mut a.url));
        }
        if let Some(u) = x.main_language.as_deref().and_then(of) {
            if t.audio_url.is_some() {
                t.audio_url = Some(u);
            } else if o.kind == FormatKind::Audio && !o.extract_audio {
                t.url = u;
            }
        }
    }
    if !found.headers.is_empty() {
        t.headers = found.headers.clone();
        t.headers.extend(cookie.into_iter().filter(|_| qt_net::header_of(&found.headers, "Cookie").is_none()));
    }
    i.store.download(t.id).is_ok_and(|now| now.is_some_and(|n| n.status.is_active()))
        && i.store.save_download(&t).is_ok()
}

fn itag(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("itag=").or_else(|| url.split_once("/itag/"))?;
    Some(rest.split(['&', '/']).next().unwrap_or_default())
}

fn same_format<'a>(options: &'a [DownloadOption], t: &DownloadTask) -> Option<&'a DownloadOption> {
    let image = t.content == ContentType::Image;
    let audio = t.content == ContentType::Audio;
    let kind = if image {
        FormatKind::Image
    } else if audio {
        FormatKind::Audio
    } else {
        FormatKind::Video
    };
    let of: Vec<&DownloadOption> = options.iter().filter(|o| o.kind == kind).collect();
    let path = |u: &str| u.split('?').next().unwrap_or_default().rsplit('/').next().unwrap_or_default().to_string();
    if image {
        return of
            .iter()
            .find(|o| path(&o.url) == path(&t.url))
            .or(if of.len() == 1 { of.first() } else { None })
            .copied();
    }
    if !t.slide_images.is_empty() {
        return of.into_iter().find(|o| !o.images.is_empty());
    }
    if let Some(o) =
        itag(&t.url).and_then(|i| of.iter().find(|o| itag(&o.url) == Some(i) && o.extract_audio == t.extract_audio))
    {
        return Some(o);
    }
    if audio {
        let ext = t.file_path.rsplit('.').next().unwrap_or_default();
        let from = if matches!(ext, "opus" | "webm") { "webm" } else { "m4a" };
        return of
            .iter()
            .filter(|o| o.extract_audio == t.extract_audio)
            .min_by_key(|o| (o.ext != ext, o.ext != from, -o.bitrate))
            .or(of.first())
            .copied();
    }
    let height: i32 = t.quality.as_deref().and_then(|q| q.trim_end_matches('p').parse().ok()).unwrap_or(0);
    of.into_iter()
        .filter(|o| !o.extract_audio)
        .min_by_key(|o| ((o.height - height).abs(), (o.size_bytes != t.total_bytes) as u8))
}

/// Writes the counters to the database twice a second while `work` runs, and keeps the speed.
pub(crate) async fn watched<T>(
    i: &Inner,
    id: i64,
    counters: &[Arc<Counter>],
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    let save = |seen: &mut std::collections::VecDeque<(Instant, i64)>| {
        let sum = |c: &[Arc<Counter>]| c.iter().map(|c| c.done.load(Ordering::Relaxed)).sum::<i64>();
        let total = |c: &[Arc<Counter>]| c.iter().map(|c| c.total.load(Ordering::Relaxed).max(0)).sum::<i64>();
        let (video, audio) = counters.split_at(counters.len().min(1));
        let now = sum(counters);
        seen.push_back((Instant::now(), now));
        while seen.len() > 5 {
            seen.pop_front();
        }
        if let Some((t, b)) = seen.front().filter(|_| seen.len() > 1) {
            lock(&i.speeds).insert(id, ((now - b).max(0) as f64 / t.elapsed().as_secs_f64().max(0.1)) as i64);
        }
        let known = if total(video) > 0 { total(video) } else { -1 };
        let _ = i.store.set_transfer(id, sum(video), sum(audio), known, total(audio));
    };
    tokio::pin!(work);
    let mut seen = std::collections::VecDeque::from([(Instant::now(), 0)]);
    let mut first = true;
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.tick().await;
    let r = loop {
        tokio::select! {
            r = &mut work => break r,
            _ = tick.tick() => {
                // What was there from an earlier run isn't speed.
                if std::mem::take(&mut first) {
                    seen.clear();
                }
                save(&mut seen);
            }
        }
    };
    save(&mut seen);
    lock(&i.speeds).remove(&id);
    r
}

pub(crate) fn forget_part(p: &Path) {
    let _ = std::fs::remove_file(p);
    let _ = std::fs::remove_file(chunks::state_file(p));
}
