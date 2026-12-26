//! The video page around the player: what the video is, comments, chapters and what comes next.
use crate::app::{App, Route, icon};
use crate::cards::CardList;
use crate::pictures::Shape;
use crate::popups::Question;
use crate::text::{t, tr};
use crate::ui::{Player, Remark, Watch};
use qt_common::{format, re, urls};
use qt_model::{Comment, ItemKind, MediaItem, VideoDetails};
use slint::{ComponentHandle, Model, ModelRc, StyledText, VecModel};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

#[derive(Clone)]
struct Said {
    c: Comment,
    indent: bool,
    open: bool,
    busy: bool,
    /// Replies already loaded, put back when opened again.
    kept: Vec<Said>,
}

#[derive(Default)]
pub struct VideoState {
    /// The clicked card, shown until the page itself has come.
    pub hint: RefCell<Option<MediaItem>>,
    page: RefCell<Option<VideoDetails>>,
    said: RefCell<Vec<Said>>,
    next: RefCell<Option<String>>,
    busy: Cell<bool>,
    related: RefCell<Vec<MediaItem>>,
    facts: RefCell<String>,
}

/// Plain text as the page shows it: links and times can be clicked.
pub fn with_links(text: &str) -> String {
    let find = re!(r"https?://[^\s<>()]+|\bwww\.[^\s<>()]+|(?:\d{1,2}:)?\d{1,2}:\d{2}\b");
    let mut out = String::new();
    let safe = |s: &str, out: &mut String| {
        for c in s.chars() {
            if matches!(
                c,
                '\\' | '`'
                    | '*'
                    | '_'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '#'
                    | '+'
                    | '-'
                    | '.'
                    | '!'
                    | '|'
                    | '~'
                    | '&'
            ) {
                out.push('\\');
            }
            out.push(c);
        }
    };
    for l in text.lines().take(400) {
        let mut at = 0;
        // Spaces at the start would make it code.
        let l = l.trim();
        for m in find.find_iter(l) {
            safe(&l[at..m.start()], &mut out);
            let s = m.as_str();
            let (word, rest) = s.split_at(s.trim_end_matches(['.', ',', ';', ':', '!', '?', '"', '\'']).len());
            let to = match format::parse_clip_time(word) {
                Some(ms) if !word.contains('/') => format!("time:{ms}"),
                _ if word.starts_with("www.") => format!("https://{word}"),
                _ => word.to_string(),
            };
            out += "[";
            safe(word, &mut out);
            out += "](";
            out += &to.replace('(', "%28").replace(')', "%29").replace('<', "%3C").replace('>', "%3E");
            out += ")";
            safe(rest, &mut out);
            at = m.end();
        }
        safe(&l[at..], &mut out);
        // A line of its own, as the author wrote it.
        out += if l.is_empty() { "\n" } else { "  \n" };
    }
    out
}

impl App {
    pub fn wire_video(self: &Rc<Self>) {
        let w = self.ui.global::<Watch>();
        w.set_autoplay(self.settings.get().autoplay_next);
        let me = Rc::downgrade(self);
        w.on_link(move |l| {
            let Some(a) = me.upgrade() else { return };
            match l.strip_prefix("time:").and_then(|t| t.parse().ok()) {
                Some(ms) => a.seek_to(ms, true),
                None if qt_youtube::link_kind(&l).is_some() => a.open_link(&l),
                None => {
                    crate::system::open_web(&l);
                }
            }
        });
        let me = Rc::downgrade(self);
        w.on_chapter(move |i| {
            let Some(a) = me.upgrade() else { return };
            if let Some(c) = a.play.chapters().get(i as usize) {
                a.seek_to(c.start_ms, true);
            }
        });
        let me = Rc::downgrade(self);
        w.on_replies(move |i| {
            if let Some(a) = me.upgrade() {
                a.replies(i as usize);
            }
        });
    }

    pub fn show_video(self: &Rc<Self>, r: &Rc<Route>, _again: bool) {
        let hint = self.video.hint.borrow_mut().take();
        if self.play.is_playing(&r.arg) && !self.play.is_song() {
            self.fill_watch();
            return;
        }
        if !urls::is_web_link(&r.arg) {
            self.play_file(Path::new(&r.arg));
            return;
        }
        // Back to a video of the list that is playing: the list stays.
        if let Some(at) = self.place_in_queue(&r.arg).filter(|_| hint.is_none()) {
            return self.jump_to(at);
        }
        let item = hint.filter(|h| h.url == r.arg).unwrap_or_else(|| {
            let id = urls::youtube_video_id(&r.arg);
            MediaItem {
                url: r.arg.clone(),
                thumbnail: id.map(|i| format!("https://i.ytimg.com/vi/{i}/hq720.jpg")),
                ..Default::default()
            }
        });
        self.play_online(item);
    }
    pub fn left_page(&self, _r: &Route) {}

    /// Shows what is known about the playing video right now.
    pub fn fill_watch(self: &Rc<Self>) {
        let Some(i) = self.play.item() else { return };
        let w = self.ui.global::<Watch>();
        let local = self.play.file().is_some();
        let known = self.video.page.borrow().as_ref().is_some_and(|d| d.item.url == i.url);
        w.set_local(local);
        w.set_title(i.title.as_str().into());
        if known && !local {
            return;
        }
        w.set_at(0.0);
        *self.video.page.borrow_mut() = None;
        self.video.said.borrow_mut().clear();
        self.video.next.borrow_mut().take();
        self.video.facts.borrow_mut().clear();
        w.set_loading(!local);
        w.set_channel(i.uploader.as_str().into());
        w.set_followers("".into());
        w.set_line("".into());
        w.set_likes("".into());
        w.set_has_about(false);
        w.set_about_open(false);
        w.set_avatar(Default::default());
        w.set_chapters(Default::default());
        w.set_remarks(Default::default());
        w.set_remarks_more(false);
        w.set_remarks_note("".into());
        w.set_related(Default::default());
        w.set_details("".into());
        self.video.related.borrow_mut().clear();
        if local {
            let l = CardList::new(&self.pictures, Shape::Row, self.folder_cards());
            self.shelves.borrow_mut().insert("related".into(), l.clone());
            w.set_related(l.model());
        }
        self.watch_buttons();
    }
    pub fn watch_failed(&self) {
        self.ui.global::<Watch>().set_loading(false);
    }
    /// Subscribed, saved: may change anywhere.
    pub fn watch_buttons(&self) {
        let Some(i) = self.play.item() else { return };
        let w = self.ui.global::<Watch>();
        w.set_saved(self.store.is_saved(&i.url).unwrap_or(false));
        w.set_followed(i.uploader_url.as_deref().is_some_and(|u| self.is_followed(u, &i.uploader)));
    }

    pub fn watch_page(self: &Rc<Self>, mut d: VideoDetails) {
        let Some(i) = self.play.item() else { return };
        if self.play.is_song() {
            return;
        }
        d.item.url = i.url.clone();
        let w = self.ui.global::<Watch>();
        w.set_loading(false);
        w.set_title(i.title.as_str().into());
        w.set_channel(d.item.uploader.as_str().into());
        w.set_followers(
            if d.subscriber_count > 0 {
                t!("{} subscribers", format::count(d.subscriber_count))
            } else {
                String::new()
            }
            .into(),
        );
        w.set_likes(if d.like_count > 0 { format::count(d.like_count) } else { String::new() }.into());
        let views = if d.item.view_count >= 0 {
            crate::text::counted(&format::views(d.item.view_count, d.item.is_live))
        } else {
            String::new()
        };
        let date = d.upload_date.clone().or(d.item.upload_date.clone()).unwrap_or_default();
        w.set_line([views, date].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ").into());
        let about = d.description.trim();
        w.set_has_about(!about.is_empty());
        w.set_about(
            StyledText::from_markdown(&with_links(about)).unwrap_or_else(|_| StyledText::from_plain_text(about)),
        );
        self.avatar(&d);
        let related: Vec<MediaItem> =
            d.related.iter().filter(|r| r.kind == ItemKind::Video || r.kind == ItemKind::Playlist).cloned().collect();
        let l = CardList::new(&self.pictures, Shape::Row, self.entries(related.clone(), false));
        self.shelves.borrow_mut().insert("related".into(), l.clone());
        w.set_related(l.model());
        *self.video.related.borrow_mut() = related;
        *self.video.next.borrow_mut() = d.comments.clone();
        w.set_remarks_note(
            if d.comments.is_none() { t!("Comments are turned off here.") } else { String::new() }.into(),
        );
        *self.video.page.borrow_mut() = Some(d);
        self.watch_buttons();
        self.queue_changed();
        self.more_comments();
    }
    fn avatar(self: &Rc<Self>, d: &VideoDetails) {
        let Some(u) = d.item.uploader_avatar.clone() else { return };
        let (d2, url) = (d.clone(), d.item.url.clone());
        let got = self.pictures.get(&u, Shape::Round, move || {
            if let Some(a) = crate::app::get()
                && a.play.is_playing(&url)
            {
                a.avatar(&d2);
            }
        });
        if let Some(i) = got {
            self.ui.global::<Watch>().set_avatar(i);
        }
    }

    /// What plays after this one when no list is playing.
    pub fn up_next(&self) -> Option<MediaItem> {
        if self.play.file().is_some() {
            return None;
        }
        self.video
            .related
            .borrow()
            .iter()
            .find(|i| i.kind == ItemKind::Video && !i.is_live && !i.is_short && !self.play.is_playing(&i.url))
            .cloned()
    }

    // Comments.

    pub fn more_comments(self: &Rc<Self>) {
        let Some(next) = self.video.next.borrow_mut().take() else { return };
        if self.video.busy.replace(true) {
            *self.video.next.borrow_mut() = Some(next);
            return;
        }
        let w = self.ui.global::<Watch>();
        w.set_remarks_busy(true);
        let url = self.play.item().map(|i| i.url).unwrap_or_default();
        let yt = self.links.youtube.clone();
        self.task(async move { yt.comments(&next).await }, move |a, r| {
            a.video.busy.set(false);
            let w = a.ui.global::<Watch>();
            w.set_remarks_busy(false);
            if !a.play.is_playing(&url) {
                // Another video since: its own comments now.
                return a.more_comments();
            }
            match r {
                Ok(p) => {
                    a.video.said.borrow_mut().extend(p.items.into_iter().map(|c| Said {
                        c,
                        indent: false,
                        open: false,
                        busy: false,
                        kept: Vec::new(),
                    }));
                    w.set_remarks_more(p.next.is_some());
                    *a.video.next.borrow_mut() = p.next;
                    if a.video.said.borrow().is_empty() {
                        w.set_remarks_note(t!("No comments yet.").into());
                    }
                }
                Err(e) => w.set_remarks_note(tr(&qt_common::errors::friendly(&e.to_string())).into()),
            }
            a.show_said();
        });
    }
    fn show_said(self: &Rc<Self>) {
        let l: Vec<Remark> = self.video.said.borrow().iter().map(|s| self.remark(s)).collect();
        let w = self.ui.global::<Watch>();
        let old = w.get_remarks();
        // New ones are added at the end: the ones on screen stay as they are.
        if let Some(m) = old.as_any().downcast_ref::<VecModel<Remark>>()
            && m.row_count() > 0
        {
            for (i, r) in l.iter().enumerate() {
                match m.row_data(i) {
                    Some(o) if o == *r => {}
                    Some(_) => m.set_row_data(i, r.clone()),
                    None => m.push(r.clone()),
                }
            }
            while m.row_count() > l.len() {
                m.remove(m.row_count() - 1);
            }
            return;
        }
        w.set_remarks(ModelRc::new(VecModel::from(l)));
    }
    fn remark(self: &Rc<Self>, s: &Said) -> Remark {
        let c = &s.c;
        let pic = self.pictures.get(c.author_avatar.as_deref().unwrap_or_default(), Shape::Round, || {
            if let Some(a) = crate::app::get() {
                a.show_said();
            }
        });
        Remark {
            author: c.author.as_str().into(),
            text: c.text.as_str().into(),
            likes: if c.like_count > 0 { format::count(c.like_count) } else { String::new() }.into(),
            date: crate::text::counted(c.date.as_deref().unwrap_or_default()).into(),
            replies: match c.reply_count {
                _ if c.replies.is_none() => String::new(),
                _ if s.indent => t!("More replies"),
                n if n <= 0 => String::new(),
                1 => t!("1 reply"),
                n => t!("{} replies", n),
            }
            .into(),
            indent: s.indent,
            picture: pic.unwrap_or_default(),
            letter: c
                .author
                .trim_start_matches('@')
                .chars()
                .next()
                .map(|x| x.to_uppercase().to_string())
                .unwrap_or_default()
                .into(),
            open: s.open,
            busy: s.busy,
        }
    }
    fn replies(self: &Rc<Self>, i: usize) {
        let ask = {
            let mut l = self.video.said.borrow_mut();
            let Some(s) = l.get_mut(i).filter(|s| !s.busy) else { return };
            if s.indent {
                s.busy = true;
                s.c.replies.clone().map(|c| (c, s.c.clone()))
            } else if s.open {
                s.open = false;
                let end = l.iter().skip(i + 1).take_while(|x| x.indent).count();
                let gone: Vec<Said> = l.drain(i + 1..i + 1 + end).collect();
                l[i].kept = gone;
                None
            } else if !s.kept.is_empty() {
                s.open = true;
                let back = std::mem::take(&mut s.kept);
                l.splice(i + 1..i + 1, back);
                None
            } else {
                s.busy = true;
                s.c.replies.clone().map(|c| (c, s.c.clone()))
            }
        };
        self.show_said();
        let Some((cursor, of)) = ask else { return };
        let yt = self.links.youtube.clone();
        self.task(async move { yt.comments(&cursor).await }, move |a, r| {
            {
                let mut l = a.video.said.borrow_mut();
                let Some(at) = l.iter().position(|s| s.busy && s.c == of) else { return };
                l[at].busy = false;
                if let Ok(mut p) = r {
                    // Under the last one stands "More replies".
                    if let Some(c) = p.items.last_mut() {
                        c.replies = p.next;
                    }
                    if l[at].indent {
                        l[at].c.replies = None;
                    } else {
                        l[at].open = true;
                    }
                    l.splice(
                        at + 1..at + 1,
                        p.items.into_iter().map(|c| Said {
                            c,
                            indent: true,
                            open: false,
                            busy: false,
                            kept: Vec::new(),
                        }),
                    );
                } else {
                    a.toast(t!("The replies didn't come. Try again."));
                }
            }
            a.show_said();
        });
    }

    // Files.

    /// Size, codec and length of the playing file, once.
    pub fn file_facts(self: &Rc<Self>, s: &qt_player::State) {
        let Some(f) = self.play.file() else { return };
        if !self.video.facts.borrow().is_empty() {
            return;
        }
        let size = std::fs::metadata(&f).map(|m| format::bytes(m.len() as i64)).unwrap_or_default();
        let codec = |k| s.tracks_of(k).find(|t| t.selected).map(|t| t.codec.to_uppercase()).unwrap_or_default();
        let l = [
            format!("{} × {}", s.width, s.height),
            codec(qt_player::TrackKind::Video),
            codec(qt_player::TrackKind::Audio),
            size,
            format::duration(s.duration_ms / 1000),
            f.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        ];
        let text = l.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  ");
        self.ui.global::<Watch>().set_details(text.as_str().into());
        *self.video.facts.borrow_mut() = text;
    }
    pub fn file_details(self: &Rc<Self>) {
        let Some(f) = self.play.file() else { return };
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let facts = self.video.facts.borrow().replace("  ·  ", "\n");
        let facts = if facts.is_empty() { f.to_string_lossy().into_owned() } else { facts };
        self.ask(Question::new(name, facts, t!("OK")), |_, _| Ok(()));
    }
    pub fn show_file(&self, path: &str) {
        let p = std::path::PathBuf::from(path);
        if !p.exists() {
            return self.toast(t!("This file is gone."));
        }
        // Asking the file manager may take a moment.
        self.rt.spawn_blocking(move || crate::system::show_in_folder(&p));
    }
    fn save_sound(self: &Rc<Self>) {
        let Some(f) = self.play.file() else { return };
        self.toast(t!("Saving the sound…"));
        self.task(
            async move {
                let info = qt_download::ffmpeg::info(&f).await.ok_or("This file can't be read")?;
                let codec = info.audio.first().ok_or("This video has no sound")?.clone();
                // Copied as it is when a sound file can hold it, else made into MP3.
                let (ext, how): (&str, &[&str]) = match codec.as_str() {
                    "aac" => ("m4a", &["-c:a", "copy"]),
                    "mp3" => ("mp3", &["-c:a", "copy"]),
                    "opus" => ("opus", &["-c:a", "copy"]),
                    "flac" => ("flac", &["-c:a", "copy"]),
                    _ => ("mp3", &["-c:a", "libmp3lame", "-b:a", "192k"]),
                };
                let mut to = f.with_extension(ext);
                let mut n = 1;
                while to.exists() {
                    to = f
                        .with_file_name(format!("{} ({n}).{ext}", f.file_stem().unwrap_or_default().to_string_lossy()));
                    n += 1;
                }
                let part = to.with_extension(format!("part.{ext}"));
                let mut a: Vec<String> =
                    vec!["-i".into(), f.to_string_lossy().into_owned(), "-vn".into(), "-map".into(), "0:a:0".into()];
                a.extend(how.iter().map(|s| s.to_string()));
                a.push(part.to_string_lossy().into_owned());
                let r = qt_download::ffmpeg::run(&a, |_, _| {}).await;
                if let Err(e) = r {
                    let _ = tokio::fs::remove_file(&part).await;
                    return Err(e.to_string());
                }
                tokio::fs::rename(&part, &to).await.map_err(|e| e.to_string())?;
                Ok::<_, String>(to)
            },
            |a, r| match r {
                Ok(p) => {
                    if let Some(w) = a.works.get() {
                        let e = w.engine.clone();
                        a.blocking(move || e.find_files().ok(), |a, _| a.refresh_downloads());
                    }
                    a.toast_with(
                        t!("Saved: {}", p.file_name().unwrap_or_default().to_string_lossy()),
                        &t!("Show"),
                        move |a| a.show_file(&p.to_string_lossy()),
                    );
                }
                Err(e) => a.toast(tr(&e)),
            },
        );
    }

    /// Ctrl+D.
    pub fn download_playing(self: &Rc<Self>) -> bool {
        match self.play.item().filter(|i| urls::is_web_link(&i.url)) {
            Some(i) => self.open_sheet_for(&i),
            None => return false,
        }
        true
    }

    pub fn run_video(self: &Rc<Self>, name: &str, arg: &str) -> bool {
        let now = self.play.item();
        match (name, now) {
            ("autoplay", _) => {
                self.set(|s| s.autoplay_next = !arg.is_empty());
                self.ui.global::<Watch>().set_autoplay(!arg.is_empty());
            }
            ("more-comments", _) => self.more_comments(),
            ("queue-save", Some(_)) => {
                let l: Vec<MediaItem> = self.list_of("music-queue").map(|l| l.items()).unwrap_or_default();
                self.save_to_playlist(l, true);
            }
            ("channel", Some(i)) => self.open_channel_of(&i),
            ("follow", Some(i)) => {
                let avatar = self.video.page.borrow().as_ref().and_then(|d| d.item.uploader_avatar.clone());
                if let Some(u) = &i.uploader_url {
                    self.follow(u, &i.uploader, avatar);
                }
            }
            ("video-download" | "song-download", Some(i)) if urls::is_web_link(&i.url) => self.open_sheet_for(&i),
            ("later", Some(i)) => self.save_later(&i),
            ("video-playlist", Some(i)) => self.save_to_playlist(vec![i], false),
            ("song-playlist", Some(i)) => self.save_to_playlist(vec![i], true),
            ("video-share", Some(i)) => self.share(&i.url),
            ("video-folder", Some(i)) => self.show_file(&i.url),
            ("extract", Some(_)) => self.save_sound(),
            (
                "video-download" | "song-download" | "channel" | "follow" | "later" | "video-playlist"
                | "song-playlist" | "video-share" | "video-folder" | "extract" | "queue-save",
                _,
            ) => {
                let _ = (icon!(self, info), self.ui.global::<Player>().get_active());
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_and_times() {
        let m = with_links("0:00 Start\n1:02:03 End *x* https://a.b/c_d, ok");
        assert!(m.contains(r"[0:00](time:0) Start"), "{m}");
        assert!(
            m.contains("(time:3723000)") && m.contains(r"\*x\*") && m.contains("](https://a.b/c_d)\\, ok")
                || m.contains("](https://a.b/c_d), ok"),
            "{m}"
        );
        assert!(StyledText::from_markdown(&m).is_ok());
    }
}
