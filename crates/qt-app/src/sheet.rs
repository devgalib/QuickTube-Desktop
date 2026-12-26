//! The download window: which format, which part, when, and what else goes into the file.
use crate::app::App;
use crate::home::model;
use crate::pictures::Shape;
use crate::popups::Question;
use crate::text::{t, tr};
use crate::ui::{Format, Sheet, Tick};
use qt_common::{format, urls};
use qt_download::choices::{self, Extras, Source, with_mp3};
use qt_extract::{Found, link::Shown};
use qt_model::{DownloadOption, FormatKind, MediaItem, default_quality, download_later, now_ms};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
pub struct SheetState {
    url: RefCell<String>,
    hint: RefCell<Option<MediaItem>>,
    /// What the browser window showed; and the same for the window about to open.
    shown: RefCell<Option<Shown>>,
    next: RefCell<Option<Shown>>,
    turn: Cell<u64>,
    found: RefCell<Option<Found>>,
    options: RefCell<Vec<DownloadOption>>,
    /// The rows on screen, as places in `options`.
    rows: RefCell<Vec<usize>>,
    chosen: Cell<usize>,
    /// The one chosen beforehand; it stays in the short list.
    first: Cell<usize>,
    all: Cell<bool>,
    ticks: RefCell<Vec<bool>>,
    as_video: Cell<bool>,
    cut: Cell<Option<(i64, i64)>>,
    later: Cell<usize>,
    later_at: Cell<i64>,
    languages: RefCell<Vec<String>>,
    inside: Cell<bool>,
    cover: Cell<bool>,
    have: Cell<i64>,
}

fn is_photo_video(o: &DownloadOption) -> bool {
    !o.images.is_empty()
}

/// Two for sound, three for video: the usual choices, always with the one chosen beforehand.
pub fn short_list(o: &[DownloadOption], best: usize) -> Vec<usize> {
    let sound: Vec<usize> = (0..o.len()).filter(|i| o[*i].kind == FormatKind::Audio).collect();
    let mut a: Vec<usize> = Vec::new();
    for ext in ["m4a", "mp3"] {
        a.extend(sound.iter().copied().filter(|i| o[*i].ext == ext).max_by_key(|i| (o[*i].bitrate, usize::MAX - i)));
    }
    if a.len() < 2 {
        a.extend(sound.iter().copied().filter(|i| !a.contains(i)).take(2 - a.len()).collect::<Vec<_>>());
    }
    let video: Vec<usize> = (0..o.len()).filter(|i| o[*i].kind != FormatKind::Audio).collect();
    let first_of = |h: i32| video.iter().copied().find(|i| o[*i].height == h);
    let mut v: Vec<usize> = if video.contains(&best) { vec![best] } else { Vec::new() };
    for h in [1080, 720, 360, 480, 1440, 240, 2160] {
        if let Some(i) = first_of(h).filter(|i| v.len() < 3 && !v.iter().any(|x| o[*x].height == o[*i].height)) {
            v.push(i);
        }
    }
    for i in &video {
        if v.len() < 3 && !v.contains(i) && (o[*i].height == 0 || !v.iter().any(|x| o[*x].height == o[*i].height)) {
            v.push(*i);
        }
    }
    if a.len() > 1 && sound.contains(&best) && !a.contains(&best) {
        a[1] = best;
    }
    a.sort_unstable();
    v.sort_by_key(|i| (-o[*i].height, *i));
    v.into_iter().chain(a).collect()
}

impl App {
    pub fn wire_sheet(self: &Rc<Self>) {
        let g = self.ui.global::<Sheet>();
        let me = Rc::downgrade(self);
        g.on_run(move |w, i| {
            if let Some(a) = me.upgrade() {
                a.sheet_run(&w, i);
            }
        });
        let me = Rc::downgrade(self);
        g.on_slide(move |from, to, _| {
            let Some(a) = me.upgrade() else { return };
            let long = a.sheet_long() as f64;
            let ms = |x: f32| (f64::from(x) * long / 1000.0).round() as i64 * 1000;
            a.set_cut(ms(from), ms(to), false);
        });
        let me = Rc::downgrade(self);
        g.on_cut(move |from, to| {
            let Some(a) = me.upgrade() else { return };
            let long = a.sheet_long();
            let now = a.sheet.cut.get().unwrap_or((0, long));
            let read = |s: &str, old: i64| if s.trim().is_empty() { Some(old) } else { format::parse_clip_time(s) };
            match (read(&from, now.0), read(&to, now.1)) {
                (Some(x), Some(y)) if x < y && x < long => a.set_cut(x, y.min(long), true),
                _ => {
                    a.toast(t!("Type times like 1:30, the end after the start."));
                    a.show_cut(true);
                }
            }
        });
    }

    pub fn open_sheet(self: &Rc<Self>, url: &str) {
        self.sheet_for(url, None);
    }
    pub fn open_sheet_for(self: &Rc<Self>, i: &MediaItem) {
        self.sheet_for(&i.url.clone(), Some(i.clone()));
    }
    pub fn sheet_shown(self: &Rc<Self>, s: Shown) {
        let hint = MediaItem {
            url: s.page.clone(),
            title: s.title.clone(),
            thumbnail: s.thumbnail.clone(),
            duration_sec: s.seconds.map_or(-1, |x| x as i64),
            ..Default::default()
        };
        let page = s.page.clone();
        *self.sheet.next.borrow_mut() = Some(s);
        self.sheet_for(&page, Some(hint));
    }
    fn sheet_for(self: &Rc<Self>, url: &str, hint: Option<MediaItem>) {
        *self.sheet.shown.borrow_mut() = self.sheet.next.take();
        let s = &self.sheet;
        *s.url.borrow_mut() = url.to_string();
        *s.hint.borrow_mut() = hint;
        s.found.borrow_mut().take();
        s.options.borrow_mut().clear();
        s.ticks.borrow_mut().clear();
        s.all.set(false);
        s.as_video.set(false);
        s.cut.set(None);
        s.later.set(0);
        s.languages.borrow_mut().clear();
        s.inside.set(false);
        s.cover.set(false);
        s.have.set(0);
        let g = self.ui.global::<Sheet>();
        g.set_state("loading".into());
        g.set_fold("".into());
        g.set_have("".into());
        g.set_error("".into());
        g.set_details("".into());
        g.set_details_open(false);
        g.set_can_cut(false);
        g.set_can_video(false);
        g.set_picture(Default::default());
        g.set_open(true);
        self.sheet_title();
        self.show_later();
        self.look_up();
    }
    fn look_up(self: &Rc<Self>) {
        let turn = self.sheet.turn.get() + 1;
        self.sheet.turn.set(turn);
        self.ui.global::<Sheet>().set_state("loading".into());
        let (links, url) = (self.links.clone(), self.sheet.url.borrow().clone());
        let shown = self.sheet.shown.borrow().clone();
        let work = async move {
            match shown {
                Some(s) => links.shown(&s).await,
                None => links.resolve(&url, &[]).await,
            }
        };
        self.task(work, move |a, f| {
            if a.sheet.turn.get() == turn && a.ui.global::<Sheet>().get_open() {
                a.sheet_found(f);
            }
        });
    }

    fn sheet_title(self: &Rc<Self>) {
        let g = self.ui.global::<Sheet>();
        let f = self.sheet.found.borrow();
        let hint = self.sheet.hint.borrow();
        let url = self.sheet.url.borrow();
        let title = f
            .as_ref()
            .map(|f| f.title.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| hint.as_ref().map(|h| h.title.clone()))
            .unwrap_or_default();
        let site = urls::host(&url).unwrap_or_default().trim_start_matches("www.").to_string();
        g.set_title(if title.is_empty() { site.clone() } else { title }.into());
        let long = f
            .as_ref()
            .map(|f| f.duration_sec)
            .filter(|d| *d > 0)
            .or_else(|| hint.as_ref().map(|h| h.duration_sec))
            .filter(|d| *d > 0);
        let by = hint.as_ref().map(|h| h.uploader.clone()).filter(|u| !u.is_empty()).unwrap_or(site);
        g.set_line(
            [Some(by), long.map(format::duration)].into_iter().flatten().collect::<Vec<_>>().join("  ·  ").into(),
        );
        let pic = f
            .as_ref()
            .and_then(|f| f.thumbnail.clone())
            .or_else(|| hint.as_ref().and_then(|h| h.thumbnail.clone()))
            .unwrap_or_default();
        let turn = self.sheet.turn.get();
        let got = self.pictures.get(&pic, Shape::Row, move || {
            if let Some(a) = crate::app::get()
                && a.sheet.turn.get().abs_diff(turn) <= 1
            {
                a.sheet_title();
            }
        });
        if let Some(i) = got {
            g.set_picture(i);
        }
    }

    fn sheet_found(self: &Rc<Self>, f: Found) {
        let g = self.ui.global::<Sheet>();
        if f.options.is_empty() || f.error.is_some() && f.options.is_empty() {
            let why = f.error.clone().unwrap_or_else(|| "No video found on this page".into());
            let title = match () {
                _ if f.gone => t!("This isn't there any more"),
                _ if f.is_live => t!("This is a live stream"),
                _ if why.contains("DRM") => t!("Protected video (DRM)"),
                _ => t!("Couldn't get this video"),
            };
            g.set_error_title(title.into());
            let live = t!("Live videos can be watched here and downloaded when they are over.");
            g.set_error(if f.is_live { live } else { tr(&qt_common::errors::friendly(&why)) }.into());
            g.set_details(f.report.join("\n").into());
            g.set_browser_text(t!("Open in the browser").into());
            g.set_state("error".into());
            *self.sheet.found.borrow_mut() = Some(f);
            return;
        }
        let s = &self.sheet;
        let opts = if f.items { f.options.clone() } else { with_mp3(f.options.clone(), f.duration_sec) };
        let quality = self.settings.get().default_quality;
        let best = choices::default_choice(&opts, &quality)
            .and_then(|b| opts.iter().position(|o| o.id == b.id && o.title == b.title))
            .unwrap_or(0);
        s.chosen.set(best);
        s.first.set(best);
        g.set_can_video(f.items && opts.iter().any(is_photo_video));
        *s.ticks.borrow_mut() = vec![true; opts.len()];
        g.set_can_cut(f.cuttable && f.duration_sec > 1);
        g.set_extras(!f.items && (self.settings.get().download_extras || f.audio_languages.len() > 1));
        g.set_has_captions(!f.subtitles.is_empty());
        *s.languages.borrow_mut() = Vec::new();
        *s.options.borrow_mut() = opts;
        let items = f.items;
        *s.found.borrow_mut() = Some(f);
        self.sheet_title();
        g.set_state(if items { "items" } else { "ready" }.into());
        self.show_formats();
        self.show_items();
        self.show_extras();
        self.show_cut(true);
        self.look_for_existing();
    }

    fn show_formats(self: &Rc<Self>) {
        let s = &self.sheet;
        let g = self.ui.global::<Sheet>();
        let o = s.options.borrow();
        let whole: Vec<usize> = {
            let v = (0..o.len()).filter(|i| o[*i].kind != FormatKind::Audio);
            v.chain((0..o.len()).filter(|i| o[*i].kind == FormatKind::Audio)).collect()
        };
        let short = short_list(&o, s.first.get());
        g.set_has_more(whole.len() > short.len());
        g.set_all(s.all.get());
        let rows = if s.all.get() { whole } else { short };
        let mut last = None;
        let list = rows
            .iter()
            .map(|i| {
                let x = &o[*i];
                let sound = x.kind == FormatKind::Audio;
                let head = if last != Some(sound) {
                    if sound { t!("Sound only") } else { t!("Video") }
                } else {
                    String::new()
                };
                last = Some(sound);
                let size = x.total_size();
                let part = s.cut.get().map_or(1.0, |(a, b)| (b - a) as f64 / self.sheet_long().max(1) as f64);
                let info = [
                    x.ext.to_uppercase(),
                    x.codec.clone(),
                    if x.fps > 30 { format!("{} fps", x.fps) } else { String::new() },
                ];
                let info = info
                    .into_iter()
                    .chain(x.info.split(" · ").map(crate::text::counted))
                    .filter(|s| !s.is_empty())
                    .fold(Vec::new(), |mut l: Vec<String>, s| {
                        if !l.iter().any(|p| p.eq_ignore_ascii_case(&s)) {
                            l.push(s);
                        }
                        l
                    });
                let badge = match x.height {
                    2160.. => "4K".into(),
                    1440 => "2K".into(),
                    _ => String::new(),
                };
                Format {
                    title: crate::text::counted(&x.title).into(),
                    info: info.join("  ·  ").into(),
                    size: if size > 0 {
                        format!("{}{}", if part < 1.0 { "≈ " } else { "" }, format::bytes((size as f64 * part) as i64))
                    } else {
                        String::new()
                    }
                    .into(),
                    badge: badge.into(),
                    head: head.into(),
                    on: *i == s.chosen.get(),
                }
            })
            .collect();
        *s.rows.borrow_mut() = rows;
        g.set_formats(model(list));
        self.sheet_button();
    }
    fn show_items(self: &Rc<Self>) {
        let s = &self.sheet;
        if !s.found.borrow().as_ref().is_some_and(|f| f.items) {
            return;
        }
        let g = self.ui.global::<Sheet>();
        let ticks = s.ticks.borrow().clone();
        let o = s.options.borrow().clone();
        let turn = s.turn.get();
        let l: Vec<Tick> = o
            .iter()
            .zip(&ticks)
            .enumerate()
            .filter(|(_, (o, _))| !is_photo_video(o))
            .map(|(n, (o, on))| {
                let pic = o
                    .thumbnail
                    .clone()
                    .unwrap_or_else(|| if o.kind == FormatKind::Image { o.url.clone() } else { String::new() });
                let got = self.pictures.get(&pic, Shape::Square, move || {
                    if let Some(a) = crate::app::get()
                        && a.sheet.turn.get() == turn
                    {
                        a.show_items();
                    }
                });
                Tick {
                    text: t!("Item {}", n + 1).into(),
                    on: *on,
                    picture: got.unwrap_or_default(),
                    video: o.kind == FormatKind::Video,
                }
            })
            .collect();
        g.set_items_on(l.iter().filter(|t| t.on).count() as i32);
        g.set_items(model(l));
        g.set_as_video(s.as_video.get());
        self.sheet_button();
    }
    fn show_extras(&self) {
        let s = &self.sheet;
        let g = self.ui.global::<Sheet>();
        let f = s.found.borrow();
        let on = s.languages.borrow();
        let l = f.as_ref().map(|f| f.audio_languages.clone()).unwrap_or_default();
        let l = if l.len() > 1 { l } else { Vec::new() };
        g.set_languages(model(
            l.iter()
                .map(|l| Tick {
                    text: l.label.as_str().into(),
                    on: on.contains(&l.id) || on.is_empty() && l.original,
                    ..Default::default()
                })
                .collect(),
        ));
        g.set_captions_inside(s.inside.get());
        g.set_cover(s.cover.get());
    }
    fn sheet_long(&self) -> i64 {
        self.sheet.found.borrow().as_ref().map_or(0, |f| f.duration_sec * 1000)
    }
    fn set_cut(self: &Rc<Self>, from: i64, to: i64, move_knobs: bool) {
        let long = self.sheet_long();
        let whole = from <= 0 && to >= long - 500;
        self.sheet.cut.set((!whole).then_some((from.max(0), to.min(long))));
        self.show_cut(move_knobs);
        self.show_formats();
    }
    fn show_cut(&self, move_knobs: bool) {
        let long = self.sheet_long();
        let g = self.ui.global::<Sheet>();
        let (a, b) = self.sheet.cut.get().unwrap_or((0, long));
        g.set_cut_a(format::clip_time(a).into());
        g.set_cut_b(format::clip_time(b).into());
        g.set_cut_line(
            if self.sheet.cut.get().is_some() {
                format!("{} – {}", format::clip_time(a), format::clip_time(b))
            } else {
                String::new()
            }
            .into(),
        );
        if move_knobs && long > 0 {
            g.set_cut_from(a as f32 / long as f32);
            g.set_cut_to(b as f32 / long as f32);
        }
    }
    fn show_later(&self) {
        let g = self.ui.global::<Sheet>();
        let at = self.sheet.later_at.get();
        let chosen = self.sheet.later.get();
        let clock = |ms: i64| {
            chrono::DateTime::from_timestamp_millis(ms)
                .map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_default()
        };
        let last = if chosen == 3 { t!("At {}", clock(at)) } else { t!("At a time you choose…") };
        let l = [t!("Right now"), t!("In an hour"), t!("Tonight at 1:00"), last];
        g.set_later(model(
            l.iter()
                .enumerate()
                .map(|(i, x)| Tick { text: x.as_str().into(), on: i == chosen, ..Default::default() })
                .collect(),
        ));
        g.set_later_line(if chosen == 0 { String::new() } else { clock(at) }.into());
    }

    fn sheet_button(&self) {
        let s = &self.sheet;
        let g = self.ui.global::<Sheet>();
        let later = s.later.get() > 0;
        let items = s.found.borrow().as_ref().is_some_and(|f| f.items);
        let text = if items && !s.as_video.get() {
            let n = g.get_items_on();
            if n == 1 { t!("Download 1 item") } else { t!("Download {} items", n) }
        } else if later {
            t!("Download later")
        } else if s.have.get() > 0 {
            t!("Download again")
        } else {
            let o = s.options.borrow();
            o.get(s.chosen.get()).filter(|_| !items).map_or_else(|| t!("Download"), |o| t!("Download {}", tr(&o.title)))
        };
        g.set_button(text.into());
    }

    fn requests(&self) -> Vec<qt_model::DownloadRequest> {
        let s = &self.sheet;
        let f = s.found.borrow();
        let Some(f) = f.as_ref() else { return Vec::new() };
        let o = s.options.borrow();
        let src = Source {
            title: f.title.clone(),
            page_url: Some(f.page_url.clone()),
            thumbnail: f.thumbnail.clone(),
            duration_sec: f.duration_sec,
            headers: f.headers.clone(),
        };
        let after = if s.later.get() > 0 { s.later_at.get() } else { 0 };
        let mut l = Vec::new();
        if f.items && !s.as_video.get() {
            let ticks = s.ticks.borrow();
            let many = o.iter().zip(&*ticks).filter(|(o, t)| **t && !is_photo_video(o)).count() > 1;
            for (n, (o, _)) in o.iter().zip(&*ticks).enumerate().filter(|(_, (o, t))| **t && !is_photo_video(o)) {
                let title = if many { format!("{} {}", src.title, n + 1) } else { src.title.clone() };
                l.push(choices::request(
                    o,
                    &Source { title, thumbnail: o.thumbnail.clone().or(src.thumbnail.clone()), ..src.clone() },
                ));
            }
        } else {
            let pick = if f.items { o.iter().find(|o| is_photo_video(o)) } else { o.get(s.chosen.get()) };
            let Some(pick) = pick else { return l };
            let x = Extras {
                languages: s.languages.borrow().clone(),
                save_thumbnail: s.cover.get(),
                embed_subtitles: s.inside.get(),
            };
            let (pick, extras) = choices::apply_extras(pick, &f.audio_languages, &x);
            let mut r = choices::request(&pick, &src);
            r.extras = extras;
            if let Some((a, b)) = s.cut.get() {
                r = choices::cut(r, a, b);
            }
            l.push(r);
        }
        l.iter_mut().for_each(|r| r.start_after = after);
        l
    }
    fn look_for_existing(self: &Rc<Self>) {
        let have = self.requests().first().and_then(|r| self.works.get()?.engine.find_existing(r).ok()?);
        let g = self.ui.global::<Sheet>();
        self.sheet.have.set(have.as_ref().map_or(0, |t| t.id));
        g.set_have(
            have.map_or(String::new(), |t| {
                [t.quality.clone().unwrap_or_default(), t.file_name().to_string()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            })
            .into(),
        );
        self.sheet_button();
    }

    /// A picture quality chosen by hand is the one chosen next time too. Who set sound as usual keeps that.
    fn choose_format(&self, n: usize) {
        let before = self.sheet.chosen.replace(n);
        let height = self.sheet.options.borrow().get(n).filter(|o| o.kind == FormatKind::Video).map_or(0, |o| o.height);
        let sound = matches!(self.settings.get().default_quality.as_str(), "AUDIO" | "MP3");
        if n != before && height > 0 && !sound {
            self.settings.update(|s| s.default_quality = format!("P{}", default_quality::usual(height)));
        }
    }

    fn sheet_run(self: &Rc<Self>, what: &str, i: i32) {
        let s = &self.sheet;
        let g = self.ui.global::<Sheet>();
        match what {
            "close" => {
                s.turn.set(s.turn.get() + 1);
                g.set_open(false);
                self.ui.invoke_focus_page();
            }
            "start" => self.sheet_start(),
            "format" => {
                if let Some(n) = s.rows.borrow().get(i as usize) {
                    self.choose_format(*n);
                }
                self.show_formats();
                self.look_for_existing();
            }
            "move" => {
                let rows = s.rows.borrow().clone();
                let at = rows.iter().position(|r| *r == s.chosen.get()).unwrap_or(0) as i32;
                if let Some(n) = rows.get((at + i).clamp(0, rows.len().max(1) as i32 - 1) as usize) {
                    self.choose_format(*n);
                }
                self.show_formats();
                self.look_for_existing();
            }
            "all" => {
                s.all.set(!s.all.get());
                self.show_formats();
            }
            "item" => {
                if let Some(t) = s.ticks.borrow_mut().get_mut(i as usize) {
                    *t = !*t;
                }
                self.show_items();
            }
            "as-video" => {
                s.as_video.set(i == 1);
                self.show_items();
            }
            "uncut" => {
                s.cut.set(None);
                self.show_cut(true);
                self.show_formats();
            }
            "later" => {
                let now = now_ms();
                match i {
                    1 => s.later_at.set(now + 3_600_000),
                    2 => s.later_at.set(download_later::tonight(now)),
                    3 => {
                        let mut q = Question::new(t!("Download at"), t!("The app must be open then."), t!("Set"));
                        q.field = Some((t!("Time, like 23:30"), String::new()));
                        return self.ask(q, |a, r| {
                            let time = chrono::NaiveTime::parse_from_str(&r.value, "%H:%M")
                                .map_err(|_| t!("Type a time like 23:30."))?;
                            use chrono::Timelike;
                            a.sheet.later_at.set(download_later::at(time.hour(), time.minute(), now_ms()));
                            a.sheet.later.set(3);
                            a.show_later();
                            a.sheet_button();
                            Ok(())
                        });
                    }
                    _ => {}
                }
                s.later.set(i as usize);
                self.show_later();
                self.sheet_button();
            }
            "language" => {
                let f = s.found.borrow();
                let Some(l) = f.as_ref().map(|f| &f.audio_languages) else { return };
                {
                    let mut on = s.languages.borrow_mut();
                    // The original counts as chosen until something else is.
                    if on.is_empty() {
                        on.extend(l.iter().find(|x| x.original).map(|x| x.id.clone()));
                    }
                    if let Some(x) = l.get(i as usize) {
                        match on.iter().position(|o| *o == x.id) {
                            Some(p) if on.len() > 1 => {
                                on.remove(p);
                            }
                            Some(_) => {}
                            None => on.push(x.id.clone()),
                        }
                    }
                }
                self.show_extras();
            }
            "inside" => {
                s.inside.set(i == 1);
                self.show_extras();
            }
            "cover" => {
                s.cover.set(i == 1);
                self.show_extras();
            }
            "again" => {
                self.links.youtube.forget(&s.url.borrow());
                self.look_up();
            }
            "browser" => {
                let u = s.url.borrow().clone();
                self.sheet_run("close", 0);
                self.browse(Some(&u));
            }
            "copy-details" => {
                if crate::system::copy(&g.get_details()) {
                    self.toast(t!("Copied"));
                }
            }
            "play-have" => {
                let t = self.store.download(s.have.get()).ok().flatten();
                if let Some(t) = t {
                    self.sheet_run("close", 0);
                    self.open_download(&t);
                }
            }
            other => log::warn!("no download window action {other}"),
        }
    }

    fn sheet_start(self: &Rc<Self>) {
        let g = self.ui.global::<Sheet>();
        if !matches!(g.get_state().as_str(), "ready" | "items") {
            return;
        }
        let Some(w) = self.works.get() else { return self.toast(t!("Downloads aren't ready yet.")) };
        let l = self.requests();
        if l.is_empty() {
            return self.toast(t!("Tick at least one."));
        }
        let mut error = None;
        for r in &l {
            if let Err(e) = w.engine.enqueue(r) {
                error = Some(e.to_string());
            }
        }
        if let Some(e) = error {
            return self.toast(tr(&qt_common::errors::friendly(&e)));
        }
        let later = self.sheet.later.get() > 0;
        self.sheet_run("close", 0);
        let text = if later { t!("Downloads at {}", g.get_later_line()) } else { t!("Downloading") };
        self.toast_with(text, &t!("Show"), |a| a.go("downloads", ""));
        self.refresh_downloads();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn o(kind: FormatKind, ext: &str, height: i32) -> DownloadOption {
        DownloadOption {
            kind,
            ext: ext.into(),
            height,
            title: format!("{ext}{height}"),
            id: format!("{ext}{height}"),
            ..Default::default()
        }
    }
    #[test]
    fn short_list_has_two_sounds_and_three_videos() {
        use FormatKind::{Audio, Video};
        let mut l: Vec<_> = [2160, 1440, 1080, 720, 480, 360, 144].map(|h| o(Video, "mp4", h)).into();
        l.extend([o(Audio, "m4a", 0), o(Audio, "opus", 0), o(Audio, "mp3", 0)]);
        assert_eq!(short_list(&l, 3), [2, 3, 5, 7, 9]);
        // A chosen 4K stays visible.
        assert!(short_list(&l, 0).contains(&0));
        assert_eq!(short_list(&l[3..4], 0), [0]);
    }
}
