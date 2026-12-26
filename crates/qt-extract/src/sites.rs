//! Bilibili, Dailymotion and Vimeo through their players' own data: every quality, in about a second.
use crate::{media::Candidate, resolver};
use qt_common::{re, urls};
use qt_model::*;
use qt_net::{DESKTOP_UA, Http, header_of, headers, json::Jx};
use serde_json::Value;

pub mod bilibili {
    use super::*;

    /// bilibili.com and its short links (bilibili.tv, the international site, is another API).
    pub fn is_bilibili(url: &str) -> bool {
        urls::host(url).is_some_and(|h| h == "bilibili.com" || h == "b23.tv")
    }

    pub fn video_id(url: &str) -> Option<String> {
        if urls::host(url)? != "bilibili.com" {
            return None;
        }
        let id = re!(r"(?i)/video/(BV[0-9A-Za-z]{10}|av\d+)").captures(url)?[1].to_string();
        Some(if id.to_lowercase().starts_with("av") { id.to_lowercase() } else { id })
    }

    pub fn part_of(url: &str) -> usize {
        re!(r"[?&]p=(\d+)").captures(url).and_then(|c| c[1].parse().ok()).unwrap_or(1).max(1)
    }

    pub async fn extract(http: &Http, url: &str, extra: &[(String, String)]) -> Option<ExtractedPage> {
        if !is_bilibili(url) {
            return None;
        }
        // Short links name the video only after their redirect.
        let target =
            if urls::host(url)? == "b23.tv" { http.final_url(url, DESKTOP_UA).await.ok()? } else { url.into() };
        let id = video_id(&target)?;
        let get = async |u: String, cookie: Option<String>| {
            let mut h = headers(&[("User-Agent", DESKTOP_UA), ("Referer", "https://www.bilibili.com/")]);
            h.extend(cookie.map(|c| ("Cookie".to_string(), c)));
            let v = http.get_json(&u, &h).await.ok()?;
            (v.int("code") == Some(0)).then(|| v.at("data").clone())
        };
        // Without the visitor cookie every call is refused.
        let cookie = match header_of(extra, "Cookie").filter(|c| c.contains("buvid3")) {
            Some(c) => c.to_string(),
            None => format!(
                "buvid3={}",
                get("https://api.bilibili.com/x/frontend/finger/spi".into(), None).await?.text("b_3")?
            ),
        };
        let param = match id.strip_prefix("av") {
            Some(n) => format!("aid={n}"),
            None => format!("bvid={id}"),
        };
        let view = get(format!("https://api.bilibili.com/x/web-interface/view?{param}"), Some(cookie.clone())).await?;
        let pages = view.list("pages");
        let page = pages.get((part_of(&target) - 1).min(pages.len().saturating_sub(1))).unwrap_or(&Value::Null);
        let cid = page.int("cid").or(view.int("cid"))?;
        let play = get(
            format!("https://api.bilibili.com/x/player/playurl?{param}&cid={cid}&qn=127&fnval=4048&fourk=1"),
            Some(cookie),
        )
        .await?;
        let duration = page.num("duration").filter(|d| *d > 0.0).or(view.num("duration")).unwrap_or(0.0);
        let mut title = view.text("title").unwrap_or("Bilibili video".into());
        if pages.len() > 1
            && let Some(p) = page.text("part")
        {
            title = format!("{title} - {p}");
        }
        let options = options(&play, duration);
        (!options.is_empty()).then(|| ExtractedPage {
            title,
            thumbnail: view.text("pic").map(|p| p.replace("http://", "https://")),
            duration_sec: Some(duration),
            options,
            headers: headers(&[("User-Agent", DESKTOP_UA), ("Referer", "https://www.bilibili.com/")]),
        })
    }

    /// One choice per resolution: H.264, else HEVC, else AV1, each with the best sound; and the sound alone.
    pub fn options(play: &Value, duration: f64) -> Vec<DownloadOption> {
        let url = |o: &Value| o.text("baseUrl").or_else(|| o.text("base_url"));
        let bw = |o: &Value| o.int("bandwidth").unwrap_or(0);
        let size = |o: &Value| if duration > 0.0 { (bw(o) as f64 * duration / 8.0) as i64 } else { -1 };
        let short = |o: &Value| o.int("width").unwrap_or(0).min(o.int("height").unwrap_or(0)) as i32;
        let codec = |o: &Value| o.text("codecs").unwrap_or_default();
        let rank = |o: &Value| match codec(o) {
            c if c.starts_with("avc") => 0,
            c if c.starts_with("hev") || c.starts_with("hvc") => 1,
            c if c.starts_with("av01") => 2,
            _ => 9,
        };
        let sound = play.list("dash/audio").iter().filter(|a| codec(a).starts_with("mp4a")).max_by_key(|a| bw(a));
        let Some((audio, audio_url)) = sound.and_then(|a| Some((a, url(a)?))) else { return Vec::new() };
        let mut out = vec![DownloadOption {
            id: "bili-a".into(),
            kind: FormatKind::Audio,
            title: format!("M4A ({}K)", bw(audio) / 1000),
            info: "Audio".into(),
            ext: "m4a".into(),
            mime_type: "audio/mp4".into(),
            url: audio_url.clone(),
            size_bytes: size(audio),
            bitrate: (bw(audio) / 1000) as i32,
            codec: "AAC".into(),
            ..Default::default()
        }];
        let mut videos: Vec<&Value> =
            play.list("dash/video").iter().filter(|v| rank(v) < 9 && url(v).is_some()).collect();
        videos.sort_by_key(|v| (short(v), rank(v), -bw(v)));
        videos.dedup_by_key(|v| short(v));
        for v in videos {
            let res = short(v);
            out.push(DownloadOption {
                id: format!("bili-v{res}"),
                title: resolver::title_for(res, None, "Video"),
                info: "MP4".into(),
                url: url(v).unwrap_or_default(),
                audio_url: Some(audio_url.clone()),
                size_bytes: size(v),
                audio_size_bytes: size(audio),
                height: res,
                codec: qt_youtube::codec_name(&codec(v)).into(),
                label: (res >= 1080).then(|| "HD".into()),
                ..Default::default()
            });
        }
        out
    }
}

/// Title, picture, length, playlist and plain files of a player's data.
#[derive(Debug, PartialEq)]
pub struct Meta {
    pub title: String,
    pub thumbnail: Option<String>,
    pub duration_sec: Option<f64>,
    pub hls: Option<String>,
    pub files: Vec<(String, i32)>,
}

async fn from_meta(http: &Http, m: Meta, referer: &str) -> Option<ExtractedPage> {
    let h = headers(&[("Referer", referer), ("User-Agent", DESKTOP_UA)]);
    let mut c: Vec<Candidate> = m.files.iter().map(|(u, h)| Candidate::labelled(u, &format!("{h}p"), *h)).collect();
    c.extend(m.hls.map(Candidate::hls));
    let options = resolver::resolve(http, &c, &h, m.duration_sec).await.options;
    (!options.is_empty()).then_some(ExtractedPage {
        title: m.title,
        thumbnail: m.thumbnail,
        duration_sec: m.duration_sec,
        options,
        headers: h,
    })
}

pub mod dailymotion {
    use super::*;

    pub fn video_id(url: &str) -> Option<String> {
        let u = url::Url::parse(url.trim()).ok()?;
        let host = urls::host(url)?;
        let id = if host == "dai.ly" {
            u.path().trim_matches('/').split('/').next()?.to_string()
        } else if host == "dailymotion.com" {
            re!(r"/(?:embed/)?video/([^/?#_]+)").captures(u.path())?[1].to_string()
        } else if host.ends_with(".dailymotion.com") {
            u.query_pairs().find(|(k, _)| k == "video")?.1.into_owned()
        } else {
            return None;
        };
        re!(r"(?i)^[a-z0-9]{5,12}$").is_match(&id).then_some(id)
    }

    pub async fn extract(http: &Http, url: &str) -> Option<ExtractedPage> {
        let api = format!("https://www.dailymotion.com/player/metadata/video/{}", video_id(url)?);
        let referer = "https://www.dailymotion.com/";
        let v = http.get_json(&api, &headers(&[("Referer", referer)])).await.ok()?;
        from_meta(http, parse(&v)?, referer).await
    }

    /// `None` for errors and protected videos.
    pub fn parse(o: &Value) -> Option<Meta> {
        if !o.at("error").is_null() || o.flag("protected_delivery") {
            return None;
        }
        let hls = o
            .list("qualities/auto")
            .iter()
            .find(|q| q.text("type").is_some_and(|t| t.to_lowercase().contains("mpegurl")))?
            .text("url")?;
        let thumbs = o.at("thumbnails").as_object();
        let biggest = thumbs
            .and_then(|t| t.iter().max_by_key(|(k, _)| k.parse::<i32>().unwrap_or(0)))
            .and_then(|(_, v)| v.as_str());
        Some(Meta {
            title: o.text("title").unwrap_or("Dailymotion video".into()),
            thumbnail: biggest.map(Into::into),
            duration_sec: o.num("duration").filter(|d| *d > 0.0),
            hls: Some(hls),
            files: vec![],
        })
    }
}

pub mod vimeo {
    use super::*;

    /// The id, and the hash of an unlisted video.
    pub fn video_id(url: &str) -> Option<(String, Option<String>)> {
        let u = url::Url::parse(url.trim()).ok()?;
        let host = urls::host(url)?;
        if host != "vimeo.com" && host != "player.vimeo.com" {
            return None;
        }
        let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
        let i = parts.iter().rposition(|p| p.len() >= 6 && p.chars().all(|c| c.is_ascii_digit()))?;
        let hash = parts
            .get(i + 1)
            .filter(|h| re!(r"^[0-9a-f]{8,}$").is_match(h))
            .map(|h| h.to_string())
            .or_else(|| u.query_pairs().find(|(k, _)| k == "h").map(|x| x.1.into_owned()));
        Some((parts[i].into(), hash))
    }

    pub async fn extract(http: &Http, url: &str) -> Option<ExtractedPage> {
        let (id, hash) = video_id(url)?;
        let mut api = format!("https://player.vimeo.com/video/{id}/config");
        if let Some(h) = hash.filter(|h| h.chars().all(|c| c.is_ascii_alphanumeric())) {
            api += &format!("?h={h}");
        }
        let v = http.get_json(&api, &headers(&[("Referer", "https://vimeo.com/")])).await.ok()?;
        let m = parse(&v)?;
        // Some publishers let Vimeo encrypt their videos: no formats, only what it is.
        if m.files.is_empty() && m.hls.as_deref().is_some_and(|h| h.contains("/drm/")) {
            return Some(ExtractedPage {
                title: m.title,
                thumbnail: m.thumbnail,
                duration_sec: m.duration_sec,
                ..Default::default()
            });
        }
        from_meta(http, m, "https://player.vimeo.com/").await
    }

    pub fn parse(o: &Value) -> Option<Meta> {
        let files = o.at("request/files");
        let cdns = files.at("hls/cdns").as_object();
        let named = files.text("hls/default_cdn").and_then(|n| cdns?.get(&n)).or_else(|| cdns?.values().next());
        let hls = named.and_then(|c| c.text("url"));
        let plain: Vec<(String, i32)> = files
            .list("progressive")
            .iter()
            .filter_map(|p| Some((p.text("url")?, p.int("height").unwrap_or(0) as i32)))
            .collect();
        if hls.is_none() && plain.is_empty() {
            return None;
        }
        let v = o.at("video");
        let thumbs = v.at("thumbs").as_object();
        Some(Meta {
            title: v.text("title").unwrap_or("Vimeo video".into()),
            thumbnail: v.text("thumbs/base").or_else(|| v.text("thumbnail_url")).or_else(|| {
                thumbs?.iter().max_by_key(|(k, _)| k.parse::<i32>().unwrap_or(0))?.1.as_str().map(Into::into)
            }),
            duration_sec: v.num("duration").filter(|d| *d > 0.0),
            hls,
            files: plain,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bilibili_links() {
        use bilibili::*;
        assert_eq!(
            video_id("https://m.bilibili.com/video/BV13x41117TL?p=2&share_source=copy").as_deref(),
            Some("BV13x41117TL")
        );
        assert_eq!(video_id("https://www.bilibili.com/video/av170001/").as_deref(), Some("av170001"));
        assert_eq!(video_id("https://www.bilibili.com/"), None);
        assert!(is_bilibili("https://b23.tv/abc123") && !is_bilibili("https://www.bilibili.tv/en/video/123"));
        assert_eq!(
            (
                part_of("https://www.bilibili.com/video/BV13x41117TL?p=2"),
                part_of("https://www.bilibili.com/video/BV13x41117TL")
            ),
            (2, 1)
        );
    }

    #[test]
    fn bilibili_one_choice_per_resolution() {
        let s = |id: i32, w: i32, h: i32, c: &str, bw: i64| json!({"id": id, "width": w, "height": h, "codecs": c, "bandwidth": bw, "baseUrl": format!("https://cdn/{id}-{c}.m4s")});
        let play = json!({"dash": {"video": [s(32, 852, 480, "avc1.64001F", 789485), s(32, 852, 480, "av01.0.00M.10", 190733), s(16, 640, 360, "avc1.64001E", 352759), s(80, 1920, 1080, "hev1.1.6.L150", 1500000)],
            "audio": [s(30216, 0, 0, "mp4a.40.2", 67155), s(30280, 0, 0, "mp4a.40.2", 190926)]}});
        let o = bilibili::options(&play, 100.0);
        assert_eq!((o[0].ext.as_str(), o[0].bitrate), ("m4a", 190));
        let v = &o[1..];
        assert_eq!(v.iter().map(|x| x.height).collect::<Vec<_>>(), [360, 480, 1080]);
        assert_eq!(
            (v[1].url.as_str(), v[2].url.as_str()),
            ("https://cdn/32-avc1.64001F.m4s", "https://cdn/80-hev1.1.6.L150.m4s")
        );
        assert!(v.iter().all(|x| x.audio_url.as_deref() == Some("https://cdn/30280-mp4a.40.2.m4s")));
        assert_eq!(v[1].size_bytes, 789485 * 100 / 8);
    }

    #[test]
    fn dailymotion_links_and_data() {
        use dailymotion::*;
        for (u, id) in [
            ("https://www.dailymotion.com/video/xbuznjy", Some("xbuznjy")),
            ("http://www.dailymotion.com/video/x5kesuj_office-christmas-party_news", Some("x5kesuj")),
            ("https://dai.ly/x8fmi9x", Some("x8fmi9x")),
            ("https://www.dailymotion.com/embed/video/x8fmi9x?autoplay=1", Some("x8fmi9x")),
            ("https://m.dailymotion.com/video/x8fmi9x", Some("x8fmi9x")),
            ("https://geo.dailymotion.com/player/xid0t.html?video=x8fmi9x", Some("x8fmi9x")),
            ("https://www.dailymotion.com/us", None),
            ("https://example.com/video/x8fmi9x", None),
        ] {
            assert_eq!(video_id(u).as_deref(), id, "{u}");
        }
        let m = parse(&json!({"title": "Lens", "duration": 40, "thumbnails": {"60": "https://s1.dmcdn.net/x60", "1080": "https://s1.dmcdn.net/x1080", "720": "https://s1.dmcdn.net/x720"},
            "qualities": {"auto": [{"type": "application/x-mpegURL", "url": "https://cdndirector.dailymotion.com/m.m3u8?sec=1"}]}})).unwrap();
        assert_eq!(
            (m.title.as_str(), m.thumbnail.as_deref(), m.duration_sec),
            ("Lens", Some("https://s1.dmcdn.net/x1080"), Some(40.0))
        );
        assert_eq!(m.hls.as_deref(), Some("https://cdndirector.dailymotion.com/m.m3u8?sec=1"));
        assert_eq!(parse(&json!({"error": {"code": 404}})), None);
        assert_eq!(
            parse(
                &json!({"protected_delivery": true, "qualities": {"auto": [{"type": "application/x-mpegURL", "url": "u"}]}})
            ),
            None
        );
    }

    #[test]
    fn vimeo_links_and_data() {
        use vimeo::*;
        let id = |u: &str| video_id(u).map(|(i, h)| (i, h.unwrap_or_default()));
        assert_eq!(id("https://vimeo.com/channels/staffpicks/76979871"), Some(("76979871".into(), "".into())));
        assert_eq!(id("https://vimeo.com/123456789/abcdef1234"), Some(("123456789".into(), "abcdef1234".into())));
        assert_eq!(
            id("https://player.vimeo.com/video/123456789?h=ff00ff00&badge=0"),
            Some(("123456789".into(), "ff00ff00".into()))
        );
        assert_eq!((id("https://vimeo.com/staffpicks"), id("https://youtube.com/watch?v=76979871")), (None, None));
        let m = parse(&json!({"request": {"files": {"dash": {}, "progressive": [], "hls": {"default_cdn": "fastly_skyfire",
            "cdns": {"akfire_interconnect_quic": {"url": "https://a/master.m3u8"}, "fastly_skyfire": {"url": "https://f/master.m3u8"}}}}},
            "video": {"title": "The New Vimeo Player", "duration": 62, "thumbs": {"640": "https://i/640.jpg", "base": "https://i/base"}}})).unwrap();
        assert_eq!(
            (m.hls.as_deref(), m.title.as_str(), m.duration_sec),
            (Some("https://f/master.m3u8"), "The New Vimeo Player", Some(62.0))
        );
        assert_eq!(parse(&json!({"request": {"files": {}}})), None);
    }
}
