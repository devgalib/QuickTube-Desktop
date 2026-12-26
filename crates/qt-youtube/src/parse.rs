//! YouTube's list entries ("renderers") → [`MediaItem`]s. Entries are found wherever they sit in an answer, so a moved
//! shelf doesn't break a page.
use qt_common::{format::published_at, re};
use qt_model::*;
use qt_net::json::Jx;
use serde_json::Value;

/// Text in any of YouTube's shapes: plain, {simpleText}, {runs}, {content}.
pub fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => {
            if let Some(Value::String(s)) = o.get("simpleText").or(o.get("content")) {
                s.clone()
            } else if let Some(Value::Array(runs)) = o.get("runs") {
                runs.iter().filter_map(|r| r.at("text").as_str()).collect()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    }
}

fn opt(s: String) -> Option<String> {
    (!s.trim().is_empty()).then_some(s)
}

/// "1.2M views", "139,346,458 views", "No views" → a number, -1 unknown.
pub fn number(s: &str) -> i64 {
    let s = s.trim();
    if s.to_lowercase().starts_with("no ") {
        return 0;
    }
    let Some(c) = re!(r"([\d.,]+)\s*([KMB])?").captures(s) else { return -1 };
    let raw = &c[1];
    match c.get(2).map(|m| m.as_str()) {
        Some(unit) => {
            let f = match unit {
                "K" => 1e3,
                "M" => 1e6,
                _ => 1e9,
            };
            raw.replace(',', "").parse::<f64>().map(|n| (n * f).round() as i64).unwrap_or(-1)
        }
        None => raw.replace([',', '.'], "").parse().unwrap_or(-1),
    }
}

/// "1:02:03" → seconds, -1 when it isn't a time.
pub fn clock(s: &str) -> i64 {
    let mut total = 0;
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() < 2 || parts.len() > 4 {
        return -1;
    }
    for p in parts {
        match p.parse::<i64>() {
            Ok(n) if (0..100_000).contains(&n) => total = total * 60 + n,
            _ => return -1,
        }
    }
    total
}

/// The largest picture of a list of sizes, no bigger than useful for a card.
pub fn picture(v: &Value) -> Option<String> {
    let list = [v.list("thumbnails"), v.list("sources"), v.list("image/sources"), v.list("thumbnail/thumbnails")]
        .into_iter()
        .find(|l| !l.is_empty())?;
    let best = list.iter().max_by_key(|t| t.int("width").unwrap_or(0))?;
    let url = best.text("url")?;
    Some(if url.starts_with("//") { format!("https:{url}") } else { url })
}

/// A video's picture at card size. The addresses in answers are signed for one odd size and can't be asked for others.
pub fn video_picture(id: &str) -> String {
    format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")
}

fn channel_url(endpoint: &Value) -> Option<String> {
    let b = endpoint.at("browseEndpoint");
    let id = b.text("browseId")?;
    if id.starts_with("UC") { Some(format!("https://www.youtube.com/channel/{id}")) } else { None }
}

fn playlist_url(id: &str) -> String {
    format!("https://www.youtube.com/playlist?list={}", id.strip_prefix("VL").unwrap_or(id))
}

fn dated(mut i: MediaItem, date: String) -> MediaItem {
    if !date.is_empty() {
        i.published_at = published_at(&date, now_ms());
        i.upload_date = Some(date);
    }
    i
}

fn video_renderer(r: &Value) -> Option<MediaItem> {
    let id = r.text("videoId")?;
    let owner = ["ownerText", "longBylineText", "shortBylineText"]
        .iter()
        .map(|k| r.at(k))
        .find(|v| !v.is_null())
        .unwrap_or(&Value::Null);
    let overlay = |s: &str| {
        r.list("thumbnailOverlays")
            .iter()
            .any(|o| o.text("thumbnailOverlayTimeStatusRenderer/style").as_deref() == Some(s))
    };
    let is_live =
        r.list("badges").iter().any(|b| b.text("metadataBadgeRenderer/style").is_some_and(|s| s.contains("LIVE")))
            || overlay("LIVE");
    let title = text(r.at("title"));
    let title = if title.is_empty() { text(r.at("headline")) } else { title };
    let views = ["viewCountText", "shortViewCountText"]
        .iter()
        .map(|k| text(r.at(k)))
        .find(|t| !t.is_empty())
        .unwrap_or_default();
    let length = r.int("lengthSeconds").unwrap_or_else(|| clock(&text(r.at("lengthText"))));
    let mut published = text(r.at("publishedTimeText"));
    if published.is_empty() && !r.at("upcomingEventData").is_null() {
        published = "Upcoming".into();
    }
    // Deleted and private playlist entries say so.
    if title.is_empty() || r.at("isPlayable") == &Value::Bool(false) {
        return None;
    }
    Some(dated(
        MediaItem {
            url: qt_common::urls::watch_url(&id),
            title,
            thumbnail: Some(video_picture(&id)),
            uploader: text(owner),
            uploader_url: channel_url(owner.at("runs/0/navigationEndpoint")),
            uploader_avatar: picture(
                r.at("channelThumbnailSupportedRenderers/channelThumbnailWithLinkRenderer/thumbnail"),
            )
            .or_else(|| picture(r.at("channelThumbnail"))),
            duration_sec: length,
            view_count: if views.is_empty() { -1 } else { number(&views) },
            is_live,
            is_short: overlay("SHORTS") || !r.at("navigationEndpoint/reelWatchEndpoint").is_null(),
            ..Default::default()
        },
        published,
    ))
}

fn lockup(r: &Value) -> Option<MediaItem> {
    let id = r.text("contentId")?;
    let m = r.at("metadata/lockupMetadataViewModel");
    let title = text(m.at("title"));
    let rows: Vec<Vec<(String, String)>> = m
        .list("metadata/contentMetadataViewModel/metadataRows")
        .iter()
        .map(|row| {
            row.list("metadataParts")
                .iter()
                .map(|p| (text(p.at("text")), p.text("accessibilityLabel").unwrap_or_default()))
                .filter(|(t, _)| !t.is_empty())
                .collect()
        })
        .collect();
    let badges = badge_texts(r.at("contentImage"));
    let kind = r.text("contentType").unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    // The channel's link hangs on its name or its picture.
    let owner_link = find_first(m, "browseEndpoint").and_then(|b| {
        let id = b.text("browseId")?;
        id.starts_with("UC").then(|| format!("https://www.youtube.com/channel/{id}"))
    });
    if kind.contains("PLAYLIST") || kind.contains("PODCAST") || kind.contains("ALBUM") || kind.contains("MIX") {
        let count = badges
            .iter()
            .find(|b| b.contains("video") || b.contains("episode") || b.contains("song"))
            .map(|b| number(b))
            .unwrap_or(-1);
        let thumb =
            picture(r.at("contentImage/collectionThumbnailViewModel/primaryThumbnail/thumbnailViewModel/image"))
                .or_else(|| picture(r.at("contentImage/thumbnailViewModel/image")));
        // A mix ("RD…") is made for the visitor and can't be opened as a playlist page.
        if id.starts_with("RD") && !id.starts_with("RDCLAK") {
            return None;
        }
        let uploader = rows
            .first()
            .and_then(|r| r.first())
            .map(|(t, _)| t.clone())
            .filter(|t| {
                !matches!(t.as_str(), "Playlist" | "Album" | "View full playlist" | "Podcast")
                    && !t.starts_with("Updated")
            })
            .unwrap_or_default();
        return Some(MediaItem {
            url: playlist_url(&id),
            title,
            thumbnail: thumb,
            kind: ItemKind::Playlist,
            uploader,
            uploader_url: owner_link,
            stream_count: count,
            ..Default::default()
        });
    }
    if !kind.contains("VIDEO") {
        return None;
    }
    let parts: Vec<&(String, String)> = rows.iter().flatten().collect();
    let is_date = |t: &str| {
        t.contains(" ago") || t.starts_with("Streamed") || t.starts_with("Premiere") || t.starts_with("Scheduled")
    };
    let is_views = |(t, a): &(String, String)| {
        a.contains("view") || t.contains("view") || a.contains("watching") || t.contains("watching")
    };
    let is_live =
        badges.iter().any(|b| b.eq_ignore_ascii_case("live")) || parts.iter().any(|p| p.0.contains("watching"));
    let views = parts.iter().find(|p| is_views(p)).map(|(t, _)| number(t)).unwrap_or(-1);
    let date = parts
        .iter()
        .find(|(t, a)| is_date(t) || is_date(a))
        .map(|(t, a)| if a.contains(" ago") { a.clone() } else { t.clone() })
        .unwrap_or_default();
    let uploader = parts
        .first()
        .filter(|p| !is_views(p) && !is_date(&p.0) && !is_date(&p.1))
        .map(|(t, _)| t.clone())
        .unwrap_or_default();
    Some(dated(
        MediaItem {
            url: qt_common::urls::watch_url(&id),
            title,
            thumbnail: Some(video_picture(&id)),
            uploader,
            uploader_url: owner_link,
            uploader_avatar: picture(m.at("image/decoratedAvatarViewModel/avatar/avatarViewModel/image")),
            duration_sec: badges.iter().map(|b| clock(b)).find(|d| *d >= 0).unwrap_or(-1),
            view_count: views,
            is_live,
            ..Default::default()
        },
        date,
    ))
}

fn badge_texts(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    walk(v, &mut |k, v| {
        if k == "thumbnailBadgeViewModel" {
            out.extend(v.text("text"));
        }
        true
    });
    out
}

fn short(r: &Value) -> Option<MediaItem> {
    let id = find_first(r, "reelWatchEndpoint")?.text("videoId")?;
    let title = text(r.at("overlayMetadata/primaryText"));
    let mut views = text(r.at("overlayMetadata/secondaryText"));
    if views.is_empty() {
        views = text(r.at("overlayMetadata/secondRow/metadataParts/0/text"));
    }
    if title.is_empty() {
        return None;
    }
    let date = r
        .text("accessibilityText")
        .and_then(|a| re!(r"(\d+ (?:minute|hour|day|week|month|year)s? ago)").captures(&a).map(|c| c[1].to_string()));
    Some(dated(
        MediaItem {
            thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/frame0.jpg")),
            url: format!("https://www.youtube.com/shorts/{id}"),
            title,
            view_count: views.split('·').next().map(number).unwrap_or(-1),
            is_short: true,
            ..Default::default()
        },
        date.unwrap_or_default(),
    ))
}

fn channel_renderer(r: &Value) -> Option<MediaItem> {
    let id = r.text("channelId")?;
    // The subscriber count sits in whichever of the two texts says so (YouTube moved it).
    let texts = [text(r.at("videoCountText")), text(r.at("subscriberCountText"))];
    let of = |w: &str| texts.iter().find(|t| t.contains(w)).map(|t| number(t)).unwrap_or(-1);
    let name = text(r.at("title"));
    Some(MediaItem {
        url: format!("https://www.youtube.com/channel/{id}"),
        title: opt(name)?,
        thumbnail: picture(r.at("thumbnail")),
        kind: ItemKind::Channel,
        subscriber_count: of("subscriber"),
        stream_count: of("video"),
        description: opt(text(r.at("descriptionSnippet"))),
        ..Default::default()
    })
}

fn playlist_renderer(r: &Value) -> Option<MediaItem> {
    let id = r.text("playlistId")?;
    Some(MediaItem {
        url: playlist_url(&id),
        title: opt(text(r.at("title")))?,
        thumbnail: picture(r.at("thumbnails/0")).or_else(|| picture(r.at("thumbnail"))),
        kind: ItemKind::Playlist,
        uploader: text(r.at("shortBylineText")),
        stream_count: r.int("videoCount").unwrap_or_else(|| number(&text(r.at("videoCountShortText")))),
        ..Default::default()
    })
}

/// A cover at a size that suits cards (the address carries the size).
fn cover(v: &Value) -> Option<String> {
    let u = picture(v.at("musicThumbnailRenderer/thumbnail"))?;
    Some(re!(r"=w\d+-h\d+").replace(&u, "=w544-h544").into_owned())
}

fn music_row(r: &Value) -> Option<MediaItem> {
    let cols = r.list("flexColumns");
    let col =
        |i: usize| cols.get(i).map(|c| c.at("musicResponsiveListItemFlexColumnRenderer/text")).unwrap_or(&Value::Null);
    let title = opt(text(col(0)))?;
    let thumb = cover(r.at("thumbnail"));
    let info = text(col(1));
    if let Some(b) = r.text("navigationEndpoint/browseEndpoint/browseId") {
        let page = r.text("navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType").unwrap_or_default();
        if page.contains("ARTIST") || page.contains("USER_CHANNEL") {
            return Some(MediaItem {
                url: format!("https://www.youtube.com/channel/{b}"),
                title,
                thumbnail: thumb,
                kind: ItemKind::Channel,
                subscriber_count: info
                    .split('•')
                    .find(|p| p.contains("subscriber") || p.contains("audience"))
                    .map(number)
                    .unwrap_or(-1),
                ..Default::default()
            });
        }
        if page.contains("PLAYLIST") {
            return Some(MediaItem {
                url: playlist_url(&b),
                title,
                thumbnail: thumb,
                kind: ItemKind::Playlist,
                uploader: info
                    .split('•')
                    .find(|p| !p.trim().is_empty() && p.trim() != "Playlist")
                    .unwrap_or("")
                    .trim()
                    .into(),
                ..Default::default()
            });
        }
        return None;
    }
    let id = r.text("playlistItemData/videoId").or_else(|| find_first(r, "watchEndpoint")?.text("videoId"))?;
    let runs = col(1).list("runs");
    let artist = runs
        .iter()
        .filter(|x| x.text("navigationEndpoint/browseEndpoint/browseId").is_some_and(|b| b.starts_with("UC")));
    let names: Vec<String> = artist.clone().map(text_run).collect();
    let mut length = -1;
    for c in cols
        .iter()
        .skip(1)
        .map(|c| c.at("musicResponsiveListItemFlexColumnRenderer/text"))
        .chain(r.list("fixedColumns").iter().map(|c| c.at("musicResponsiveListItemFixedColumnRenderer/text")))
    {
        for part in text(c).split('•') {
            if length < 0 {
                length = clock(part);
            }
        }
    }
    Some(MediaItem {
        url: qt_common::urls::watch_url(&id),
        title,
        thumbnail: thumb.or_else(|| Some(video_picture(&id))),
        uploader: if names.is_empty() {
            info.split('•')
                .map(str::trim)
                .find(|p| !p.is_empty() && !matches!(*p, "Song" | "Video"))
                .unwrap_or("")
                .into()
        } else {
            names.join(", ")
        },
        uploader_url: artist.clone().next().and_then(|a| channel_url(a.at("navigationEndpoint"))),
        duration_sec: length,
        view_count: cols
            .iter()
            .map(|c| text(c.at("musicResponsiveListItemFlexColumnRenderer/text")))
            .find(|t| t.contains("plays") || t.contains("views"))
            .and_then(|t| t.split('•').find(|p| p.contains("plays") || p.contains("views")).map(number))
            .unwrap_or(-1),
        ..Default::default()
    })
}

fn text_run(v: &Value) -> String {
    v.text("text").unwrap_or_default()
}

fn music_card(r: &Value) -> Option<MediaItem> {
    let title = opt(text(r.at("title")))?;
    let sub = text(r.at("subtitle"));
    let thumb = cover(r.at("thumbnailRenderer"));
    if let Some(id) = r.text("navigationEndpoint/watchEndpoint/videoId") {
        return Some(MediaItem {
            url: qt_common::urls::watch_url(&id),
            title,
            thumbnail: thumb,
            uploader: sub,
            ..Default::default()
        });
    }
    let b = r.text("navigationEndpoint/browseEndpoint/browseId")?;
    if b.starts_with("UC") {
        return Some(MediaItem {
            url: format!("https://www.youtube.com/channel/{b}"),
            title,
            thumbnail: thumb,
            kind: ItemKind::Channel,
            ..Default::default()
        });
    }
    b.starts_with("VL").then(|| MediaItem {
        url: playlist_url(&b),
        title,
        thumbnail: thumb,
        kind: ItemKind::Playlist,
        uploader: sub,
        ..Default::default()
    })
}

/// Parts of an answer that hold other people's entries (menus, pop-ups, end screens), never the page's own list.
const SKIP: [&str; 12] = [
    "engagementPanels",
    "frameworkUpdates",
    "playerOverlays",
    "topbar",
    "header",
    "menu",
    "cards",
    "responseContext",
    "overlay",
    "searchSubMenu",
    "sidebar",
    "microformat",
];

/// Visits every (key, value), going deeper only where `f` says so.
pub fn walk(v: &Value, f: &mut impl FnMut(&str, &Value) -> bool) {
    match v {
        Value::Object(o) => {
            for (k, v) in o {
                if f(k, v) {
                    walk(v, f);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|v| walk(v, f)),
        _ => {}
    }
}

pub fn find_first<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => o.get(key).or_else(|| o.values().find_map(|v| find_first(v, key))),
        Value::Array(a) => a.iter().find_map(|v| find_first(v, key)),
        _ => None,
    }
}

/// Every entry of the page's own lists in order, and the token of its next page.
pub fn items(v: &Value) -> (Vec<MediaItem>, Option<String>) {
    let (mut out, mut token) = (Vec::new(), None);
    walk(v, &mut |k, r| {
        if SKIP.contains(&k) {
            return false;
        }
        let item = match k {
            "videoRenderer" | "compactVideoRenderer" | "gridVideoRenderer" | "playlistVideoRenderer" => {
                video_renderer(r)
            }
            "lockupViewModel" => lockup(r),
            "shortsLockupViewModel" => short(r),
            "channelRenderer" | "gridChannelRenderer" => channel_renderer(r),
            "playlistRenderer" | "gridPlaylistRenderer" => playlist_renderer(r),
            "musicResponsiveListItemRenderer" => music_row(r),
            "musicTwoRowItemRenderer" => music_card(r),
            "continuationItemRenderer" | "continuationItemViewModel" => {
                token = find_first(r, "continuationCommand")
                    .and_then(|c| c.text("token").or_else(|| find_first(c, "continuationCommand")?.text("token")))
                    .or(token.take());
                return false;
            }
            "nextContinuationData" => {
                token = r.text("continuation").or(token.take());
                return false;
            }
            _ => return true,
        };
        out.extend(item);
        false
    });
    let mut seen = std::collections::HashSet::new();
    out.retain(|i| seen.insert(i.url.clone()));
    (out, token)
}

/// Titled rows of a page (a channel's home).
pub fn shelves(v: &Value) -> Vec<MediaSection> {
    let mut out = Vec::new();
    walk(v, &mut |k, r| {
        if SKIP.contains(&k) {
            return false;
        }
        let title = match k {
            "shelfRenderer" | "reelShelfRenderer" => text(r.at("title")),
            "gridShelfViewModel" => text(r.at("header/sectionHeaderViewModel/headline")),
            "musicCarouselShelfRenderer" => text(r.at("header/musicCarouselShelfBasicHeaderRenderer/title")),
            _ => return true,
        };
        let list = items(&serde_json::json!([r.at("content"), r.at("contents"), r.at("items")])).0;
        if !list.is_empty() {
            out.push(MediaSection { title, items: list });
        }
        false
    });
    out
}

/// A channel's tabs: name, and whether it is the one shown.
pub fn tabs(v: &Value) -> Vec<(String, bool)> {
    v.list("contents/twoColumnBrowseResultsRenderer/tabs")
        .iter()
        .map(|t| t.at("tabRenderer"))
        .filter_map(|t| Some((t.text("title")?, t.flag("selected"))))
        .collect()
}

/// A comments answer: the comments in order, and the next page.
pub fn comments(v: &Value) -> (Vec<Comment>, Option<String>) {
    // The texts live in a separate table, referred to by key.
    let mut table = std::collections::HashMap::new();
    for m in v.list("frameworkUpdates/entityBatchUpdate/mutations") {
        let p = m.at("payload/commentEntityPayload");
        if let Some(k) = p.text("key") {
            table.insert(k, p);
        }
    }
    let read = |model: &Value, replies: Option<String>| -> Option<Comment> {
        let p = table.get(&model.text("commentKey")?)?;
        let n = |s: Option<String>| s.map(|t| number(&t)).unwrap_or(0).max(0);
        Some(Comment {
            author: p.text("author/displayName").unwrap_or_default(),
            author_avatar: p.text("author/avatarThumbnailUrl"),
            text: text(p.at("properties/content")),
            like_count: n(p.text("toolbar/likeCountNotliked")),
            date: p.text("properties/publishedTime"),
            reply_count: n(p.text("toolbar/replyCount")),
            replies,
        })
    };
    let (mut out, mut next) = (Vec::new(), None);
    for e in v.list("onResponseReceivedEndpoints") {
        let list = [
            e.list("reloadContinuationItemsCommand/continuationItems"),
            e.list("appendContinuationItemsAction/continuationItems"),
        ];
        for i in list.into_iter().flatten() {
            let thread = i.at("commentThreadRenderer");
            if !thread.is_null() {
                let replies = find_first(thread.at("replies"), "continuationCommand").and_then(|c| c.text("token"));
                out.extend(read(thread.at("commentViewModel/commentViewModel"), replies));
            } else if !i.at("commentViewModel").is_null() {
                out.extend(read(i.at("commentViewModel"), None));
            } else if !i.at("continuationItemRenderer").is_null() {
                next = find_first(i, "continuationCommand").and_then(|c| c.text("token"));
            }
        }
    }
    (out, next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_and_times() {
        assert_eq!(number("139,346,458 views"), 139_346_458);
        assert_eq!(number("1.2M subscribers"), 1_200_000);
        assert_eq!(number("532M subscribers"), 532_000_000);
        assert_eq!((number("No views"), number("")), (0, -1));
        assert_eq!((clock("1:01:14"), clock("0:09"), clock("LIVE"), clock("12")), (3674, 9, -1, -1));
    }

    #[test]
    fn a_search_answer() {
        let v = json!({"contents": [
            {"videoRenderer": {"videoId": "lTRiuFIWV54", "title": {"runs": [{"text": "1 A.M "}, {"text": "Study"}]},
              "ownerText": {"runs": [{"text": "Lofi Girl", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCSJ4gkVC6NrvII8umztf0Ow"}}}]},
              "lengthText": {"simpleText": "1:01:14"}, "viewCountText": {"simpleText": "139,346,458 views"}, "publishedTimeText": {"simpleText": "7 years ago"}}},
            {"shortsLockupViewModel": {"onTap": {"innertubeCommand": {"reelWatchEndpoint": {"videoId": "E8LQY0CsmtA"}}},
              "accessibilityText": "Udi, 430 thousand views, 6 months ago - play Short",
              "overlayMetadata": {"primaryText": {"content": "Udi"}, "secondRow": {"metadataParts": [{"text": {"content": "430K views · 6mo ago"}}]}}}},
            {"channelRenderer": {"channelId": "UCX6", "title": {"simpleText": "MrBeast"}, "videoCountText": {"simpleText": "532M subscribers"},
              "subscriberCountText": {"simpleText": "@MrBeast"}}},
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "T1"}}}}],
          "engagementPanels": [{"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "WRONG"}}}}]});
        let (l, next) = items(&v);
        assert_eq!(next.as_deref(), Some("T1"));
        assert_eq!(
            (l[0].title.as_str(), l[0].duration_sec, l[0].view_count, l[0].uploader.as_str()),
            ("1 A.M Study", 3674, 139_346_458, "Lofi Girl")
        );
        assert_eq!(
            (l[1].is_short, l[1].view_count, l[1].upload_date.as_deref()),
            (true, 430_000, Some("6 months ago"))
        );
        assert_eq!((l[2].kind, l[2].subscriber_count, l[2].stream_count), (ItemKind::Channel, 532_000_000, -1));
    }

    #[test]
    fn lockups_are_videos_and_playlists() {
        let v = json!([
          {"lockupViewModel": {"contentId": "zK4BFFiIRnw", "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "contentImage": {"thumbnailViewModel": {"overlays": [{"thumbnailBottomOverlayViewModel": {"badges": [{"thumbnailBadgeViewModel": {"text": "10:49"}}]}}]}},
            "metadata": {"lockupMetadataViewModel": {"title": {"content": "News"}, "metadata": {"contentMetadataViewModel": {"metadataRows": [
              {"metadataParts": [{"text": {"content": "Daily"}}]},
              {"metadataParts": [{"text": {"content": "157K"}, "accessibilityLabel": "157 thousand views"}, {"text": {"content": "2h ago"}, "accessibilityLabel": "2 hours ago"}]}]}}}}}},
          {"lockupViewModel": {"contentId": "PLx", "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST",
            "contentImage": {"collectionThumbnailViewModel": {"primaryThumbnail": {"thumbnailViewModel": {"overlays": [{"x": {"thumbnailBadgeViewModel": {"text": "128 videos"}}}]}}}},
            "metadata": {"lockupMetadataViewModel": {"title": {"content": "Songs"}, "metadata": {"contentMetadataViewModel": {"metadataRows": [
              {"metadataParts": [{"text": {"content": "Lo-fi's Book"}}, {"text": {"content": "Playlist"}}]}]}}}}}}]);
        let (l, _) = items(&v);
        assert_eq!(
            (l[0].duration_sec, l[0].view_count, l[0].uploader.as_str(), l[0].upload_date.as_deref()),
            (649, 157_000, "Daily", Some("2 hours ago"))
        );
        assert_eq!((l[1].kind, l[1].stream_count, l[1].uploader.as_str()), (ItemKind::Playlist, 128, "Lo-fi's Book"));
        assert_eq!(l[1].url, "https://www.youtube.com/playlist?list=PLx");
    }
}
