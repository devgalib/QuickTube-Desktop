//! Every page that is a grid or list of videos: the feed, search, channels, playlists, history and music.
use crate::app::{App, Route, icon};
use crate::cards::{CardList, Entry};
use crate::home::{from_history, model};
use crate::pictures::Shape;
use crate::popups::Question;
use crate::text::{many, t, tr};
use crate::ui::{self, Cards, ChipData, HeadButton, List, ShelfData};
use chrono::{Datelike, Local, TimeZone};
use qt_common::{format, urls};
use qt_model::{ChannelDetails, ChannelTab, ItemKind, MediaItem, SavedVideo, SearchFilter, Subscription, now_ms};
use qt_store::Topic;
use slint::{ComponentHandle, Image, ModelRc};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Default)]
pub struct Note {
    icon: Image,
    title: String,
    text: String,
    button: String,
}
#[derive(Clone, Default)]
enum Stand {
    #[default]
    Loading,
    Ready,
    Empty(Note),
    Error(Note),
}
#[derive(Default)]
enum More {
    #[default]
    End,
    Search(SearchFilter, String),
    Feed(qt_feed::More),
    Tab(ChannelTab, String),
    Playlist(String),
}
#[derive(Clone, Default)]
struct Head {
    title: String,
    line: String,
    text: String,
    picture: Option<String>,
    round: bool,
    banner: Option<String>,
    buttons: Vec<HeadButton>,
    chips: Vec<String>,
}

pub struct Listing {
    page: String,
    pub arg: String,
    pub id: RefCell<String>,
    head: RefCell<Head>,
    look: Cell<&'static str>,
    number: Cell<bool>,
    pub cards: RefCell<Rc<CardList>>,
    shelves: RefCell<Vec<(ShelfData, Rc<CardList>)>>,
    stand: RefCell<Stand>,
    pub chip: Cell<usize>,
    more: RefCell<More>,
    loading_more: Cell<bool>,
    channel: RefCell<Option<ChannelDetails>>,
    /// Goes up with every new load, so late answers to old questions are dropped.
    turn: Cell<u64>,
}

pub const FILTERS: [(&str, SearchFilter); 6] = [
    ("All", SearchFilter::All),
    ("Videos", SearchFilter::Videos),
    ("Shorts", SearchFilter::Shorts),
    ("Playlists", SearchFilter::Playlists),
    ("Channels", SearchFilter::Channels),
    ("Music", SearchFilter::Music),
];

type MusicRow = (&'static str, &'static str, char);
/// Mood → its shelves: name, what is searched, and P(laylists) or S(ongs). "Artists for you" is made from the songs.
pub const MOODS: [(&str, &[MusicRow]); 10] = [
    (
        "For you",
        &[
            ("Quick picks", "trending songs", 'S'),
            ("Speed dial", "top hits", 'S'),
            ("Artists for you", "", 'A'),
            ("Rediscover", "best songs of all time", 'S'),
            ("Featured playlists", "top hits playlist", 'P'),
            ("New releases", "new songs", 'S'),
            ("Chill & lofi", "lofi chill songs", 'S'),
        ],
    ),
    (
        "Relax",
        &[
            ("Quick picks", "relaxing songs", 'S'),
            ("Calm playlists", "relaxing music playlist", 'P'),
            ("Acoustic", "acoustic songs", 'S'),
        ],
    ),
    (
        "Energize",
        &[
            ("Quick picks", "energetic songs", 'S'),
            ("Upbeat playlists", "upbeat playlist", 'P'),
            ("Dance hits", "dance hits", 'S'),
        ],
    ),
    (
        "Workout",
        &[
            ("Quick picks", "workout songs", 'S'),
            ("Gym playlists", "workout music playlist", 'P'),
            ("Running", "running songs", 'S'),
        ],
    ),
    (
        "Romance",
        &[
            ("Quick picks", "romantic songs", 'S'),
            ("Love playlists", "romantic songs playlist", 'P'),
            ("Love ballads", "love ballads", 'S'),
        ],
    ),
    (
        "Sad",
        &[
            ("Quick picks", "sad songs", 'S'),
            ("Heartbreak playlists", "sad songs playlist", 'P'),
            ("Slow & emotional", "emotional songs", 'S'),
        ],
    ),
    (
        "Party",
        &[
            ("Quick picks", "party songs", 'S'),
            ("Party playlists", "party playlist", 'P'),
            ("Club hits", "club hits", 'S'),
        ],
    ),
    (
        "Focus",
        &[
            ("Quick picks", "focus music", 'S'),
            ("Study playlists", "study music playlist", 'P'),
            ("Instrumental", "instrumental music", 'S'),
        ],
    ),
    (
        "Bollywood",
        &[
            ("Quick picks", "bollywood hits", 'S'),
            ("Bollywood playlists", "bollywood playlist", 'P'),
            ("Arijit Singh", "arijit singh songs", 'S'),
        ],
    ),
    (
        "Bangla",
        &[
            ("Quick picks", "bangla songs", 'S'),
            ("Bangla playlists", "bangla song playlist", 'P'),
            ("Bangla band", "bangla band songs", 'S'),
        ],
    ),
];

pub fn is_song(i: &MediaItem) -> bool {
    i.kind == ItemKind::Video && !i.is_live && i.duration_sec > 0 && i.duration_sec <= 600
}
/// The artist behind "Name - Topic", or none for compilation channels.
fn artist(by: &str) -> Option<String> {
    let first = by.trim_end_matches(" - Topic").split([',', '&']).next()?.split(" x ").next()?.trim().to_string();
    let no = qt_common::re!(r"(?i)\b(top|hits?|songs?|playlists?|music|mix|lofi|official|records?|vevo)\b|\d{4}");
    ((2..=40).contains(&first.chars().count()) && !no.is_match(&first)).then_some(first)
}

pub fn day_name(ms: i64) -> String {
    let (Some(d), now) = (Local.timestamp_millis_opt(ms).single(), Local::now()) else { return String::new() };
    match (now.date_naive() - d.date_naive()).num_days() {
        0 => t!("Today"),
        1 => t!("Yesterday"),
        n if n < 7 => tr(["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
            [d.weekday().num_days_from_monday() as usize]),
        _ if d.year() == now.year() => format!("{} {}", d.day(), month(d.month0())),
        _ => format!("{} {} {}", d.day(), month(d.month0()), d.year()),
    }
}
fn month(m: u32) -> String {
    // words
    let names = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    tr(names[m.min(11) as usize])
}

impl App {
    fn button(&self, action: &str, text: String, icon: Image, main: bool) -> HeadButton {
        HeadButton { action: action.into(), text: text.into(), icon, main, on: false }
    }
    fn note(&self, icon: Image, title: String, text: String, button: String) -> Note {
        Note { icon, title, text, button }
    }
    pub fn error_note(self: &Rc<Self>, e: &str) -> Note {
        self.check_online();
        let text = qt_common::errors::friendly(e);
        self.note(icon!(self, cloud_off), t!("This didn't load"), tr(&text), t!("Try again"))
    }

    pub fn listing(&self) -> Option<Rc<Listing>> {
        self.route()?.list.borrow().clone()
    }
    pub fn list_of(&self, name: &str) -> Option<Rc<CardList>> {
        if let Some(l) = self.shelves.borrow().get(name) {
            return Some(l.clone());
        }
        let l = self.listing()?;
        if *l.id.borrow() == name && l.shelves.borrow().is_empty() {
            return Some(l.cards.borrow().clone());
        }
        l.shelves.borrow().iter().find(|s| s.0.id == name).map(|s| s.1.clone())
    }

    pub fn show_list(self: &Rc<Self>, r: &Rc<Route>, again: bool) {
        let old = r.list.borrow().clone();
        if let Some(l) = old.filter(|_| !again || r.page == "search") {
            // Local lists may have changed meanwhile.
            if matches!(r.page.as_str(), "history" | "later" | "playlists" | "playlist") {
                self.load_list(&l);
            }
            self.present(&l);
            return;
        }
        let l = Rc::new(Listing {
            page: r.page.clone(),
            arg: r.arg.clone(),
            id: RefCell::new(r.page.clone()),
            head: RefCell::default(),
            look: Cell::new("tiles"),
            number: Cell::new(false),
            cards: RefCell::new(CardList::new(&self.pictures, Shape::Tile, Vec::new())),
            shelves: RefCell::default(),
            stand: RefCell::default(),
            chip: Cell::new(r.chip.get()),
            more: RefCell::default(),
            loading_more: Cell::new(false),
            channel: RefCell::default(),
            turn: Cell::new(0),
        });
        *r.list.borrow_mut() = Some(l.clone());
        self.load_list(&l);
        self.present(&l);
    }

    fn is_shown(&self, l: &Rc<Listing>) -> bool {
        self.listing().is_some_and(|x| Rc::ptr_eq(&x, l))
    }

    /// The cards on the screen show what is playing.
    pub fn mark_playing(&self) {
        let mark = |l: &Rc<CardList>| l.mark(|u| self.play.is_playing(u));
        self.shelves.borrow().values().for_each(mark);
        if let Some(l) = self.listing() {
            mark(&l.cards.borrow());
            l.shelves.borrow().iter().for_each(|s| mark(&s.1));
        }
    }

    /// Puts the list on the screen, if its page is open.
    fn present(self: &Rc<Self>, l: &Rc<Listing>) {
        if !self.is_shown(l) {
            return;
        }
        self.mark_playing();
        let g = self.ui.global::<List>();
        let h = l.head.borrow().clone();
        g.set_id(l.id.borrow().as_str().into());
        g.set_title(h.title.into());
        g.set_line(h.line.into());
        g.set_text(h.text.into());
        g.set_round_picture(h.round);
        g.set_buttons(model(h.buttons));
        let chip = l.chip.get();
        g.set_chips(model(
            h.chips.iter().enumerate().map(|(i, c)| ChipData { text: tr(c).into(), on: i == chip }).collect(),
        ));
        let shape = if h.round { Shape::Round } else { Shape::Tile };
        g.set_picture(self.head_picture(l, h.picture.as_deref(), shape));
        g.set_banner(self.head_picture(l, h.banner.as_deref(), Shape::Banner));
        g.set_look(l.look.get().into());
        g.set_number(l.number.get());
        g.set_loading_more(l.loading_more.get());
        let (state, note) = match &*l.stand.borrow() {
            Stand::Loading => ("loading", Note::default()),
            Stand::Ready => ("ready", Note::default()),
            Stand::Empty(n) => ("empty", n.clone()),
            Stand::Error(n) => ("error", n.clone()),
        };
        g.set_note_icon(note.icon);
        g.set_note_title(note.title.into());
        g.set_note_text(note.text.into());
        g.set_note_button(note.button.into());
        let c = l.cards.borrow();
        g.set_cards(c.model());
        g.set_count(c.len() as i32);
        g.set_shelves(model(l.shelves.borrow().iter().map(|s| s.0.clone()).collect()));
        g.set_state(state.into());
    }
    fn head_picture(self: &Rc<Self>, l: &Rc<Listing>, url: Option<&str>, shape: Shape) -> Image {
        let me = Rc::downgrade(l);
        let got = self.pictures.get(url.unwrap_or_default(), shape, move || {
            if let (Some(a), Some(l)) = (crate::app::get(), me.upgrade()) {
                a.present(&l);
            }
        });
        got.unwrap_or_default()
    }

    /// Starts over: the chip or the page changed.
    fn begin(&self, l: &Rc<Listing>, look: &'static str) -> u64 {
        l.turn.set(l.turn.get() + 1);
        l.look.set(look);
        l.more.replace(More::End);
        l.loading_more.set(false);
        l.shelves.borrow_mut().clear();
        *l.stand.borrow_mut() = Stand::Loading;
        let shape = match look {
            "rows" => Shape::Row,
            "songs" => Shape::SmallSquare,
            "shorts" => Shape::Tall,
            _ => Shape::Tile,
        };
        *l.cards.borrow_mut() = CardList::new(&self.pictures, shape, Vec::new());
        l.turn.get()
    }
    fn fill(self: &Rc<Self>, l: &Rc<Listing>, items: Vec<Entry>, empty: impl FnOnce() -> Note) {
        *l.stand.borrow_mut() = if items.is_empty() { Stand::Empty(empty()) } else { Stand::Ready };
        l.cards.borrow().set(items);
        self.present(l);
        self.fill_window(l);
    }
    fn fail(self: &Rc<Self>, l: &Rc<Listing>, e: &str) {
        *l.stand.borrow_mut() = Stand::Error(self.error_note(e));
        self.present(l);
    }
    /// A first page that doesn't fill a big window gets a second one.
    fn fill_window(self: &Rc<Self>, l: &Rc<Listing>) {
        if l.cards.borrow().len() < 24 {
            self.load_more(l);
        }
    }
    fn nothing_found(&self) -> Note {
        self.note(icon!(self, search), t!("Nothing found"), t!("Try other words, or another filter."), String::new())
    }

    fn load_list(self: &Rc<Self>, l: &Rc<Listing>) {
        match l.page.as_str() {
            "youtube" => self.load_feed(l),
            "search" => self.load_search(l),
            "channel" => self.load_channel(l),
            "list" => self.load_playlist(l),
            "subscriptions" => self.load_subscriptions(l),
            "playlists" => self.load_playlists(l),
            "playlist" => self.load_local(l),
            "later" => self.load_later(l),
            "history" => self.load_history(l),
            "music" => self.load_music(l),
            "profile" => self.load_profile(l),
            "games" => {
                self.begin(l, "tiles");
                l.head.borrow_mut().title = t!("Our games");
                l.head.borrow_mut().line = t!("Made by the people behind QuickTube. They open in the Play Store.");
                self.fill(l, self.game_cards(), Note::default);
            }
            other => log::warn!("no list page {other}"),
        }
    }

    fn load_feed(self: &Rc<Self>, l: &Rc<Listing>) {
        let turn = self.begin(l, "tiles");
        *l.head.borrow_mut() = Head {
            chips: qt_feed::CATEGORIES.iter().map(|c| c.0.to_string()).collect(),
            title: "YouTube".into(),
            ..Default::default()
        };
        let (feed, c, l) = (self.feed.clone(), l.chip.get(), l.clone());
        self.task(async move { feed.load(c).await }, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            match r {
                Ok((items, more)) => {
                    if !more.is_empty() {
                        l.more.replace(More::Feed(more));
                    }
                    let subs = qt_feed::CATEGORIES.get(c).is_some_and(|c| c.0 == "Subscriptions");
                    a.fill(&l, a.entries(items, false), || if subs { a.no_subscriptions() } else { a.nothing_found() });
                }
                Err(e) => a.fail(&l, &e.to_string()),
            }
        });
    }

    fn load_search(self: &Rc<Self>, l: &Rc<Listing>) {
        let (label, filter) = FILTERS[l.chip.get().min(FILTERS.len() - 1)];
        let look = match filter {
            SearchFilter::Shorts => "shorts",
            SearchFilter::Channels => "channels",
            SearchFilter::Music => "songs",
            _ => "tiles",
        };
        let turn = self.begin(l, look);
        *l.head.borrow_mut() = Head {
            title: l.arg.clone(),
            chips: FILTERS.iter().map(|f| f.0.to_string()).collect(),
            ..Default::default()
        };
        let _ = label;
        let (yt, q, l) = (self.links.youtube.clone(), l.arg.clone(), l.clone());
        self.task(async move { yt.search(&q, filter, None).await }, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            match r {
                Ok(p) => {
                    l.more.replace(p.next.map_or(More::End, |n| More::Search(filter, n)));
                    a.fill(&l, a.entries(p.items, filter == SearchFilter::Music), || a.nothing_found());
                }
                Err(e) => a.fail(&l, &e.to_string()),
            }
        });
    }

    fn load_channel(self: &Rc<Self>, l: &Rc<Listing>) {
        let known = l.channel.borrow().clone();
        if let Some(c) = known {
            let tab = l.chip.get().checked_sub(1).and_then(|i| c.tabs.get(i).copied());
            match tab {
                Some(tab) => self.load_tab(l, tab),
                None if l.chip.get() > c.tabs.len() => self.channel_about(l, &c),
                None => {
                    l.channel.replace(None);
                    self.load_channel(l);
                }
            }
            return;
        }
        let turn = self.begin(l, "tiles");
        let (yt, url, l) = (self.links.youtube.clone(), l.arg.clone(), l.clone());
        self.task(async move { yt.channel(&url).await }, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            match r {
                Ok((c, sections)) => {
                    let mut chips = vec!["Home".to_string()];
                    chips.extend(c.tabs.iter().map(|t| t.label().to_string()));
                    chips.push("About".into());
                    let i = &c.item;
                    let mut line = Vec::new();
                    if i.subscriber_count > 0 {
                        line.push(t!("{} subscribers", format::count(i.subscriber_count)));
                    }
                    if i.stream_count > 0 {
                        line.push(t!("{} videos", i.stream_count));
                    }
                    *l.head.borrow_mut() = Head {
                        title: i.title.clone(),
                        line: line.join(" · "),
                        text: c.description.clone().unwrap_or_default().lines().next().unwrap_or_default().to_string(),
                        picture: i.uploader_avatar.clone().or_else(|| i.thumbnail.clone()),
                        round: true,
                        banner: c.banner.clone(),
                        chips,
                        ..Default::default()
                    };
                    l.channel.replace(Some(c.clone()));
                    a.channel_buttons(&l);
                    if l.chip.get() > 0 {
                        a.load_channel(&l);
                        a.present(&l);
                        return;
                    }
                    let shelves: Vec<_> = sections
                        .into_iter()
                        .filter(|s| !s.items.is_empty())
                        .enumerate()
                        .map(|(n, s)| a.make_shelf(format!("shelf-{n}"), s.title, s.items, ""))
                        .collect();
                    if shelves.is_empty() {
                        // Small channels have no home page: their videos then.
                        l.more.replace(c.videos.next.map_or(More::End, |n| More::Tab(ChannelTab::Videos, n)));
                        a.fill(&l, a.entries(c.videos.items, false), || {
                            a.note(icon!(a, videocam), t!("No videos yet"), String::new(), String::new())
                        });
                    } else {
                        *l.shelves.borrow_mut() = shelves;
                        *l.stand.borrow_mut() = Stand::Ready;
                        a.present(&l);
                    }
                }
                Err(e) => a.fail(&l, &e.to_string()),
            }
        });
    }
    fn make_shelf(&self, id: String, title: String, items: Vec<MediaItem>, more: &str) -> (ShelfData, Rc<CardList>) {
        let all = |f: fn(&MediaItem) -> bool| items.iter().all(f);
        let (look, shape, song) = match () {
            _ if all(|i| i.kind == ItemKind::Channel) => ("channels", Shape::Round, false),
            _ if all(|i| i.is_short) => ("shorts", Shape::Tall, false),
            _ if more == "shelf-songs" => ("songs", Shape::SmallSquare, true),
            _ => ("tiles", Shape::Tile, false),
        };
        let l = CardList::new(&self.pictures, shape, self.entries(items, song));
        (
            ShelfData {
                id: id.into(),
                title: title.into(),
                look: look.into(),
                count: l.len() as i32,
                more: more.into(),
            },
            l,
        )
    }
    fn channel_buttons(&self, l: &Rc<Listing>) {
        let c = l.channel.borrow();
        let Some(c) = c.as_ref() else { return };
        let on = self.is_followed(&c.item.url, &c.item.title);
        let mut b = self.button(
            "follow-channel",
            if on { t!("Subscribed") } else { t!("Subscribe") },
            if on { icon!(self, check) } else { icon!(self, add) },
            !on,
        );
        b.on = on;
        l.head.borrow_mut().buttons = vec![b, self.button("share-list", t!("Share"), icon!(self, share), false)];
    }
    fn load_tab(self: &Rc<Self>, l: &Rc<Listing>, tab: ChannelTab) {
        let turn = self.begin(l, if tab == ChannelTab::Shorts { "shorts" } else { "tiles" });
        let (yt, url, l) = (self.links.youtube.clone(), l.arg.clone(), l.clone());
        self.present(&l);
        self.task(async move { yt.channel_tab(&url, tab, None).await }, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            match r {
                Ok(p) => {
                    l.more.replace(p.next.map_or(More::End, |n| More::Tab(tab, n)));
                    a.fill(&l, a.entries(p.items, false), || {
                        a.note(icon!(a, videocam), t!("Nothing here yet"), String::new(), String::new())
                    });
                }
                Err(e) => a.fail(&l, &e.to_string()),
            }
        });
    }
    fn channel_about(self: &Rc<Self>, l: &Rc<Listing>, c: &ChannelDetails) {
        self.begin(l, "tiles");
        let text = c
            .description
            .clone()
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| t!("This channel doesn't say anything about itself."));
        *l.stand.borrow_mut() = Stand::Empty(self.note(icon!(self, info), c.item.title.clone(), text, String::new()));
    }

    fn load_playlist(self: &Rc<Self>, l: &Rc<Listing>) {
        let turn = self.begin(l, "rows");
        l.number.set(true);
        let (yt, ytdlp, url, l) = (self.links.youtube.clone(), self.links.ytdlp.clone(), l.arg.clone(), l.clone());
        let work = async move {
            if qt_youtube::is_youtube(&url) {
                return yt.playlist(&url, None).await.map_err(|e| e.to_string());
            }
            // Playlists of other sites, SoundCloud first of all.
            let (title, items) = ytdlp.list(&url, None, 500).await?;
            let item = MediaItem {
                url,
                title: title.unwrap_or_default(),
                stream_count: items.len() as i64,
                ..Default::default()
            };
            Ok(qt_model::PlaylistDetails { item, videos: qt_model::Page { items, next: None } })
        };
        self.task(work, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            match r {
                Ok(d) => {
                    let n = if d.item.stream_count > 0 { d.item.stream_count } else { d.videos.items.len() as i64 };
                    let by = [d.item.uploader.clone(), t!("{} videos", n)];
                    *l.head.borrow_mut() = Head {
                        title: d.item.title.clone(),
                        line: by.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
                        picture: d.item.thumbnail.clone().or_else(|| d.videos.items.first()?.thumbnail.clone()),
                        buttons: vec![
                            a.button("play-all", t!("Play all"), icon!(a, play), true),
                            a.button("shuffle-all", t!("Shuffle"), icon!(a, shuffle), false),
                            a.button("download-all", t!("Download all"), icon!(a, download), false),
                            a.button("import-this", t!("Save"), icon!(a, playlist_add), false),
                            a.button("share-list", t!("Share"), icon!(a, share), false),
                        ],
                        ..Default::default()
                    };
                    l.more.replace(d.videos.next.map_or(More::End, More::Playlist));
                    a.fill(&l, a.entries(d.videos.items, false), || {
                        a.note(icon!(a, playlist_play), t!("This playlist is empty"), String::new(), String::new())
                    });
                }
                Err(e) => a.fail(&l, &e),
            }
        });
    }

    fn no_subscriptions(&self) -> Note {
        self.note(
            icon!(self, subscriptions),
            t!("No subscriptions yet"),
            t!("Open a channel and click Subscribe. No account is needed; the list stays on this computer."),
            t!("Find channels"),
        )
    }
    fn load_subscriptions(self: &Rc<Self>, l: &Rc<Listing>) {
        let channels = l.chip.get() == 1;
        let turn = self.begin(l, if channels { "channels" } else { "tiles" });
        let subs = self.store.subscriptions().unwrap_or_default();
        *l.head.borrow_mut() = Head {
            title: t!("Subscriptions"),
            line: if subs.is_empty() {
                String::new()
            } else {
                many!(subs.len(), "1 channel, kept on this computer", "{} channels, kept on this computer")
            },
            chips: vec!["New videos".into(), "Channels".into()],
            ..Default::default()
        };
        if channels || subs.is_empty() {
            let items = subs.into_iter().map(|s| MediaItem {
                url: s.url,
                title: s.name,
                thumbnail: s.avatar,
                kind: ItemKind::Channel,
                ..Default::default()
            });
            self.fill(l, self.entries(items.collect(), false), || self.no_subscriptions());
            return;
        }
        let (feed, l) = (self.feed.clone(), l.clone());
        self.task(async move { feed.subscriptions(12).await }, move |a, items| {
            if l.turn.get() != turn {
                return;
            }
            if items.is_empty() {
                a.fail(&l, "No internet");
            } else {
                a.fill(&l, a.entries(items, false), || a.no_subscriptions());
            }
        });
    }

    fn load_playlists(self: &Rc<Self>, l: &Rc<Listing>) {
        let music = l.chip.get() == 1;
        self.begin(l, "tiles");
        *l.head.borrow_mut() = Head {
            title: t!("Playlists"),
            chips: vec!["Videos".into(), "Music".into()],
            buttons: vec![
                self.button("new-playlist", t!("New playlist"), icon!(self, add), true),
                self.button("import-playlist", t!("Import"), icon!(self, download), false),
            ],
            ..Default::default()
        };
        let items = self.store.playlists().unwrap_or_default().into_iter().filter(|p| p.is_music == music).map(|p| {
            let mut e = self.entry(
                MediaItem {
                    url: format!("local:{}", p.id),
                    title: p.name,
                    thumbnail: p.covers.first().cloned(),
                    kind: ItemKind::Playlist,
                    ..Default::default()
                },
                false,
            );
            e.card.badge =
                if music { many!(p.count, "1 song", "{} songs") } else { many!(p.count, "1 video", "{} videos") }
                    .into();
            e.key = p.id.to_string();
            e
        });
        self.fill(l, items.collect(), || {
            self.note(
                icon!(self, playlist_play),
                t!("No playlists yet"),
                t!("Make one here, import one from YouTube or SoundCloud, or use “Save to playlist” on any video."),
                t!("New playlist"),
            )
        });
    }
    fn load_local(self: &Rc<Self>, l: &Rc<Listing>) {
        let id: i64 = l.arg.parse().unwrap_or(-1);
        let Some(p) = self.store.playlists().unwrap_or_default().into_iter().find(|p| p.id == id) else {
            self.begin(l, "rows");
            *l.stand.borrow_mut() = Stand::Empty(self.note(
                icon!(self, playlist_play),
                t!("This playlist was deleted"),
                String::new(),
                String::new(),
            ));
            return;
        };
        self.begin(l, if p.is_music { "songs" } else { "rows" });
        *l.id.borrow_mut() = "local".into();
        l.number.set(true);
        *l.head.borrow_mut() = Head {
            title: p.name.clone(),
            line: if p.is_music { t!("{} songs", p.count) } else { t!("{} videos", p.count) },
            picture: p.covers.first().cloned(),
            buttons: vec![
                self.button("play-all", t!("Play all"), icon!(self, play), true),
                self.button("shuffle-all", t!("Shuffle"), icon!(self, shuffle), false),
                self.button("download-all", t!("Download all"), icon!(self, download), false),
                self.button("playlist-more", t!("More"), icon!(self, more_horiz), false),
            ],
            ..Default::default()
        };
        let items = self.store.playlist_entries(id).unwrap_or_default().into_iter().map(|e| {
            let mut x = self.entry(e.item, p.is_music);
            x.key = e.id.to_string();
            x
        });
        self.fill(l, items.collect(), || {
            self.note(
                icon!(self, playlist_add),
                t!("Nothing in here yet"),
                t!("Use “Save to playlist” on a video or song."),
                if p.is_music { t!("Find music") } else { t!("Find videos") },
            )
        });
    }
    fn load_later(self: &Rc<Self>, l: &Rc<Listing>) {
        self.begin(l, "tiles");
        let all = self.store.saved().unwrap_or_default();
        *l.head.borrow_mut() = Head {
            title: t!("Watch later"),
            line: if all.is_empty() { String::new() } else { t!("{} videos", all.len()) },
            ..Default::default()
        };
        if !all.is_empty() {
            l.head.borrow_mut().buttons = vec![
                self.button("play-all", t!("Play all"), icon!(self, play), true),
                self.button("download-all", t!("Download all"), icon!(self, download), false),
            ];
        }
        let items = all.into_iter().map(|s| MediaItem {
            url: s.url,
            title: s.title,
            thumbnail: s.thumbnail,
            uploader: s.uploader,
            duration_sec: s.duration_sec,
            ..Default::default()
        });
        self.fill(l, self.entries(items.collect(), false), || {
            self.note(
                icon!(self, schedule),
                t!("Nothing saved yet"),
                t!("Click “Watch later” on a video and it waits here."),
                t!("Find videos"),
            )
        });
    }
    fn load_history(self: &Rc<Self>, l: &Rc<Listing>) {
        self.begin(l, "tiles");
        let music = l.chip.get() == 1;
        let all: Vec<_> =
            self.store.play_history().unwrap_or_default().into_iter().filter(|e| e.is_music() == music).collect();
        *l.head.borrow_mut() = Head {
            title: t!("Watch history"),
            line: t!("Only on this computer"),
            chips: vec!["Videos".into(), "Music".into()],
            ..Default::default()
        };
        if all.is_empty() {
            let off = !self.settings.get().play_history;
            let text = if off {
                t!("The history is turned off in Settings.")
            } else {
                t!("What you play shows up here, so you can go on where you stopped.")
            };
            *l.stand.borrow_mut() =
                Stand::Empty(self.note(icon!(self, history), t!("Nothing watched yet"), text, String::new()));
            self.present(l);
            return;
        }
        l.head.borrow_mut().buttons =
            vec![self.button("clear-history", t!("Clear all"), icon!(self, delete_sweep), false)];
        let mut days: Vec<(String, Vec<Entry>)> = Vec::new();
        for e in all.iter().take(400) {
            let day = day_name(e.opened_at);
            if days.last().is_none_or(|d| d.0 != day) {
                days.push((day, Vec::new()));
            }
            if let Some(d) = days.last_mut() {
                d.1.push(from_history(self, e));
            }
        }
        *l.shelves.borrow_mut() = days
            .into_iter()
            .enumerate()
            .map(|(n, (day, items))| {
                let c = CardList::new(&self.pictures, Shape::Tile, items);
                (
                    ShelfData {
                        id: format!("history-{n}").into(),
                        title: day.into(),
                        look: "tiles".into(),
                        count: c.len() as i32,
                        more: "".into(),
                    },
                    c,
                )
            })
            .collect();
        *l.stand.borrow_mut() = Stand::Ready;
        self.present(l);
    }

    fn load_music(self: &Rc<Self>, l: &Rc<Listing>) {
        let turn = self.begin(l, "songs");
        *l.head.borrow_mut() = Head {
            title: t!("Music"),
            chips: MOODS.iter().map(|m| m.0.to_string()).collect(),
            buttons: vec![self.button("music-find", t!("Find a song"), icon!(self, search), false)],
            ..Default::default()
        };
        let mood = l.chip.get().min(MOODS.len() - 1);
        let (yt, l) = (self.links.youtube.clone(), l.clone());
        let work = async move {
            let find = |q: &'static str, kind: char| {
                let yt = yt.clone();
                async move {
                    let f = if kind == 'P' { SearchFilter::Playlists } else { SearchFilter::Music };
                    if q.is_empty() { Ok(Vec::new()) } else { yt.search(q, f, None).await.map(|p| p.items) }
                }
            };
            let got = futures_util::future::join_all(MOODS[mood].1.iter().map(|r| find(r.1, r.2))).await;
            let mut error = None;
            let mut lists: Vec<Vec<MediaItem>> = got
                .into_iter()
                .zip(MOODS[mood].1)
                .map(|(r, row)| match r {
                    Ok(l) if row.2 == 'P' => l.into_iter().filter(|i| i.kind == ItemKind::Playlist).take(14).collect(),
                    Ok(l) => l.into_iter().filter(is_song).take(20).collect(),
                    Err(e) => {
                        error = Some(e.to_string());
                        Vec::new()
                    }
                })
                .collect();
            if let Some(at) = MOODS[mood].1.iter().position(|r| r.2 == 'A') {
                let mut names: Vec<String> = Vec::new();
                for n in lists.iter().flatten().filter_map(|i| artist(&i.uploader)) {
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
                names.truncate(10);
                let found = futures_util::future::join_all(names.iter().map(|n| {
                    let yt = yt.clone();
                    async move {
                        let p = yt.search(n, SearchFilter::Channels, None).await.ok()?;
                        p.items.into_iter().find(|c| {
                            c.kind == ItemKind::Channel && c.title.trim_end_matches(" - Topic").eq_ignore_ascii_case(n)
                        })
                    }
                }))
                .await;
                let found: Vec<MediaItem> = found.into_iter().flatten().collect();
                if found.len() >= 3 {
                    lists[at] = found;
                }
            }
            (lists, error)
        };
        self.task(work, move |a, (lists, error)| {
            if l.turn.get() != turn {
                return;
            }
            let mut shelves: Vec<_> = lists
                .into_iter()
                .zip(MOODS[mood].1)
                .enumerate()
                .filter(|(_, (l, _))| !l.is_empty())
                .map(|(n, (items, row))| {
                    a.make_shelf(
                        format!("music-{n}"),
                        tr(row.0),
                        items,
                        if row.2 == 'S' {
                            "shelf-songs"
                        } else if row.2 == 'P' {
                            "shelf-playlists"
                        } else {
                            ""
                        },
                    )
                })
                .collect();
            if shelves.is_empty() {
                a.fail(&l, &error.unwrap_or_else(|| "No internet".into()));
                return;
            }
            let own: Vec<Entry> = a
                .store
                .playlists()
                .unwrap_or_default()
                .into_iter()
                .filter(|p| p.is_music && p.count > 0)
                .map(|p| {
                    let mut e = a.entry(
                        MediaItem {
                            url: format!("local:{}", p.id),
                            title: p.name,
                            thumbnail: p.covers.first().cloned(),
                            kind: ItemKind::Playlist,
                            ..Default::default()
                        },
                        false,
                    );
                    e.card.badge = t!("{} songs", p.count).into();
                    e
                })
                .collect();
            if !own.is_empty() {
                let c = CardList::new(&a.pictures, Shape::Tile, own);
                shelves.insert(
                    0,
                    (
                        ShelfData {
                            id: "own-music".into(),
                            title: t!("Your playlists").into(),
                            look: "tiles".into(),
                            count: c.len() as i32,
                            more: "".into(),
                        },
                        c,
                    ),
                );
            }
            *l.shelves.borrow_mut() = shelves;
            *l.stand.borrow_mut() = Stand::Ready;
            a.present(&l);
        });
    }

    fn no_profile(&self) -> Note {
        self.note(
            icon!(self, person),
            t!("No videos to see"),
            t!("The profile may be private, or it only shows its videos to people who are signed in. Sign in with the browser of this app, then open the profile here again."),
            t!("Open in the browser"),
        )
    }
    fn load_profile(self: &Rc<Self>, l: &Rc<Listing>) {
        let turn = self.begin(l, "tiles");
        let Some(p) = qt_extract::profiles::parse(&l.arg) else {
            *l.stand.borrow_mut() = Stand::Empty(self.note(
                icon!(self, person),
                t!("That's no profile link"),
                t!("Paste the link of a TikTok, Instagram or Facebook profile."),
                t!("Try another"),
            ));
            return;
        };
        *l.head.borrow_mut() = Head {
            title: p.handle.clone(),
            line: t!("{} profile. Choose what to download, or take everything.", p.site.label()),
            ..Default::default()
        };
        let (ytdlp, l, url) = (self.links.ytdlp.clone(), l.clone(), p.videos_url.clone());
        self.task(async move { ytdlp.list(&url, None, 300).await }, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            match r {
                Ok((_, items)) => {
                    let n = items.len();
                    if n > 0 {
                        let mut h = l.head.borrow_mut();
                        h.line = t!("{} videos. Click the ones you want, or take everything.", n);
                        h.buttons = vec![
                            a.button("download-all", t!("Download all"), icon!(a, download), true),
                            a.button("pick-all", t!("Select all"), icon!(a, select_all), false),
                        ];
                    }
                    a.fill(&l, a.entries(items, false), || a.no_profile());
                }
                Err(e) if e.contains("No video found") || e.contains("sign-in") => {
                    *l.stand.borrow_mut() = Stand::Empty(a.no_profile());
                    a.present(&l);
                }
                Err(e) => a.fail(&l, &e),
            }
        });
    }

    fn load_more(self: &Rc<Self>, l: &Rc<Listing>) {
        if l.loading_more.get() || l.channel.borrow().is_some() && !l.shelves.borrow().is_empty() {
            return;
        }
        let more = l.more.replace(More::End);
        if matches!(more, More::End) {
            return;
        }
        l.loading_more.set(true);
        self.present_more(l);
        let (yt, feed, arg, turn, l) =
            (self.links.youtube.clone(), self.feed.clone(), l.arg.clone(), l.turn.get(), l.clone());
        let song = matches!(more, More::Search(SearchFilter::Music, _));
        let work = async move {
            match more {
                More::Search(f, n) => yt
                    .search(&arg, f, Some(&n))
                    .await
                    .map(|p| (p.items, p.next.map_or(More::End, |n| More::Search(f, n)))),
                More::Tab(t, n) => yt
                    .channel_tab(&arg, t, Some(&n))
                    .await
                    .map(|p| (p.items, p.next.map_or(More::End, |n| More::Tab(t, n)))),
                More::Playlist(n) => yt
                    .playlist(&arg, Some(&n))
                    .await
                    .map(|p| (p.videos.items, p.videos.next.map_or(More::End, More::Playlist))),
                More::Feed(mut m) => {
                    feed.more(&mut m).await.map(|i| (i, if m.is_empty() { More::End } else { More::Feed(m) }))
                }
                More::End => Ok((Vec::new(), More::End)),
            }
        };
        self.task(work, move |a, r| {
            if l.turn.get() != turn {
                return;
            }
            l.loading_more.set(false);
            match r {
                Ok((items, more)) => {
                    l.more.replace(more);
                    let known: std::collections::HashSet<String> =
                        l.cards.borrow().items().into_iter().map(|i| i.url).collect();
                    // A playlist may hold a video twice; a search may not.
                    let keep = l.page == "list";
                    let fresh: Vec<_> = items.into_iter().filter(|i| keep || !known.contains(&i.url)).collect();
                    let none = fresh.is_empty();
                    l.cards.borrow().add(a.entries(fresh, song));
                    a.present_more(&l);
                    if none {
                        a.load_more(&l);
                    }
                }
                Err(e) => {
                    a.present_more(&l);
                    a.toast(tr(&qt_common::errors::friendly(&e.to_string())));
                }
            }
        });
    }
    fn present_more(self: &Rc<Self>, l: &Rc<Listing>) {
        if self.is_shown(l) {
            let g = self.ui.global::<List>();
            g.set_loading_more(l.loading_more.get());
            g.set_count(l.cards.borrow().len() as i32);
        }
    }

    pub fn wire_lists(self: &Rc<Self>) {
        let g = self.ui.global::<List>();
        let me = Rc::downgrade(self);
        g.on_chip(move |i| {
            let (Some(a), i) = (me.upgrade(), i.max(0) as usize) else { return };
            let (Some(r), Some(l)) = (a.route(), a.listing()) else { return };
            r.chip.set(i);
            l.chip.set(i);
            a.pick_none();
            a.set_scroll(&r.page, 0.0);
            a.load_list(&l);
            a.present(&l);
        });
        let me = Rc::downgrade(self);
        g.on_near_end(move || {
            if let Some(a) = me.upgrade()
                && let Some(l) = a.listing()
            {
                a.load_more(&l);
            }
        });
        let me = Rc::downgrade(self);
        g.on_shelf_cards(move |id| {
            me.upgrade().and_then(|a| a.list_of(&id)).map_or_else(ModelRc::default, |l| l.model())
        });
        let c = self.ui.global::<Cards>();
        let me = Rc::downgrade(self);
        c.on_open(move |list, i| {
            if let Some(a) = me.upgrade() {
                a.open_card(&list, i as usize);
            }
        });
        let me = Rc::downgrade(self);
        c.on_act(move |what, list, i| {
            let Some(a) = me.upgrade() else { return };
            let Some(e) = a.list_of(&list).and_then(|l| l.get(i as usize)) else { return };
            match what.as_str() {
                "channel" => a.open_channel_of(&e.item),
                "download" => a.download_item(&e.item),
                _ => a.open_card(&list, i as usize),
            }
        });
        let me = Rc::downgrade(self);
        c.on_menu(move |list, i, x, y| {
            if let Some(a) = me.upgrade() {
                a.card_menu(&list, i as usize, x, y);
            }
        });
        let me = Rc::downgrade(self);
        c.on_pick(move |list, i, range| {
            let Some(a) = me.upgrade() else { return };
            let Some(l) = a.list_of(&list) else { return };
            let before = a.search.picking.replace(list.to_string());
            if before != list.as_str()
                && let Some(old) = a.list_of(&before)
            {
                old.pick_all(false);
            }
            let n = l.pick(i as usize, range);
            a.ui.global::<Cards>().set_picked(n as i32);
        });
    }
    pub fn pick_none(&self) {
        let list = self.search.picking.take();
        if let Some(l) = self.list_of(&list) {
            l.pick_all(false);
        }
        self.ui.global::<Cards>().set_picked(0);
    }

    /// What the button of an empty or failed page does.
    pub fn note_clicked(self: &Rc<Self>) {
        let Some(l) = self.listing() else { return };
        if matches!(&*l.stand.borrow(), Stand::Error(_)) {
            self.pictures.try_again();
        } else {
            let music = l.look.get() == "songs";
            match l.page.as_str() {
                "playlists" => return self.new_playlist(l.chip.get() == 1, Vec::new()),
                "playlist" if music => return self.go("music", ""),
                "later" | "playlist" | "subscriptions" | "youtube" => return self.go_chip("youtube", "", 2),
                "profile" if qt_extract::profiles::parse(&l.arg).is_none() => return self.run("profile-ask", ""),
                "profile" => return self.browse(Some(&l.arg)),
                _ => {}
            }
        }
        self.load_list(&l);
        self.present(&l);
    }
    pub fn go_chip(self: &Rc<Self>, page: &str, arg: &str, chip: usize) {
        self.go(page, arg);
        if let (Some(r), Some(l)) = (self.route(), self.listing())
            && l.chip.get() != chip
        {
            r.chip.set(chip);
            l.chip.set(chip);
            self.load_list(&l);
            self.present(&l);
        }
    }

    pub fn collections_changed(self: &Rc<Self>, t: Topic) {
        self.watch_buttons();
        let Some(l) = self.listing() else { return };
        let mine = match t {
            Topic::Playlists => matches!(l.page.as_str(), "playlists" | "playlist"),
            Topic::Saved => l.page == "later",
            Topic::Subscriptions => l.page == "subscriptions" && l.chip.get() == 1,
            _ => false,
        };
        if mine {
            let at = self.ui.global::<List>().get_at();
            self.load_list(&l);
            self.present(&l);
            self.ui.global::<List>().set_at(at);
            self.ui.global::<Cards>().set_picked(0);
        } else if l.page == "channel" && t == Topic::Subscriptions {
            self.channel_buttons(&l);
            self.present(&l);
        }
    }

    // Subscriptions.
    pub fn is_followed(&self, url: &str, name: &str) -> bool {
        self.store
            .subscriptions()
            .unwrap_or_default()
            .iter()
            .any(|s| s.url == url || (!name.is_empty() && s.name == name))
    }
    pub fn follow(self: &Rc<Self>, url: &str, name: &str, avatar: Option<String>) {
        if self.is_followed(url, name) {
            let _ = self.store.unsubscribe(url, name);
            let (u, n) = (url.to_string(), name.to_string());
            self.toast_with(t!("Unsubscribed from {}", name), &t!("Undo"), move |a| a.follow(&u, &n, avatar.clone()));
        } else {
            let s =
                Subscription { url: url.into(), name: name.into(), avatar, subscribed_at: now_ms(), last_video: None };
            if self.store.subscribe_channel(&s).is_ok() {
                self.toast(t!("Subscribed to {}", name));
            }
        }
    }
    pub fn follow_listed(self: &Rc<Self>) {
        let c = self.listing().and_then(|l| l.channel.borrow().clone());
        if let Some(c) = c {
            self.follow(&c.item.url, &c.item.title, c.item.uploader_avatar.clone().or(c.item.thumbnail));
        }
    }

    /// Looks for new uploads now and every half hour, and tells about them.
    pub fn check_new_videos(self: &Rc<Self>) {
        let feed = self.feed.clone();
        if self.settings.get().notify_new_videos && !self.offline.get() {
            self.task(async move { feed.new_uploads().await }, |a, found| {
                for (s, videos) in found.into_iter().take(4) {
                    let Some(v) = videos.first() else { continue };
                    let text = if videos.len() > 1 {
                        t!("{} and {} more", v.title, videos.len() - 1)
                    } else {
                        v.title.clone()
                    };
                    let url = v.url.clone();
                    let _ = a;
                    crate::system::notify(&t!("New video from {}", s.name), &text, move || {
                        crate::app::on_ui(move |a| a.submit(&url));
                    });
                }
            });
        }
        slint::Timer::single_shot(Duration::from_secs(1800), || {
            if let Some(a) = crate::app::get() {
                a.check_new_videos();
            }
        });
    }

    // Playlists.
    pub fn new_playlist(self: &Rc<Self>, music: bool, items: Vec<MediaItem>) {
        let mut q = Question::new(if music { t!("New music playlist") } else { t!("New playlist") }, "", t!("Create"));
        q.field = Some((t!("Name"), String::new()));
        self.ask(q, move |a, r| {
            if r.value.is_empty() {
                return Err(t!("Give it a name."));
            }
            let id = a.store.create_playlist(&r.value, music, None).map_err(|e| e.to_string())?;
            if items.is_empty() {
                a.go("playlist", &id.to_string());
            } else {
                a.add_to(id, &r.value, &items);
            }
            Ok(())
        });
    }
    fn add_to(self: &Rc<Self>, id: i64, name: &str, items: &[MediaItem]) {
        match self.store.add_to_playlist(id, items) {
            Ok(0) => self.toast(t!("Already in “{}”", name)),
            Ok(_) => {
                self.toast_with(t!("Saved to “{}”", name), &t!("Open"), move |a| a.go("playlist", &id.to_string()))
            }
            Err(e) => self.toast(e.to_string()),
        }
    }
    pub fn save_to_playlist(self: &Rc<Self>, items: Vec<MediaItem>, music: bool) {
        let items: Vec<_> =
            items.into_iter().filter(|i| i.kind == ItemKind::Video && urls::is_web_link(&i.url)).collect();
        if items.is_empty() {
            return;
        }
        let lists: Vec<_> =
            self.store.playlists().unwrap_or_default().into_iter().filter(|p| p.is_music == music).collect();
        if lists.is_empty() {
            return self.new_playlist(music, items);
        }
        let mut q = Question::new(t!("Save to a playlist"), "", "");
        q.choices = lists.iter().map(|p| (p.name.clone(), false)).chain([(t!("+ New playlist"), false)]).collect();
        self.ask(q, move |a, r| {
            match r.choices.first().and_then(|i| lists.get(*i)) {
                Some(p) => a.add_to(p.id, &p.name, &items),
                None => a.new_playlist(music, items.clone()),
            }
            Ok(())
        });
    }
    pub fn import_playlist(self: &Rc<Self>, link: &str) {
        let mut q = Question::new(
            t!("Import a playlist"),
            t!("Paste the link of a YouTube, YouTube Music or SoundCloud playlist."),
            t!("Import"),
        );
        q.field = Some((t!("Playlist link"), link.into()));
        self.ask(q, |a, r| {
            let url = urls::extract_url(&r.value).ok_or_else(|| t!("That's no link."))?;
            let host = urls::host(&url).unwrap_or_default();
            let youtube = qt_youtube::playlist_id(&url).is_some();
            if !youtube && !urls::on_domain(&host, "soundcloud.com") {
                return Err(t!("That's no playlist link."));
            }
            a.import(&url, urls::on_domain(&host, "soundcloud.com") || host.starts_with("music."));
            Ok(())
        });
    }
    pub fn import(self: &Rc<Self>, url: &str, music: bool) {
        self.toast(t!("Reading the playlist…"));
        let (yt, ytdlp, link) = (self.links.youtube.clone(), self.links.ytdlp.clone(), url.to_string());
        let src = link.clone();
        let work = async move {
            if !qt_youtube::is_youtube(&link) {
                return ytdlp.list(&link, None, 1000).await.map(|(t, i)| (t.unwrap_or_default(), i));
            }
            let first = yt.playlist(&link, None).await.map_err(|e| e.to_string())?;
            let (mut items, mut next) = (first.videos.items, first.videos.next);
            while let Some(n) = next.take().filter(|_| items.len() < 5000) {
                let p = yt.playlist(&link, Some(&n)).await.map_err(|e| e.to_string())?;
                if p.videos.items.is_empty() {
                    break;
                }
                items.extend(p.videos.items);
                next = p.videos.next;
            }
            Ok((first.item.title, items))
        };
        self.task(work, move |a, r| match r {
            Ok((_, items)) if items.is_empty() => a.toast(t!("This playlist is empty or private.")),
            Ok((title, items)) => {
                let title = if title.is_empty() { t!("Imported playlist") } else { title };
                let made = a
                    .store
                    .create_playlist(&title, music, Some(&src))
                    .and_then(|id| a.store.add_to_playlist(id, &items).map(|n| (id, n)));
                match made {
                    Ok((id, n)) => a.toast_with(
                        t!("Saved “{}”: {}", title, many!(n, "1 video", "{} videos")),
                        &t!("Open"),
                        move |a| a.go("playlist", &id.to_string()),
                    ),
                    Err(e) => a.toast(e.to_string()),
                }
            }
            Err(e) => a.toast(tr(&qt_common::errors::friendly(&e))),
        });
    }

    /// Everything on the open list, loading the pages not seen yet first.
    pub fn whole_list(self: &Rc<Self>, then: impl FnOnce(&Rc<App>, Vec<MediaItem>) + 'static) {
        let Some(l) = self.listing() else { return };
        let items = l.cards.borrow().items();
        let next = match &*l.more.borrow() {
            More::Playlist(n) => Some(n.clone()),
            _ => None,
        };
        let Some(next) = next else { return then(self, items) };
        self.toast(t!("Reading the playlist…"));
        let (yt, url) = (self.links.youtube.clone(), l.arg.clone());
        self.task(
            async move {
                let (mut items, mut next) = (items, Some(next));
                while let Some(n) = next.take().filter(|_| items.len() < 5000) {
                    match yt.playlist(&url, Some(&n)).await {
                        Ok(p) if !p.videos.items.is_empty() => {
                            items.extend(p.videos.items);
                            next = p.videos.next;
                        }
                        _ => break,
                    }
                }
                items
            },
            then,
        );
    }
    pub fn list_title(&self) -> String {
        self.listing().map(|l| l.head.borrow().title.clone()).unwrap_or_default()
    }

    pub fn save_later(self: &Rc<Self>, i: &MediaItem) {
        let on = self.store.is_saved(&i.url).unwrap_or(false);
        if on {
            let _ = self.store.unsave(&i.url);
            let i = i.clone();
            self.toast_with(t!("Removed from Watch later"), &t!("Undo"), move |a| a.save_later(&i));
        } else {
            let v = SavedVideo {
                url: i.url.clone(),
                title: i.title.clone(),
                thumbnail: i.thumbnail.clone(),
                uploader: i.uploader.clone(),
                duration_sec: i.duration_sec,
                saved_at: now_ms(),
            };
            if self.store.save_video(&v).is_ok() {
                self.toast_with(t!("Saved to Watch later"), &t!("Open"), |a| a.go("later", ""));
            }
        }
        self.ui.global::<ui::Watch>().set_saved(!on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_the_artist() {
        assert_eq!(artist("Arijit Singh - Topic").as_deref(), Some("Arijit Singh"));
        assert_eq!(artist("Ed Sheeran, Khalid").as_deref(), Some("Ed Sheeran"));
        assert_eq!(artist("Top Hits 2023"), None);
    }
}
