//! A link's download choices, from any site.
use crate::media::{Candidate, is_playlist_url};
use crate::ytdlp::{Sessions, YtDlp};
use crate::{facebook, finder, instagram, resolver, sites::*};
use qt_common::urls;
use qt_model::*;
use qt_net::{Headers, Http, header_of, headers};
use qt_youtube::YouTube;
use std::sync::Arc;

/// What the download window shows for a link. `error` is one sentence for the user.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub title: String,
    pub thumbnail: Option<String>,
    pub page_url: String,
    pub duration_sec: i64,
    pub options: Vec<DownloadOption>,
    pub headers: Headers,
    pub is_live: bool,
    /// Removed or private: trying again won't help.
    pub gone: bool,
    /// The options are a post's items (tick the ones wanted), not qualities of one video.
    pub items: bool,
    pub cuttable: bool,
    pub audio_languages: Vec<AudioLanguage>,
    pub subtitles: Vec<SubtitleTrack>,
    pub error: Option<String>,
    /// What was tried, for "Technical details". Hosts only, never addresses.
    pub report: Vec<String>,
}

/// A page as the user sees it in the app's browser, with the media it loaded.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub page: String,
    pub html: Option<String>,
    pub title: String,
    pub thumbnail: Option<String>,
    pub seconds: Option<f64>,
    /// The page's code is about other posts too, so it isn't read.
    pub feed: bool,
    /// Addresses, each with its own `Cookie` header.
    pub media: Vec<(String, Option<String>)>,
    pub user_agent: Option<String>,
}

#[derive(Clone)]
pub struct LinkResolver {
    pub http: Http,
    pub youtube: YouTube,
    pub ytdlp: YtDlp,
}

impl LinkResolver {
    pub fn new(http: Http) -> Self {
        let ytdlp = YtDlp::new(http.clone());
        Self { youtube: YouTube::new(http.clone()).with_helper(Arc::new(ytdlp.clone())), ytdlp, http }
    }

    /// Asks this for the user's sign-ins: for every look-up, profile and download from now on.
    pub fn with_sessions(mut self, sessions: Sessions) -> Self {
        self.ytdlp = self.ytdlp.with_sessions(Some(sessions));
        self.youtube = self.youtube.with_helper(Arc::new(self.ytdlp.clone()));
        self
    }

    /// Never fails: a link that can't be read comes back with `error` set. `session` holds the user's own cookies for
    /// that site, when they signed in with the app's browser.
    pub async fn resolve(&self, url: &str, session: &[(String, String)]) -> Found {
        if !urls::is_web_link(url) {
            return failed(url, "This isn't a web link");
        }
        match qt_youtube::link_kind(url) {
            Some(ItemKind::Video) => self.youtube_video(url).await,
            Some(_) => failed(url, "This is a channel or a playlist. Open it to choose its videos."),
            None => match self.ytdlp.session(url).filter(|_| header_of(session, "Cookie").is_none()) {
                Some(c) => self.web(url, &[session, &[("Cookie".into(), c)]].concat()).await,
                None => self.web(url, session).await,
            },
        }
    }

    /// What the user chose in the app's browser.
    pub async fn shown(&self, s: &Shown) -> Found {
        let mut report = Vec::new();
        let titled = |mut f: Found| {
            if f.title.is_empty() || f.options.len() == 1 && !s.title.is_empty() && !f.items {
                f.title = s.title.clone();
            }
            f.thumbnail = f.thumbnail.or_else(|| s.thumbnail.clone());
            if f.duration_sec <= 0 {
                f.duration_sec = s.seconds.map_or(-1, |x| x as i64);
            }
            f
        };
        let named = urls::names_one_media(&s.page) || qt_youtube::link_kind(&s.page).is_some();
        let mut first = None;
        if named && !s.feed {
            let f = self.resolve(&s.page, &[]).await;
            if !f.options.is_empty() || f.gone || f.is_live {
                return f;
            }
            first = Some(f);
        }
        let mut base = headers(&[("Referer", &s.page)]);
        base.extend(s.user_agent.clone().map(|u| ("User-Agent".into(), u)));
        if !s.feed
            && let Some(html) = &s.html
        {
            let p = finder::parse(html, &s.page);
            if !p.candidates.is_empty() {
                let r = resolver::resolve(&self.http, &p.candidates, &base, p.duration_sec.or(s.seconds)).await;
                report.extend(r.report);
                if !r.options.is_empty() {
                    let x = ExtractedPage {
                        title: p.title,
                        thumbnail: p.thumbnail,
                        duration_sec: p.duration_sec.or(s.seconds),
                        options: r.options,
                        headers: base,
                    };
                    return titled(from_page(x, &s.page, report));
                }
            } else if !p.photos.is_empty() && s.media.is_empty() {
                return titled(Found {
                    title: p.title,
                    page_url: s.page.clone(),
                    duration_sec: -1,
                    options: photo_options(&p.photos, p.music.as_deref()),
                    headers: base,
                    items: true,
                    ..Default::default()
                });
            }
        }
        for (url, cookie) in s.media.iter().take(12) {
            let c = Candidate { url: url.clone(), hls: is_playlist_url(url), ..Default::default() };
            let with = [&base[..], &cookie.iter().map(|c| ("Cookie".into(), c.clone())).collect::<Vec<_>>()].concat();
            let r = resolver::resolve(&self.http, &[c], &with, s.seconds).await;
            report.extend(r.report);
            if r.options.is_empty() {
                continue;
            }
            // The cookie is for this address: parts that lie elsewhere never get it.
            let here = urls::host(url);
            let all = r.options.iter().flat_map(|o| std::iter::once(&o.url).chain(&o.audio_url));
            let alone = all.into_iter().all(|u| urls::host(u) == here);
            let x = ExtractedPage {
                title: s.title.clone(),
                thumbnail: s.thumbnail.clone(),
                duration_sec: s.seconds,
                options: r.options,
                headers: if alone { with } else { base },
            };
            return titled(from_page(x, &s.page, report));
        }
        match first {
            Some(f) => f,
            None if s.feed => Found { report, ..failed(&s.page, "No video found on this page") },
            None => self.resolve(&s.page, &[]).await,
        }
    }

    async fn youtube_video(&self, url: &str) -> Found {
        let mut report = Vec::new();
        let (mut why, mut head) = (String::new(), None);
        match self.youtube.details(url).await {
            Ok(d) => {
                let base = Found {
                    title: d.item.title.clone(),
                    thumbnail: d.item.thumbnail.clone(),
                    page_url: d.item.url.clone(),
                    duration_sec: d.item.duration_sec,
                    is_live: d.item.is_live,
                    audio_languages: d.audio_languages.clone(),
                    subtitles: d.subtitles.clone(),
                    headers: d.headers.clone(),
                    ..Default::default()
                };
                if d.item.is_live {
                    return Found { error: Some("Live streams can't be downloaded until they end.".into()), ..base };
                }
                if !d.options.is_empty() {
                    report.push(format!("youtube → {} formats", d.options.len()));
                    return Found { options: d.options.clone(), cuttable: d.item.duration_sec > 1, report, ..base };
                }
                why = d.stream_error.clone().unwrap_or_default();
                head = Some(base);
            }
            Err(e) => why.push_str(&e.to_string()),
        }
        report.push(format!("youtube → {why}"));
        let gone = why.contains("removed") || why.contains("private");
        Found { error: Some(why), gone, report, page_url: url.into(), ..head.unwrap_or_default() }
    }

    async fn web(&self, url: &str, session: &[(String, String)]) -> Found {
        let mut report = Vec::new();
        let mut native = |name: &str, x: Option<ExtractedPage>| {
            report.push(format!(
                "{name} → {}",
                x.as_ref().map_or("no result".into(), |x| format!("{} formats", x.options.len()))
            ));
            x
        };
        // Sites with a reader of their own: the generic page reader would find only a preview or one quality.
        let own = if facebook::is_facebook(url) {
            native("facebook", facebook::extract(&self.http, url, session).await)
        } else if bilibili::is_bilibili(url) {
            native("bilibili", bilibili::extract(&self.http, url, session).await)
        } else if dailymotion::video_id(url).is_some() {
            native("dailymotion", dailymotion::extract(&self.http, url).await)
        } else if vimeo::video_id(url).is_some() {
            native("vimeo", vimeo::extract(&self.http, url).await)
        } else {
            None
        };
        if let Some(x) = own {
            if x.options.is_empty() {
                let f = from_page(x, url, report);
                return Found {
                    error: Some("Protected video (DRM). It can't be downloaded.".into()),
                    cuttable: false,
                    ..f
                };
            }
            return from_page(x, url, report);
        }
        if instagram::shortcode(url).is_some() {
            let post = instagram::load(&self.http, url, session).await;
            report.push(format!(
                "instagram → {}",
                post.as_ref().map_or("no result".into(), |p| format!("{} items", p.items.len()))
            ));
            if let Some(p) = post {
                return from_post(p, url, report);
            }
        }

        // yt-dlp knows these sites; their pages hold only a preview or a player that needs scripts.
        let skip_page = matches!(urls::platform_of(url), urls::Platform::SoundCloud | urls::Platform::Instagram);
        let page = if skip_page { None } else { finder::find(&self.http, url, header_of(session, "Cookie")).await };
        if let Some(p) = &page {
            if p.gone {
                return Found {
                    title: p.title.clone(),
                    gone: true,
                    report,
                    ..failed(url, "This video was removed or is private. It can't be downloaded.")
                };
            }
            if !p.photos.is_empty() {
                return Found {
                    title: p.title.clone(),
                    thumbnail: p.thumbnail.clone().or_else(|| p.photos.first().cloned()),
                    page_url: url.into(),
                    duration_sec: -1,
                    options: photo_options(&p.photos, p.music.as_deref()),
                    headers: p.headers.clone(),
                    items: true,
                    report,
                    ..Default::default()
                };
            }
        }
        match &page {
            Some(p) if !p.candidates.is_empty() => {
                let r = resolver::resolve(&self.http, &p.candidates, &p.headers, p.duration_sec).await;
                report.extend(r.report);
                if !r.options.is_empty() {
                    let x = ExtractedPage {
                        title: p.title.clone(),
                        thumbnail: p.thumbnail.clone(),
                        duration_sec: p.duration_sec,
                        options: r.options,
                        headers: p.headers.clone(),
                    };
                    return from_page(x, url, report);
                }
            }
            _ if skip_page => {}
            p => report.push(format!("page → {}", if p.is_some() { "no video data" } else { "couldn't load" })),
        }
        let why = match self.ytdlp.extract_all(url, session).await {
            // A post with several videos; elsewhere a page's further entries are other people's.
            Ok(l) if l.len() > 1 && instagram::shortcode(url).is_some() => {
                report.push(format!("yt-dlp → {} videos", l.len()));
                return from_videos(&l, url, report);
            }
            Ok(mut l) => {
                let x = l.swap_remove(0);
                report.push(format!("yt-dlp → {} formats", x.options.len()));
                return from_page(x, url, report);
            }
            Err(why) => why,
        };
        report.push(format!("yt-dlp → {why}"));
        let (title, thumbnail) = page.map(|p| (p.title, p.thumbnail)).unwrap_or_default();
        let gone = why.contains("removed");
        let told =
            ["DRM", "country", "removed", "sign-in", "429", "too long", "reached"].iter().any(|k| why.contains(k));
        let error = if told {
            why
        } else {
            "No video found. Open the page in the QuickTube browser and play the video.".into()
        };
        Found { title, thumbnail, report, gone, ..failed(url, &error) }
    }
}

fn failed(url: &str, why: &str) -> Found {
    Found { page_url: url.into(), duration_sec: -1, error: Some(why.into()), ..Default::default() }
}

fn from_page(x: ExtractedPage, url: &str, report: Vec<String>) -> Found {
    let seconds = x.duration_sec.map_or(-1, |d| d as i64);
    Found {
        title: x.title,
        thumbnail: x.thumbnail,
        page_url: url.into(),
        duration_sec: seconds,
        cuttable: seconds > 1,
        options: x.options,
        headers: x.headers,
        report,
        ..Default::default()
    }
}

/// The videos of one post, each in its best quality that plays everywhere.
fn from_videos(l: &[ExtractedPage], url: &str, report: Vec<String>) -> Found {
    let best = |x: &ExtractedPage| {
        let v = x.options.iter().filter(|o| o.kind == FormatKind::Video);
        v.max_by_key(|o| (o.info.contains("H.264"), o.height, o.bitrate)).cloned()
    };
    let options =
        l.iter().filter_map(|x| Some((best(x)?, x.thumbnail.clone()))).enumerate().map(|(n, (o, thumbnail))| {
            DownloadOption { id: format!("video{}", n + 1), title: format!("Video {}", n + 1), thumbnail, ..o }
        });
    Found {
        title: l[0].title.clone(),
        thumbnail: l[0].thumbnail.clone(),
        page_url: url.into(),
        duration_sec: -1,
        items: true,
        options: options.collect(),
        headers: l[0].headers.clone(),
        report,
        ..Default::default()
    }
}

fn from_post(p: instagram::Post, url: &str, report: Vec<String>) -> Found {
    let headers = qt_net::headers(&[("User-Agent", qt_net::DESKTOP_UA), ("Referer", "https://www.instagram.com/")]);
    let one_video = p.items.len() == 1 && p.items[0].is_video;
    let options = if one_video {
        let i = &p.items[0];
        let res = i.width.min(i.height);
        let v = DownloadOption {
            id: "ig".into(),
            title: resolver::title_for(res, None, "Video"),
            info: "MP4".into(),
            url: i.url.clone(),
            height: res,
            ..Default::default()
        };
        vec![resolver::sound_of(&v), v]
    } else {
        let photos: Vec<String> = p.items.iter().filter(|i| !i.is_video).map(|i| i.url.clone()).collect();
        let mut out: Vec<DownloadOption> =
            photo_options(&photos, p.music.as_deref()).into_iter().filter(|o| o.kind == FormatKind::Video).collect();
        let (mut n_photo, mut n_video) = (0, 0);
        for i in &p.items {
            out.push(if i.is_video {
                n_video += 1;
                DownloadOption {
                    id: format!("video{n_video}"),
                    title: format!("Video {n_video}"),
                    info: "MP4".into(),
                    url: i.url.clone(),
                    thumbnail: i.thumbnail.clone(),
                    height: i.width.min(i.height),
                    ..Default::default()
                }
            } else {
                n_photo += 1;
                photo(n_photo, &i.url)
            });
        }
        out
    };
    Found {
        title: p.title,
        thumbnail: p.thumbnail,
        page_url: url.into(),
        duration_sec: p.duration_sec.map_or(-1, |d| d as i64),
        cuttable: one_video && p.duration_sec.is_some_and(|d| d > 1.0),
        items: !one_video,
        options,
        headers,
        report,
        ..Default::default()
    }
}

fn photo(n: usize, url: &str) -> DownloadOption {
    let mime = crate::media::mime_for(url);
    let mime = if mime.starts_with("image") { mime } else { "image/jpeg" };
    let ext = crate::media::ext_for(mime);
    DownloadOption {
        id: format!("photo{n}"),
        kind: FormatKind::Image,
        title: format!("Photo {n}"),
        info: ext.to_uppercase(),
        ext: ext.into(),
        mime_type: mime.into(),
        url: url.into(),
        thumbnail: Some(url.into()),
        ..Default::default()
    }
}

/// A photo post: its photos, and a video of them when it has music.
pub fn photo_options(photos: &[String], music: Option<&str>) -> Vec<DownloadOption> {
    let film = music.filter(|_| !photos.is_empty()).map(|m| DownloadOption {
        id: "slides".into(),
        title: "Video with sound".into(),
        info: "Photos with the post's music · MP4".into(),
        url: m.into(),
        images: photos.to_vec(),
        thumbnail: photos.first().cloned(),
        ..Default::default()
    });
    film.into_iter().chain(photos.iter().enumerate().map(|(i, p)| photo(i + 1, p))).collect()
}
