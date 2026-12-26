//! YouTube and YouTube Music through the same internal API their own apps use, without an account.
//!
//! Browsing (search, channels, comments) and streams use different calls, so a stream problem never breaks a page.
mod parse;
mod streams;

pub use streams::codec_name;

use qt_common::{re, urls};
use qt_model::*;
use qt_net::{Error, Http, Result, header_of, headers, json::Jx};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const WEB: (&str, &str) = ("WEB", "2.20261220.01.00");
const MUSIC: (&str, &str) = ("WEB_REMIX", "1.20261216.01.00");

/// A client that still hands out plain stream addresses (tested 26 Dec 2026, see docs/DECISIONS.md).
struct StreamClient {
    name: &'static str,
    number: &'static str,
    version: &'static str,
    user_agent: &'static str,
    extra: &'static [(&'static str, &'static str)],
}

const STREAM_CLIENTS: [StreamClient; 2] = [
    StreamClient {
        name: "ANDROID_VR",
        number: "28",
        version: "1.65.10",
        user_agent: "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        extra: &[
            ("deviceMake", "Oculus"),
            ("deviceModel", "Quest 3"),
            ("osName", "Android"),
            ("osVersion", "12L"),
            ("androidSdkVersion", "32"),
        ],
    },
    StreamClient {
        name: "IOS",
        number: "5",
        version: "21.02.3",
        user_agent: "com.google.ios.youtube/21.02.3 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        extra: &[
            ("deviceMake", "Apple"),
            ("deviceModel", "iPhone16,2"),
            ("osName", "iPhone"),
            ("osVersion", "18.3.2.22D82"),
        ],
    },
];

/// How long a refusal of the app's own stream lookup is remembered, so the next videos don't wait for it again.
const REFUSED_FOR: Duration = Duration::from_secs(60 * 60);

/// Another way to a video's streams (yt-dlp), for when YouTube gives this app only the start of them. The answer has
/// the shape of YouTube's own player answer; the second value is the user agent the addresses were made for.
pub trait StreamHelper: Send + Sync {
    fn streams<'a>(
        &'a self,
        url: &'a str,
    ) -> futures_util::future::BoxFuture<'a, std::result::Result<(Value, String), String>>;
}

const DETAILS_KEPT: usize = 30;
const DETAILS_AGE: Duration = Duration::from_secs(30 * 60);

type Kept = Vec<(String, Instant, Arc<VideoDetails>)>;

#[derive(Clone)]
pub struct YouTube {
    http: Http,
    visitor: Arc<Mutex<Option<String>>>,
    country: Arc<RwLock<String>>,
    details: Arc<Mutex<Kept>>,
    answers: Arc<Mutex<Recent>>,
    helper: Option<Arc<dyn StreamHelper>>,
    refused: Arc<Mutex<Option<Instant>>>,
}

/// Whether a link opens inside the app, and as what.
pub fn link_kind(url: &str) -> Option<ItemKind> {
    if urls::youtube_video_id(url).is_some() {
        return Some(ItemKind::Video);
    }
    if !is_youtube(url) {
        return None;
    }
    let path = re!(r"(?i)^https?://[^/]+(/[^?#]*)").captures(url).map(|c| c[1].to_string()).unwrap_or_default();
    if playlist_id(url).is_some() {
        Some(ItemKind::Playlist)
    } else if re!(r"^/(channel/UC[\w-]+|c/[^/]+|user/[^/]+|@[^/]+)").is_match(&path) {
        Some(ItemKind::Channel)
    } else {
        None
    }
}

pub fn is_youtube(url: &str) -> bool {
    urls::host(url).is_some_and(|h| urls::on_domain(&h, "youtube.com") || h == "youtu.be")
}

pub fn playlist_id(url: &str) -> Option<&str> {
    let id = re!(r"[?&]list=([A-Za-z0-9_-]{10,})").captures(url)?.get(1)?.as_str();
    // Mixes are made for one visitor and have no page.
    (!id.starts_with("RD") || id.starts_with("RDCLAK")).then_some(id)
}

#[derive(Clone)]
struct Player {
    answer: Value,
    user_agent: &'static str,
    /// Why its addresses can't be used for the whole video.
    refused: Option<Error>,
}

fn final_answer(e: &Error) -> bool {
    matches!(e, Error::Bad(w) if ["DRM", "removed or is private"].iter().any(|k| w.contains(k)))
}

/// Lists on a channel's own pages leave its name out.
fn belongs_to(l: &mut [MediaItem], name: &str, url: &str) {
    for i in l.iter_mut().filter(|i| i.uploader.is_empty() && i.kind != ItemKind::Channel) {
        i.uploader = name.into();
        i.uploader_url = Some(url.into());
    }
}

/// "endpoint|token", the opaque cursor of [`Page::next`].
fn cursor(endpoint: &str, token: Option<String>) -> Option<String> {
    token.map(|t| format!("{endpoint}|{t}"))
}

/// The newest first, by the video's id.
type Recent = Vec<(String, Instant, Arc<Answers>)>;
/// The answers about one video, so that looking at its page, its first streams and all of them asks only once.
#[derive(Default)]
struct Answers {
    page: tokio::sync::OnceCell<VideoDetails>,
    player: tokio::sync::OnceCell<Player>,
}

impl YouTube {
    pub fn new(http: Http) -> Self {
        Self {
            http,
            visitor: Arc::default(),
            country: Arc::new(RwLock::new("US".into())),
            details: Arc::default(),
            answers: Arc::default(),
            helper: None,
            refused: Arc::default(),
        }
    }

    pub fn with_helper(mut self, helper: Arc<dyn StreamHelper>) -> Self {
        self.helper = Some(helper);
        self
    }

    /// The two-letter country whose content is shown.
    pub fn set_country(&self, code: &str) {
        if re!(r"^[A-Za-z]{2}$").is_match(code) {
            *self.country.write().unwrap_or_else(|e| e.into_inner()) = code.to_uppercase();
        }
    }

    fn context(&self, client: (&str, &str)) -> Value {
        let gl = self.country.read().unwrap_or_else(|e| e.into_inner()).clone();
        json!({"client": {"clientName": client.0, "clientVersion": client.1, "hl": "en", "gl": gl}})
    }

    fn visitor(&self) -> Option<String> {
        self.visitor.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    async fn call(&self, endpoint: &str, client: (&str, &str), mut body: Value) -> Result<Value> {
        let host = if client == MUSIC { "https://music.youtube.com" } else { "https://www.youtube.com" };
        body["context"] = self.context(client);
        let mut h = headers(&[("Origin", host), ("Referer", host)]);
        if let Some(v) = self.visitor() {
            body["context"]["client"]["visitorData"] = v.clone().into();
            h.push(("X-Goog-Visitor-Id".into(), v));
        }
        let url = format!("{host}/youtubei/v1/{endpoint}?prettyPrint=false");
        let v = self.http.post_json(&url, &h, &body).await.map_err(|e| match e {
            // After many requests in a short time; it passes by itself.
            Error::Http(403 | 429) => Error::Bad("YouTube refuses this network for now".into()),
            e => e,
        })?;
        if let Some(id) = v.text("responseContext/visitorData") {
            self.visitor.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(id);
        }
        Ok(v)
    }

    /// The next page of any list made here.
    async fn more(&self, cur: &str) -> Result<Page<MediaItem>> {
        let (ep, token) = cur.split_once('|').ok_or(Error::Bad("Bad page".into()))?;
        let (client, endpoint) = match ep.strip_prefix("music-") {
            Some(e) => (MUSIC, e),
            None => (WEB, ep),
        };
        let v = self.call(endpoint, client, json!({"continuation": token})).await?;
        let (items, next) = parse::items(&v);
        // A page that brings nothing new ends the list, or it would be asked for forever.
        let next = if items.is_empty() { None } else { cursor(ep, next) };
        Ok(Page { items, next })
    }

    pub async fn suggestions(&self, query: &str) -> Result<Vec<String>> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let gl = self.country.read().unwrap_or_else(|e| e.into_inner()).clone();
        let mut u = qt_net::reqwest::Url::parse("https://suggestqueries.google.com/complete/search")
            .map_err(|e| Error::Bad(e.to_string()))?;
        u.query_pairs_mut()
            .append_pair("client", "firefox")
            .append_pair("ds", "yt")
            .append_pair("gl", &gl)
            .append_pair("q", query);
        let v = self.http.get_json(u.as_str(), &[]).await?;
        Ok(v.list("1").iter().filter_map(|s| s.as_str().map(Into::into)).collect())
    }

    pub async fn search(&self, query: &str, filter: SearchFilter, next: Option<&str>) -> Result<Page<MediaItem>> {
        let mut page = self.search_page(query, filter, next).await?;
        // The Shorts filter can leave a page empty: look a little further before showing "nothing found".
        for _ in 0..3 {
            let Some(n) = page.next.clone().filter(|_| page.items.len() < 8 && filter == SearchFilter::Shorts) else {
                break;
            };
            let more = self.search_page(query, filter, Some(&n)).await?;
            page.items.extend(more.items);
            page.next = more.next;
        }
        Ok(page)
    }

    async fn search_page(&self, query: &str, filter: SearchFilter, next: Option<&str>) -> Result<Page<MediaItem>> {
        let mut page = match next {
            Some(n) => self.more(n).await?,
            None => {
                let (client, params) = match filter {
                    SearchFilter::All => (WEB, None),
                    SearchFilter::Videos | SearchFilter::Shorts => (WEB, Some("EgIQAQ%3D%3D")),
                    SearchFilter::Channels => (WEB, Some("EgIQAg%3D%3D")),
                    SearchFilter::Playlists => (WEB, Some("EgIQAw%3D%3D")),
                    SearchFilter::Music => (MUSIC, Some("EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D")),
                    SearchFilter::MusicArtists => (MUSIC, Some("EgWKAQIgAWoKEAkQChAFEAMQBA%3D%3D")),
                };
                // There is no Shorts filter: the hashtag makes YouTube answer with Shorts, and only those are kept.
                let q = if filter == SearchFilter::Shorts { format!("{query} #shorts") } else { query.to_string() };
                let mut body = json!({"query": q});
                if let Some(p) = params {
                    body["params"] = p.into();
                }
                let v = self.call("search", client, body).await?;
                let (items, next) = parse::items(&v);
                Page { items, next: cursor(if client == MUSIC { "music-search" } else { "search" }, next) }
            }
        };
        if filter == SearchFilter::Shorts {
            page.items.retain(|i| i.is_short || (1..=180).contains(&i.duration_sec));
        }
        Ok(page)
    }

    /// Popular videos now: YouTube has no single trending page any more, so its topic pages are mixed.
    pub async fn trending(&self, next: Option<&str>) -> Result<Page<MediaItem>> {
        if let Some(n) = next {
            return self.more(n).await;
        }
        // Gaming and films have their own trending pages; music comes from this country's chart.
        let topics = [
            ("UCOpNcN46UbXVtpKMrmU4Abg", Some("Egh0cmVuZGluZw%3D%3D")),
            ("FEtrending", None),
            ("UClgRkhTL3_hImCAmdLfDE4g", None),
        ];
        let asked = futures_util::future::join_all(topics.map(|(id, params)| {
            let mut body = json!({"browseId": id});
            if let Some(p) = params {
                body["params"] = p.into();
            }
            self.call("browse", WEB, body)
        }));
        // "This week, most viewed": what is popular in this country.
        let week = ["news", "music video", "trailer", "highlights"]
            .map(|q| self.call("search", WEB, json!({"query": q, "params": "CAMSBAgDEAE%3D"})));
        let (a, b) = tokio::join!(asked, futures_util::future::join_all(week));
        let mut lists: Vec<std::vec::IntoIter<MediaItem>> = Vec::new();
        let mut failed = None;
        for r in a.into_iter().chain(b) {
            match r {
                Ok(v) => {
                    let l: Vec<MediaItem> =
                        parse::items(&v).0.into_iter().filter(|i| i.kind == ItemKind::Video && !i.is_short).collect();
                    lists.push(l.into_iter());
                }
                Err(e) => failed = Some(e),
            }
        }
        let mut out: Vec<MediaItem> = Vec::new();
        while out.len() < 200 {
            let before = out.len();
            out.extend(lists.iter_mut().filter_map(Iterator::next));
            if out.len() == before {
                break;
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|i| seen.insert(i.url.clone()));
        match failed {
            Some(e) if out.is_empty() => Err(e),
            _ => Ok(Page { items: out, next: None }),
        }
    }

    /// YouTube Music's front page for this country.
    pub async fn music_home(&self) -> Result<Vec<MediaSection>> {
        let v = self.call("browse", MUSIC, json!({"browseId": "FEmusic_home"})).await?;
        Ok(parse::shelves(&v))
    }

    /// What the page itself says, without streams: enough to show it while the streams are looked up.
    pub async fn page(&self, url: &str) -> Result<VideoDetails> {
        let id = urls::youtube_video_id(url).ok_or(Error::Bad("Not a YouTube video".into()))?;
        if let Some(d) = self.kept(id) {
            return Ok((*d).clone());
        }
        let a = self.answers(id);
        let look = async || Ok::<_, Error>(read_page(&self.call("next", WEB, json!({"videoId": id})).await?, id));
        a.page.get_or_try_init(look).await.cloned()
    }

    fn answers(&self, id: &str) -> Arc<Answers> {
        let mut l = self.answers.lock().unwrap_or_else(|e| e.into_inner());
        l.retain(|a| a.1.elapsed() < Duration::from_secs(120));
        if let Some(a) = l.iter().find(|a| a.0 == id) {
            return a.2.clone();
        }
        l.truncate(9);
        l.insert(0, (id.into(), Instant::now(), Arc::default()));
        l[0].2.clone()
    }

    /// Everything the video page shows. A failed stream lookup is reported in `stream_error`, not as an error.
    pub async fn details(&self, url: &str) -> Result<Arc<VideoDetails>> {
        let id = urls::youtube_video_id(url).ok_or(Error::Bad("Not a YouTube video".into()))?.to_string();
        if let Some(d) = self.kept(&id) {
            return Ok(d);
        }
        let (page, streams) = tokio::join!(self.page(url), self.streams(&id));
        let mut d = match (page, &streams) {
            (Ok(d), _) => d,
            (Err(_), Ok(_)) => VideoDetails::default(),
            (Err(e), Err(_)) => return Err(e),
        };
        match streams {
            Ok((p, ua)) => add_streams(&mut d, &p, &id, &ua),
            Err(e) => d.stream_error = Some(e.to_string()),
        }
        if d.item.title.is_empty() {
            return Err(Error::Bad(d.stream_error.unwrap_or("Video unavailable".into())));
        }
        if d.chapters.len() < 2 {
            d.chapters = chapters_from_text(&d.description, d.item.duration_sec * 1000);
        }
        d.item.url = urls::watch_url(&id);
        let d = Arc::new(d);
        // A failed lookup is tried again next time.
        if d.stream_error.is_none() {
            let mut kept = self.details.lock().unwrap_or_else(|e| e.into_inner());
            kept.retain(|k| k.0 != id);
            kept.insert(0, (id, Instant::now(), d.clone()));
            kept.truncate(DETAILS_KEPT);
        }
        Ok(d)
    }

    /// The streams YouTube hands out itself, within about a second. For many videos only their first minute works; that is
    /// enough to start playing while [`Self::details`] finds complete ones.
    pub async fn quick(&self, url: &str) -> Option<VideoDetails> {
        let id = urls::youtube_video_id(url)?;
        if let Some(d) = self.kept(id) {
            return Some((*d).clone());
        }
        let p = self.player(id).await.ok()?;
        let mut d = VideoDetails::default();
        add_streams(&mut d, &p.answer, id, p.user_agent);
        d.item.url = urls::watch_url(id);
        (!d.options.is_empty()).then_some(d)
    }

    /// The app's own lookup, else the helper's. Once the own one was refused, both start together for an hour. The own
    /// answer always counts: it has the captions, and says at once when a video is private, live or protected.
    async fn streams(&self, id: &str) -> Result<(Value, String)> {
        let url = urls::watch_url(id);
        let own = self.player(id);
        let Some(helper) = &self.helper else {
            let p = own.await?;
            return p.refused.map_or(Ok((p.answer, p.user_agent.into())), Err);
        };
        let help = helper.streams(&url);
        tokio::pin!(own, help);
        let refused = self.refused.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < REFUSED_FOR);
        let (own, helped) = if refused {
            tokio::select! {
                p = &mut own => (p, None),
                h = &mut help => (own.await, Some(h)),
            }
        } else {
            (own.await, None)
        };
        let captions = match own {
            Ok(Player { answer, user_agent, refused: None }) => return Ok((answer, user_agent.into())),
            Ok(p) => {
                *self.refused.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
                p.answer.at("captions").clone()
            }
            // These answers are about the video, and no other way changes them.
            Err(e) if final_answer(&e) => return Err(e),
            Err(e) => {
                // YouTube's own reason says more than the helper's.
                let helped = match helped {
                    Some(h) => h,
                    None => help.await,
                };
                return helped.map_err(|_| e);
            }
        };
        let helped = match helped {
            Some(h) => h,
            None => help.await,
        };
        // Its look-up fails now and then for no lasting reason: once more after a moment.
        let helped = match helped {
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                helper.streams(&url).await
            }
            h => h,
        };
        let (mut v, ua) = helped.map_err(Error::Bad)?;
        if !captions.is_null() {
            v["captions"] = captions;
        }
        Ok((v, ua))
    }

    fn kept(&self, id: &str) -> Option<Arc<VideoDetails>> {
        let kept = self.details.lock().unwrap_or_else(|e| e.into_inner());
        kept.iter().find(|k| k.0 == id && k.1.elapsed() < DETAILS_AGE).map(|k| k.2.clone())
    }

    /// Forgets a video's streams, so the next look gets fresh addresses.
    pub fn forget(&self, url: &str) {
        if let Some(id) = urls::youtube_video_id(url) {
            self.details.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k.0 != id);
            self.answers.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k.0 != id);
        }
    }

    pub fn forget_all(&self) {
        self.details.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.answers.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The first stream client whose addresses give data; else the last one that answered, marked as refused.
    async fn player(&self, id: &str) -> Result<Player> {
        self.answers(id).player.get_or_try_init(|| self.ask_player(id)).await.cloned()
    }

    async fn ask_player(&self, id: &str) -> Result<Player> {
        // YouTube asks unknown visitors to sign in: any page gives the visitor id.
        if self.visitor().is_none() {
            let _ = self.call("browse", WEB, json!({"browseId": "FEwhat_to_watch"})).await;
        }
        let mut why = Error::Bad("Video unavailable".into());
        let mut last = None;
        for c in &STREAM_CLIENTS {
            let v = match self.player_with(c, id).await {
                Ok(v) => v,
                Err(e) => {
                    why = e;
                    continue;
                }
            };
            let status = v.text("playabilityStatus/status").unwrap_or_default();
            if status != "OK" && status != "LIVE_STREAM_OFFLINE" {
                why = Error::Bad(reason(&v));
                continue;
            }
            let ok = |answer| Ok(Player { answer, user_agent: c.user_agent, refused: None });
            if v.flag("videoDetails/isLive") || status == "LIVE_STREAM_OFFLINE" {
                return ok(v);
            }
            if !v.list("streamingData/licenseInfos").is_empty() {
                return Err(Error::Bad("Protected video (DRM)".into()));
            }
            // The ready-made 360p file is refused to these clients; the separate streams aren't.
            let mut v = v;
            if !v.list("streamingData/adaptiveFormats").is_empty() {
                v["streamingData"]["formats"] = json!([]);
            }
            match self.gives_data(&v, c.user_agent).await {
                Ok(()) => return ok(v),
                Err(e) => {
                    log::info!("{} streams refused: {e}", c.name);
                    last = Some(Player { answer: v, user_agent: c.user_agent, refused: Some(e) });
                    // The others are refused the same way: the helper is the quicker answer.
                    if self.helper.is_some() {
                        break;
                    }
                }
            }
        }
        last.ok_or(why)
    }

    async fn player_with(&self, c: &StreamClient, id: &str) -> Result<Value> {
        let mut ctx = self.context((c.name, c.version));
        for (k, v) in c.extra {
            ctx["client"][k] =
                if *k == "androidSdkVersion" { v.parse::<i64>().unwrap_or(0).into() } else { (*v).into() };
        }
        let mut h = headers(&[
            ("User-Agent", c.user_agent),
            ("X-YouTube-Client-Name", c.number),
            ("X-YouTube-Client-Version", c.version),
        ]);
        if let Some(v) = self.visitor() {
            ctx["client"]["visitorData"] = v.clone().into();
            h.push(("X-Goog-Visitor-Id".into(), v));
        }
        let body = json!({"context": ctx, "videoId": id, "contentCheckOk": true, "racyCheckOk": true});
        self.http.post_json("https://www.youtube.com/youtubei/v1/player?prettyPrint=false", &h, &body).await
    }

    /// Asks for bytes from the middle of the smallest stream: refused streams often answer only at their start.
    async fn gives_data(&self, player: &Value, ua: &str) -> Result<()> {
        let list = player.list("streamingData/adaptiveFormats");
        let Some(f) =
            list.iter().filter(|f| f.text("url").is_some()).min_by_key(|f| f.int("contentLength").unwrap_or(i64::MAX))
        else {
            return if player.list("streamingData/formats").iter().any(|f| f.text("url").is_some()) {
                Ok(())
            } else {
                Err(Error::Bad("No playable formats".into()))
            };
        };
        let len = f.int("contentLength").unwrap_or(0);
        let from = (len * 3 / 4).max(0);
        let range = format!("bytes={from}-{}", from + 1);
        let r = self
            .http
            .send(&f.text("url").unwrap_or_default(), &headers(&[("User-Agent", ua), ("Range", &range)]))
            .await?;
        if r.status().is_success() { Ok(()) } else { Err(Error::Http(r.status().as_u16())) }
    }

    /// Comments, or a comment's replies: `next` is the cursor from the video page, a comment or the page before.
    pub async fn comments(&self, next: &str) -> Result<Page<Comment>> {
        let token = next.strip_prefix("next|").unwrap_or(next);
        let v = self.call("next", WEB, json!({"continuation": token})).await?;
        let (items, next) = parse::comments(&v);
        Ok(Page { next: if items.is_empty() { None } else { next }, items })
    }

    async fn channel_id(&self, url: &str) -> Result<String> {
        if let Some(c) = re!(r"/channel/(UC[\w-]{10,})").captures(url) {
            return Ok(c[1].to_string());
        }
        let v = self.call("navigation/resolve_url", WEB, json!({"url": url})).await?;
        v.text("endpoint/browseEndpoint/browseId").ok_or(Error::Bad("Channel not found".into()))
    }

    /// The channel's head, its home shelves, its newest videos and its tabs.
    pub async fn channel(&self, url: &str) -> Result<(ChannelDetails, Vec<MediaSection>)> {
        let id = self.channel_id(url).await?;
        let home = json!({"browseId": id});
        let videos = json!({"browseId": id, "params": tab_params(ChannelTab::Videos)});
        let (home, videos) = tokio::join!(self.call("browse", WEB, home), self.call("browse", WEB, videos));
        let home = home?;
        let mut d = read_channel(&home, &id);
        if d.item.title.is_empty() {
            return Err(Error::Bad(text_of_alert(&home).unwrap_or("Channel not found".into())));
        }
        if let Ok(v) = videos
            && d.tabs.contains(&ChannelTab::Videos)
        {
            let (items, next) = parse::items(&v);
            d.videos = Page { items, next: cursor("browse", next) };
        }
        let mut shelves = parse::shelves(&home);
        belongs_to(&mut d.videos.items, &d.item.title, &d.item.url);
        shelves.iter_mut().for_each(|s| belongs_to(&mut s.items, &d.item.title, &d.item.url));
        Ok((d, shelves))
    }

    pub async fn channel_tab(&self, url: &str, tab: ChannelTab, next: Option<&str>) -> Result<Page<MediaItem>> {
        if let Some(n) = next {
            return self.more(n).await;
        }
        let id = self.channel_id(url).await?;
        let v = self.call("browse", WEB, json!({"browseId": id, "params": tab_params(tab)})).await?;
        // YouTube answers with the home tab when a channel lacks the one asked for.
        let selected = parse::tabs(&v).into_iter().find(|t| t.1).map(|t| t.0);
        if selected.as_deref().is_some_and(|s| s != tab.label()) {
            return Ok(Page::default());
        }
        let (mut items, next) = parse::items(&v);
        let name = v.text("metadata/channelMetadataRenderer/title").unwrap_or_default();
        belongs_to(&mut items, &name, &format!("https://www.youtube.com/channel/{id}"));
        Ok(Page { items, next: cursor("browse", next) })
    }

    pub async fn playlist(&self, url: &str, next: Option<&str>) -> Result<PlaylistDetails> {
        if let Some(n) = next {
            return Ok(PlaylistDetails {
                item: MediaItem { url: url.into(), kind: ItemKind::Playlist, ..Default::default() },
                videos: self.more(n).await?,
            });
        }
        let id = playlist_id(url).ok_or(Error::Bad("This playlist can't be opened".into()))?;
        let v = self.call("browse", WEB, json!({"browseId": format!("VL{id}")})).await?;
        let (items, next) = parse::items(&v);
        let head = v.at("header/pageHeaderRenderer/content/pageHeaderViewModel");
        let title = v
            .text("metadata/playlistMetadataRenderer/title")
            .or_else(|| v.text("header/pageHeaderRenderer/pageTitle"))
            .unwrap_or_default();
        if title.is_empty() && items.is_empty() {
            return Err(Error::Bad(text_of_alert(&v).unwrap_or("This playlist is private or was removed".into())));
        }
        let mut count = -1;
        let mut uploader = String::new();
        for p in
            head.list("metadata/contentMetadataViewModel/metadataRows").iter().flat_map(|r| r.list("metadataParts"))
        {
            let t = parse::text(p.at("text"));
            if t.contains("video") || t.contains("track") || t.contains("song") {
                count = parse::number(&t);
            }
            if let Some(o) = p.text("avatarStack/avatarStackViewModel/text/content") {
                uploader = o.strip_prefix("by ").unwrap_or(&o).to_string();
            }
        }
        let item = MediaItem {
            url: format!("https://www.youtube.com/playlist?list={id}"),
            title,
            thumbnail: items.first().and_then(|i| i.thumbnail.clone()),
            kind: ItemKind::Playlist,
            uploader,
            stream_count: count,
            description: v.text("metadata/playlistMetadataRenderer/description"),
            ..Default::default()
        };
        Ok(PlaylistDetails { item, videos: Page { items, next: cursor("browse", next) } })
    }
}

/// Fixed for every channel, so a tab opens with one request.
fn tab_params(t: ChannelTab) -> &'static str {
    match t {
        ChannelTab::Videos => "EgZ2aWRlb3PyBgQKAjoA",
        ChannelTab::Shorts => "EgZzaG9ydHPyBgUKA5oBAA%3D%3D",
        ChannelTab::Live => "EgdzdHJlYW1z8gYECgJ6AA%3D%3D",
        ChannelTab::Playlists => "EglwbGF5bGlzdHPyBgQKAkIA",
        ChannelTab::Releases => "EghyZWxlYXNlc_IGBQoDsgEA",
    }
}

fn text_of_alert(v: &Value) -> Option<String> {
    v.list("alerts").iter().map(|a| parse::text(a.at("alertRenderer/text"))).find(|t| !t.is_empty())
}

/// Why a video can't be played, in the words the friendly texts know.
fn reason(v: &Value) -> String {
    let r = v.text("playabilityStatus/reason").unwrap_or_default();
    let sub = parse::text(v.at("playabilityStatus/errorScreen/playerErrorMessageRenderer/subreason"));
    let l = format!("{r} {sub}").to_lowercase();
    if l.contains("sign in") || l.contains("age") && l.contains("confirm") {
        "Needs sign-in on this site".into()
    } else if l.contains("private") || l.contains("removed") || l.contains("terminated") {
        "This video was removed or is private".into()
    } else if l.contains("country") {
        "Not available in your country".into()
    } else if r.is_empty() {
        "Video unavailable".into()
    } else {
        r
    }
}

fn read_channel(v: &Value, id: &str) -> ChannelDetails {
    let head = v.at("header/pageHeaderRenderer/content/pageHeaderViewModel");
    let meta = v.at("metadata/channelMetadataRenderer");
    let parts: Vec<String> = head
        .list("metadata/contentMetadataViewModel/metadataRows")
        .iter()
        .flat_map(|r| r.list("metadataParts"))
        .map(|p| parse::text(p.at("text")))
        .collect();
    let of = |w: &str| parts.iter().find(|p| p.contains(w)).map(|p| parse::number(p)).unwrap_or(-1);
    let name = meta.text("title").or_else(|| v.text("header/pageHeaderRenderer/pageTitle")).unwrap_or_default();
    let tabs =
        parse::tabs(v).into_iter().filter_map(|(t, _)| ChannelTab::ALL.into_iter().find(|c| c.label() == t)).collect();
    ChannelDetails {
        item: MediaItem {
            url: format!("https://www.youtube.com/channel/{id}"),
            uploader: name.clone(),
            title: name,
            thumbnail: parse::picture(meta.at("avatar"))
                .or_else(|| parse::picture(head.at("image/decoratedAvatarViewModel/avatar/avatarViewModel/image"))),
            kind: ItemKind::Channel,
            subscriber_count: of("subscriber"),
            stream_count: of("video"),
            ..Default::default()
        },
        banner: parse::picture(head.at("banner/imageBannerViewModel/image")),
        description: meta.text("description"),
        videos: Page::default(),
        tabs,
    }
}

/// The video page: title, counts, channel, description, chapters, related videos, comments.
fn read_page(v: &Value, id: &str) -> VideoDetails {
    let results = v.list("contents/twoColumnWatchNextResults/results/results/contents");
    let part = |k: &str| results.iter().map(|r| r.at(k)).find(|r| !r.is_null()).unwrap_or(&Value::Null);
    let first = part("videoPrimaryInfoRenderer");
    let second = part("videoSecondaryInfoRenderer");
    let owner = second.at("owner/videoOwnerRenderer");
    let (channel, channel_id, avatar, followers) = match parse::find_first(owner.at("navigationEndpoint"), "listItems")
    {
        // Several channels made it together: the first is the one that published it.
        Some(l) => {
            let one = l.at("0/listItemViewModel");
            (
                one.text("title/content").unwrap_or_default(),
                parse::find_first(one, "browseId").and_then(|b| b.text("")),
                parse::find_first(one, "sources").and_then(|s| s.text("0/url")),
                one.text("subtitle/content").unwrap_or_default().rsplit('•').next().map(parse::number).unwrap_or(-1),
            )
        }
        None => (
            parse::text(owner.at("title")),
            owner.text("navigationEndpoint/browseEndpoint/browseId"),
            parse::picture(owner.at("thumbnail")),
            parse::number(&parse::text(owner.at("subscriberCountText"))),
        ),
    };
    let views = first.at("viewCount/videoViewCountRenderer");
    // Some pages give the number only in the button's description: "like this video along with 1,234 other people".
    let likes = parse::find_first(first, "likeCountIfIndifferentNumber").and_then(|n| n.int("")).or_else(|| {
        let t = first.at("videoActions").to_string();
        re!(r"along with ([\d,]+) other").captures(&t)?[1].replace(',', "").parse().ok()
    });
    let date = parse::text(first.at("dateText"));
    let relative = parse::text(first.at("relativeDateText"));
    let related = parse::items(v.at("contents/twoColumnWatchNextResults/secondaryResults")).0;
    let comments = results
        .iter()
        .map(|r| r.at("itemSectionRenderer"))
        .find(|r| r.text("sectionIdentifier").as_deref() == Some("comment-item-section"))
        .and_then(|r| parse::find_first(r, "continuationCommand")?.text("token"));
    let mut chapters: Vec<Chapter> = Vec::new();
    parse::walk(v.at("playerOverlays"), &mut |k, c| {
        if k == "chapterRenderer" {
            chapters.push(Chapter {
                title: parse::text(c.at("title")),
                start_ms: c.int("timeRangeStartMillis").unwrap_or(0),
            });
        }
        true
    });
    chapters.sort_by_key(|c| c.start_ms);
    chapters.dedup_by_key(|c| c.start_ms);
    VideoDetails {
        item: MediaItem {
            url: urls::watch_url(id),
            title: parse::text(first.at("title")),
            thumbnail: Some(parse::video_picture(id)),
            uploader: channel,
            uploader_url: channel_id.map(|b| format!("https://www.youtube.com/channel/{b}")),
            uploader_avatar: avatar,
            view_count: views
                .int("originalViewCount")
                .filter(|n| *n > 0)
                .unwrap_or_else(|| parse::number(&parse::text(views.at("viewCount")))),
            is_live: views.flag("isLive"),
            upload_date: (!relative.is_empty()).then(|| relative.clone()),
            ..Default::default()
        },
        description: parse::text(second.at("attributedDescription")),
        like_count: likes.unwrap_or(-1),
        subscriber_count: followers,
        upload_date: (!date.is_empty()).then_some(date).or((!relative.is_empty()).then_some(relative)),
        related,
        comments,
        chapters,
        ..Default::default()
    }
}

fn add_streams(d: &mut VideoDetails, p: &Value, id: &str, ua: &str) {
    let v = p.at("videoDetails");
    let i = &mut d.item;
    // The player answers with the same facts: they fill in when the page itself couldn't be read.
    if i.title.is_empty() {
        i.title = v.text("title").unwrap_or_default();
        i.uploader = v.text("author").unwrap_or_default();
        i.uploader_url = v.text("channelId").map(|c| format!("https://www.youtube.com/channel/{c}"));
        i.view_count = v.int("viewCount").unwrap_or(-1);
        i.thumbnail = Some(parse::video_picture(id));
        d.like_count = -1;
        d.subscriber_count = -1;
    }
    if d.description.is_empty() {
        d.description = v.text("shortDescription").unwrap_or_default();
    }
    i.duration_sec = v.int("lengthSeconds").filter(|s| *s > 0).unwrap_or(-1);
    i.is_live = v.flag("isLive") || i.is_live;
    let s = streams::read(p);
    d.hls_url = s.hls;
    d.audio_playback_url = s.audio_url;
    d.options = if i.is_live { Vec::new() } else { s.options };
    d.subtitles = s.subtitles;
    d.audio_languages = s.languages;
    d.headers = headers(&[("User-Agent", ua)]);
    debug_assert!(header_of(&d.headers, "user-agent").is_some());
    if d.options.is_empty() && d.hls_url.is_none() {
        d.stream_error = Some(if i.is_live { "Live stream not available yet" } else { "No playable formats" }.into());
    }
}

/// Chapters written as "0:00 Intro" lines in a description: at least three, from 0:00, in order.
pub fn chapters_from_text(description: &str, duration_ms: i64) -> Vec<Chapter> {
    let text = qt_net::html::plain(description);
    let found: Vec<Chapter> = text
        .lines()
        .filter_map(|l| {
            let c = re!(r"^\s*[\[(]?((?:\d{1,2}:)?\d{1,2}:\d{2})[\])]?\s*[-–—:|.]?\s*(\S.*)$").captures(l)?;
            Some(Chapter { title: c[2].trim().to_string(), start_ms: parse::clock(&c[1]) * 1000 })
        })
        .collect();
    let good = found.len() >= 3
        && found[0].start_ms == 0
        && found.windows(2).all(|w| w[1].start_ms > w[0].start_ms)
        && (duration_ms <= 0 || found.last().is_some_and(|c| c.start_ms < duration_ms));
    if good { found } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_open_as_what_they_are() {
        for (u, k) in [
            ("https://youtu.be/jNQXAC9IVRw?si=a", Some(ItemKind::Video)),
            ("https://www.youtube.com/watch?v=jNQXAC9IVRw&list=PL1234567890", Some(ItemKind::Video)),
            ("https://www.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI", Some(ItemKind::Playlist)),
            ("https://music.youtube.com/playlist?list=OLAK5uy_abcdefghijk", Some(ItemKind::Playlist)),
            ("https://www.youtube.com/@MrBeast/videos", Some(ItemKind::Channel)),
            ("https://m.youtube.com/channel/UCX6OQ3DkcsbYNE6H8uQQuVA", Some(ItemKind::Channel)),
            ("https://www.youtube.com/", None),
            ("https://example.com/@MrBeast", None),
        ] {
            assert_eq!(link_kind(u), k, "{u}");
        }
        assert_eq!(playlist_id("https://www.youtube.com/watch?v=a&list=RDabcdefghijkl"), None);
    }

    #[test]
    fn description_times_become_chapters() {
        let d = "Thanks for watching!<br>0:00 Intro<br>1:15 - Unboxing<br>(12:30) Camera test<br>1:02:03 Verdict<br>Follow me";
        let got: Vec<_> = chapters_from_text(d, 4_000_000).into_iter().map(|c| (c.title, c.start_ms)).collect();
        assert_eq!(
            got,
            [
                ("Intro".into(), 0),
                ("Unboxing".into(), 75_000),
                ("Camera test".into(), 750_000),
                ("Verdict".to_string(), 3_723_000)
            ]
        );
        for bad in ["1:00 a\n2:00 b\n3:00 c", "0:00 a\n2:00 b", "0:00 a\n3:00 b\n2:00 c"] {
            assert!(chapters_from_text(bad, 0).is_empty());
        }
    }
}
