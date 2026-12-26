//! Lists of videos for the screen. A card's picture is asked for only when the card is seen.
use crate::app::App;
use crate::pictures::{Pictures, Shape};
use crate::text::{many, t};
use crate::ui::Card;
use qt_common::format;
use qt_model::{ItemKind, MediaItem, now_ms};
use slint::{Model, ModelNotify, ModelRc, ModelTracker};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::{Rc, Weak};

#[derive(Clone, Default)]
pub struct Entry {
    pub item: MediaItem,
    pub card: Card,
    pub picture: Option<String>,
    /// Its row in a playlist, a download's id, or whatever the page needs to find it again.
    pub key: String,
}

pub struct CardList {
    items: RefCell<Vec<Entry>>,
    notify: ModelNotify,
    shape: Shape,
    pictures: Rc<Pictures>,
    me: Weak<Self>,
    pub picked: RefCell<BTreeSet<usize>>,
    last: Cell<usize>,
}

impl CardList {
    pub fn new(pictures: &Rc<Pictures>, shape: Shape, items: Vec<Entry>) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            items: RefCell::new(items),
            notify: ModelNotify::default(),
            shape,
            pictures: pictures.clone(),
            me: me.clone(),
            picked: RefCell::default(),
            last: Cell::new(0),
        })
    }
    pub fn model(self: &Rc<Self>) -> ModelRc<Card> {
        ModelRc::from(self.clone() as Rc<dyn Model<Data = Card>>)
    }
    pub fn len(&self) -> usize {
        self.items.borrow().len()
    }
    pub fn get(&self, i: usize) -> Option<Entry> {
        self.items.borrow().get(i).cloned()
    }
    pub fn items(&self) -> Vec<MediaItem> {
        self.items.borrow().iter().map(|e| e.item.clone()).collect()
    }
    pub fn add(&self, more: Vec<Entry>) {
        let (at, n) = (self.len(), more.len());
        self.items.borrow_mut().extend(more);
        self.notify.row_added(at, n);
    }
    pub fn set(&self, items: Vec<Entry>) {
        *self.items.borrow_mut() = items;
        self.picked.borrow_mut().clear();
        self.notify.reset();
    }
    pub fn pick(&self, i: usize, range: bool) -> usize {
        let mut p = self.picked.borrow_mut();
        let l = if range { self.last.get().min(i)..=self.last.get().max(i) } else { i..=i };
        for n in l.filter(|n| *n < self.len()) {
            if range || !p.remove(&n) {
                p.insert(n);
            }
        }
        self.last.set(i);
        let n = p.len();
        drop(p);
        self.notify.reset();
        n
    }
    pub fn pick_all(&self, on: bool) -> usize {
        *self.picked.borrow_mut() = if on { (0..self.len()).collect() } else { BTreeSet::new() };
        self.notify.reset();
        self.picked.borrow().len()
    }
    /// Marks the one that is playing, and nothing else.
    pub fn mark(&self, playing: impl Fn(&str) -> bool) {
        let mut changed = Vec::new();
        for (n, e) in self.items.borrow_mut().iter_mut().enumerate() {
            let now = e.item.kind == ItemKind::Video && playing(&e.item.url);
            if e.card.now != now {
                e.card.now = now;
                changed.push(n);
            }
        }
        changed.into_iter().for_each(|n| self.notify.row_changed(n));
    }
    pub fn chosen(&self) -> Vec<Entry> {
        self.picked.borrow().iter().filter_map(|i| self.get(*i)).collect()
    }
}

impl Model for CardList {
    type Data = Card;
    fn row_count(&self) -> usize {
        self.len()
    }
    fn row_data(&self, row: usize) -> Option<Card> {
        let items = self.items.borrow();
        let e = items.get(row)?;
        let mut c = e.card.clone();
        c.picked = self.picked.borrow().contains(&row);
        if let Some(p) = &e.picture {
            let me = self.me.clone();
            let shape = if e.item.kind == ItemKind::Channel { Shape::Round } else { self.shape };
            let got = self.pictures.get(p, shape, move || {
                if let Some(me) = me.upgrade() {
                    me.notify.row_changed(row);
                }
            });
            c.picture = got.unwrap_or_default();
        }
        Some(c)
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

/// How far each video was watched, by YouTube id or address.
pub type Watched = HashMap<String, f32>;
pub fn watch_key(url: &str) -> String {
    qt_common::urls::youtube_video_id(url).unwrap_or(url).to_string()
}

fn joined(parts: &[String]) -> String {
    parts.iter().filter(|p| !p.trim().is_empty()).cloned().collect::<Vec<_>>().join(" · ")
}

pub fn age_of(i: &MediaItem) -> String {
    if i.published_at > 0 {
        crate::text::counted(&format::ago(i.published_at, now_ms()))
    } else {
        i.upload_date.clone().unwrap_or_default()
    }
}

impl App {
    pub fn entry(&self, i: MediaItem, song: bool) -> Entry {
        let watched = self.watched.borrow().get(&watch_key(&i.url)).copied().unwrap_or(0.0);
        let mut c = Card { title: i.title.as_str().into(), by: i.uploader.as_str().into(), ..Default::default() };
        c.has_by_link = i.uploader_url.is_some();
        match i.kind {
            ItemKind::Channel => {
                c.kind = "channel".into();
                c.by = if i.subscriber_count > 0 {
                    t!("{} subscribers", format::count(i.subscriber_count))
                } else {
                    String::new()
                }
                .into();
                c.has_by_link = false;
            }
            ItemKind::Playlist => {
                c.kind = "playlist".into();
                c.badge =
                    if i.stream_count > 0 { many!(i.stream_count, "1 video", "{} videos") } else { t!("Playlist") }
                        .into();
            }
            ItemKind::Video => {
                c.kind = if song {
                    "song"
                } else if i.is_short {
                    "short"
                } else {
                    "video"
                }
                .into();
                c.live = i.is_live;
                c.badge = if i.is_live {
                    t!("LIVE")
                } else if i.duration_sec > 0 {
                    format::duration(i.duration_sec)
                } else {
                    String::new()
                }
                .into();
                let views = if i.view_count >= 0 {
                    crate::text::counted(&format::views(i.view_count, i.is_live))
                } else {
                    String::new()
                };
                c.info = if song { String::new() } else { joined(&[views, age_of(&i)]) }.into();
                c.watched = if watched > 0.02 { watched.max(0.04) } else { 0.0 };
                c.now = self.play.is_playing(&i.url);
            }
        }
        Entry { picture: i.thumbnail.clone(), card: c, key: i.url.clone(), item: i }
    }
    pub fn entries(&self, l: Vec<MediaItem>, song: bool) -> Vec<Entry> {
        l.into_iter().map(|i| self.entry(i, song)).collect()
    }
}
