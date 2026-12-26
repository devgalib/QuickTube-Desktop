//! Pictures of videos: asked for in the right size, read and decoded in the background, kept in a limited memory and
//! disk cache. Corners are cut while decoding, which costs nothing while drawing.
use crate::app;
use image::imageops::FilterType;
use image::{RgbaImage, imageops};
use qt_common::{dirs, urls};
use sha2::{Digest, Sha256};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const MEMORY: usize = 64 << 20;
const DISK: u64 = 200 << 20;
const WORKERS: usize = 8;
/// More waiting than this and the oldest (scrolled away long ago) are dropped.
const WAITING: usize = 90;

/// How a picture is shown: pixels at normal scale, and how round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    Tile,
    Row,
    /// A song or playlist cover.
    Square,
    SmallSquare,
    Tall,
    Round,
    Large,
    /// A video's cover in the player.
    Wide,
    Banner,
}
impl Shape {
    fn size(self) -> (u32, u32, f32) {
        match self {
            Self::Tile => (344, 194, 13.0),
            Self::Row => (160, 90, 9.0),
            Self::Square => (200, 200, 13.0),
            Self::SmallSquare => (64, 64, 8.0),
            Self::Tall => (190, 338, 12.0),
            Self::Round => (150, 150, 75.0),
            Self::Large => (480, 480, 0.0),
            Self::Wide => (960, 540, 0.0),
            Self::Banner => (1200, 194, 14.0),
        }
    }
}

type Key = (String, Shape);
type Then = Box<dyn Fn()>;
struct Job {
    key: Key,
    scale: f32,
}
struct Queue {
    jobs: Mutex<VecDeque<Job>>,
    wake: tokio::sync::Notify,
}

pub struct Pictures {
    kept: RefCell<HashMap<Key, (Image, usize, u64)>>,
    /// Newest use last; entries of an older use are skipped.
    order: RefCell<VecDeque<(Key, u64)>>,
    bytes: Cell<usize>,
    clock: Cell<u64>,
    waiting: RefCell<HashMap<Key, Vec<Then>>>,
    missing: RefCell<HashSet<Key>>,
    queue: Arc<Queue>,
    pub scale: Cell<f32>,
}

impl Pictures {
    pub fn new(rt: &tokio::runtime::Handle, http: qt_net::Http) -> Self {
        let queue = Arc::new(Queue { jobs: Mutex::default(), wake: tokio::sync::Notify::new() });
        for _ in 0..WORKERS {
            let (q, http) = (queue.clone(), http.clone());
            rt.spawn(async move {
                loop {
                    let job = q.jobs.lock().unwrap_or_else(|e| e.into_inner()).pop_back();
                    let Some(job) = job else {
                        q.wake.notified().await;
                        continue;
                    };
                    let bytes = match fetch(&http, &job.key.0, job.key.1, job.scale).await {
                        Some(b) => b,
                        None => {
                            app::on_ui(move |a| a.pictures.done(job.key, None));
                            continue;
                        }
                    };
                    let (shape, scale) = (job.key.1, job.scale);
                    let made = tokio::task::spawn_blocking(move || decode(&bytes, shape, scale)).await.ok().flatten();
                    app::on_ui(move |a| a.pictures.done(job.key, made));
                }
            });
        }
        Self {
            kept: RefCell::default(),
            order: RefCell::default(),
            bytes: Cell::new(0),
            clock: Cell::new(0),
            waiting: RefCell::default(),
            missing: RefCell::default(),
            queue,
            scale: Cell::new(1.0),
        }
    }

    /// The picture, or None now and `then` when it has come.
    pub fn get(&self, url: &str, shape: Shape, then: impl Fn() + 'static) -> Option<Image> {
        if url.is_empty() {
            return None;
        }
        let key = (url.to_string(), shape);
        let now = self.clock.get() + 1;
        self.clock.set(now);
        if let Some(k) = self.kept.borrow_mut().get_mut(&key) {
            k.2 = now;
            self.order.borrow_mut().push_back((key, now));
            return Some(k.0.clone());
        }
        if self.missing.borrow().contains(&key) {
            return None;
        }
        let mut waiting = self.waiting.borrow_mut();
        if let Some(w) = waiting.get_mut(&key) {
            if w.len() < 8 {
                w.push(Box::new(then));
            }
            return None;
        }
        waiting.insert(key.clone(), vec![Box::new(then)]);
        let mut jobs = self.queue.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.push_back(Job { key, scale: self.scale.get() });
        while jobs.len() > WAITING {
            if let Some(old) = jobs.pop_front() {
                waiting.remove(&old.key);
            }
        }
        drop(jobs);
        self.queue.wake.notify_one();
        None
    }

    fn done(&self, key: Key, made: Option<SharedPixelBuffer<Rgba8Pixel>>) {
        let then = self.waiting.borrow_mut().remove(&key).unwrap_or_default();
        let Some(b) = made else {
            self.missing.borrow_mut().insert(key);
            return;
        };
        let size = b.as_bytes().len();
        self.kept.borrow_mut().insert(key.clone(), (Image::from_rgba8_premultiplied(b), size, self.clock.get()));
        self.order.borrow_mut().push_back((key, self.clock.get()));
        self.bytes.set(self.bytes.get() + size);
        self.trim(MEMORY);
        then.iter().for_each(|t| t());
    }

    fn trim(&self, limit: usize) {
        let (mut kept, mut order) = (self.kept.borrow_mut(), self.order.borrow_mut());
        while self.bytes.get() > limit || order.len() > 20_000 {
            let Some((key, used)) = order.pop_front() else { return };
            if kept.get(&key).is_some_and(|k| k.2 == used)
                && let Some((_, size, _)) = kept.remove(&key)
            {
                self.bytes.set(self.bytes.get() - size);
            }
        }
    }
    /// Online again, or a file came: what failed may work now.
    pub fn try_again(&self) {
        self.missing.borrow_mut().clear();
    }
    pub fn forget_all(&self) {
        self.trim(0);
        self.try_again();
    }
}

/// Addresses to try, best first: YouTube has each picture in several sizes, some without black bars.
fn sizes_of(url: &str, shape: Shape, scale: f32) -> Vec<String> {
    let want = shape.size().0 as f32 * scale;
    if (url.contains("googleusercontent.com") || url.contains("ggpht.com"))
        && let Some(at) = url.rfind("=w").or_else(|| url.rfind("=s"))
    {
        let n = (want as u32).next_multiple_of(60);
        let sized = if shape == Shape::Banner { url.to_string() } else { format!("{}=w{n}-h{n}-l90-rj", &url[..at]) };
        return vec![sized, url.to_string()];
    }
    let id = url.contains("ytimg.com/vi").then(|| url.split('/').nth(4)).flatten().filter(|i| i.len() == 11);
    match id {
        // Vertical ones are only right in the picture YouTube named.
        Some(id) if shape != Shape::Tall => {
            let of = |n: &str| format!("https://i.ytimg.com/vi/{id}/{n}.jpg");
            if want > 330.0 {
                vec![of("hq720"), url.to_string(), of("mqdefault")]
            } else {
                vec![of("mqdefault"), url.to_string()]
            }
        }
        _ => vec![url.to_string()],
    }
}

fn cached(url: &str) -> PathBuf {
    let h = Sha256::digest(url.as_bytes());
    let name: String = h.iter().take(16).map(|b| format!("{b:02x}")).collect();
    dirs::cache().join("pictures").join(name)
}

async fn fetch(http: &qt_net::Http, url: &str, shape: Shape, scale: f32) -> Option<Vec<u8>> {
    if let Some(path) = url.strip_prefix("file:") {
        return local(Path::new(path)).await;
    }
    let list = sizes_of(url, shape, scale);
    for u in &list {
        if let Ok(b) = tokio::fs::read(cached(u)).await {
            // Used again: the newest files stay when the folder is tidied.
            if let Ok(f) = std::fs::File::options().append(true).open(cached(u)) {
                let _ = f.set_modified(SystemTime::now());
            }
            return Some(b);
        }
    }
    for u in list.iter().filter(|u| urls::is_web_link(u)) {
        let site = if urls::host(u).is_some_and(|h| urls::on_domain(&h, "hdslb.com")) {
            "https://www.bilibili.com/"
        } else {
            ""
        };
        let referer = [("Referer", site)];
        let headers = qt_net::headers(if site.is_empty() { &[] } else { &referer });
        let got = tokio::time::timeout(Duration::from_secs(20), http.get_bytes(u, &headers, 8 << 20)).await;
        if let Ok(Ok(b)) = got
            && b.len() > 100
        {
            let p = cached(u);
            let _ = tokio::fs::create_dir_all(p.parent()?).await;
            let _ = tokio::fs::write(&p, &b).await;
            return Some(b);
        }
    }
    None
}

/// A picture on this computer, or a moment of a video.
async fn local(path: &Path) -> Option<Vec<u8>> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    let mime = qt_download::library::mime_of(&path.to_string_lossy()).unwrap_or_default();
    if mime.starts_with("image/") || path.extension().is_none() {
        return if meta.len() < 60 << 20 { tokio::fs::read(path).await.ok() } else { None };
    }
    let kept = cached(&format!("{}|{}", path.display(), meta.len()));
    if let Ok(b) = tokio::fs::read(&kept).await {
        return Some(b).filter(|b| !b.is_empty());
    }
    let _ = tokio::fs::create_dir_all(kept.parent()?).await;
    // The same file may be asked for in two sizes at once.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    if let Ok(b) = tokio::fs::read(&kept).await {
        return Some(b).filter(|b| !b.is_empty());
    }
    let part = kept.with_extension("jpg");
    let info = qt_download::ffmpeg::info(path).await?;
    let at = (info.duration_sec * 0.12).min(60.0);
    // A song's cover is its only picture, at the start.
    let mut a: Vec<String> = Vec::new();
    if mime.starts_with("video/") {
        a.extend(["-ss".into(), format!("{at:.2}")]);
    }
    a.extend(["-i".into(), path.to_string_lossy().into_owned(), "-an".into(), "-frames:v".into(), "1".into()]);
    a.extend([
        "-vf".into(),
        "scale='min(720,iw)':-2".into(),
        "-q:v".into(),
        "4".into(),
        part.to_string_lossy().into_owned(),
    ]);
    if qt_download::ffmpeg::run(&a, |_, _| {}).await.is_err() {
        // Most songs have no cover: an empty file remembers it, so it isn't looked for at every start.
        let _ = tokio::fs::write(&kept, b"").await;
        return None;
    }
    tokio::fs::rename(&part, &kept).await.ok()?;
    tokio::fs::read(&kept).await.ok()
}

pub fn open(bytes: &[u8]) -> Option<RgbaImage> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(400 << 20);
    r.limits(limits);
    let mut d = r.into_decoder().ok()?;
    let turn = image::ImageDecoder::orientation(&mut d).ok();
    let mut i = image::DynamicImage::from_decoder(d).ok()?;
    if let Some(t) = turn {
        i.apply_orientation(t);
    }
    Some(i.into_rgba8())
}

fn decode(bytes: &[u8], shape: Shape, scale: f32) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let img = open(bytes)?;
    let (w, h, r) = shape.size();
    let scale = if scale > 1.05 { scale.min(2.0) } else { 1.0 };
    let (w, h) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
    let (iw, ih) = img.dimensions();
    // The middle part with the right shape, never blown up.
    let k = (iw as f32 / w as f32).min(ih as f32 / h as f32);
    let (cw, ch) = (((w as f32 * k) as u32).clamp(1, iw), ((h as f32 * k) as u32).clamp(1, ih));
    let part = imageops::crop_imm(&img, (iw - cw) / 2, (ih - ch) / 2, cw, ch).to_image();
    let mut out = if k > 1.02 { imageops::resize(&part, w, h, FilterType::Triangle) } else { part };
    let (ow, oh) = out.dimensions();
    round(&mut out, r * ow as f32 / shape.size().0 as f32);
    for p in out.pixels_mut().filter(|p| p.0[3] < 255) {
        let a = u32::from(p.0[3]);
        for c in &mut p.0[..3] {
            *c = (u32::from(*c) * a / 255) as u8;
        }
    }
    Some(SharedPixelBuffer::clone_from_slice(out.as_raw(), ow, oh))
}

fn round(img: &mut RgbaImage, r: f32) {
    let (w, h) = img.dimensions();
    let n = r.ceil() as u32;
    for y in 0..n.min(h) {
        for x in 0..n.min(w) {
            let d = ((r - x as f32 - 0.5).powi(2) + (r - y as f32 - 0.5).powi(2)).sqrt();
            let keep = (r - d + 0.5).clamp(0.0, 1.0);
            if keep < 1.0 {
                for (px, py) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                    let a = &mut img.get_pixel_mut(px, py).0[3];
                    *a = (f32::from(*a) * keep) as u8;
                }
            }
        }
    }
}

/// The colour a picture mostly has, for the music player's background.
pub fn main_colour(i: &Image) -> Option<slint::Color> {
    let b = i.to_rgba8_premultiplied()?;
    let (mut sum, mut weight) = ([0f32; 3], 0f32);
    for p in b.as_slice().iter().step_by(37) {
        let (r, g, b) = (f32::from(p.r), f32::from(p.g), f32::from(p.b));
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        // Strong colours say more than grey ones.
        let k = 0.05 + (hi - lo) / 255.0 * (hi / 255.0);
        sum = [sum[0] + r * k, sum[1] + g * k, sum[2] + b * k];
        weight += k;
    }
    (weight > 0.0)
        .then(|| slint::Color::from_rgb_u8((sum[0] / weight) as u8, (sum[1] / weight) as u8, (sum[2] / weight) as u8))
}

/// Keeps the folder under its limit: the pictures not used for longest go first.
pub fn tidy(limit: u64) -> u64 {
    let Ok(dir) = std::fs::read_dir(dirs::cache().join("pictures")) else { return 0 };
    let mut l: Vec<_> = dir
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.metadata().ok()?.len(), e.path())))
        .collect();
    let mut total: u64 = l.iter().map(|f| f.1).sum();
    l.sort();
    for (_, size, path) in l {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
    total
}
pub fn tidy_to_limit() {
    tidy(DISK);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn asks_youtube_for_the_right_size() {
        let u = "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg?sqp=x";
        assert!(sizes_of(u, Shape::Row, 1.0)[0].ends_with("/mqdefault.jpg"));
        assert!(sizes_of(u, Shape::Tile, 1.5)[0].ends_with("/hq720.jpg"));
        assert_eq!(
            sizes_of("https://yt3.ggpht.com/abc=s88-c-k", Shape::Round, 1.0)[0],
            "https://yt3.ggpht.com/abc=w180-h180-l90-rj"
        );
        assert_eq!(sizes_of("https://x.y/a.jpg", Shape::Tile, 1.0), ["https://x.y/a.jpg"]);
    }
    #[test]
    fn decodes_to_shape_with_round_corners() {
        let mut png = Vec::new();
        let img = RgbaImage::from_pixel(1280, 720, image::Rgba([200, 10, 10, 255]));
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let b = decode(&png, Shape::Tile, 1.0).unwrap();
        assert_eq!((b.width(), b.height()), (344, 194));
        assert_eq!((b.as_slice()[0].a, b.as_slice()[172].a), (0, 255));
        assert!(decode(b"not a picture", Shape::Tile, 1.0).is_none());
    }
}
