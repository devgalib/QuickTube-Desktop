//! Instagram posts, reels and IGTV from the public embed page, or from the media API with the user's own session.
use base64::Engine;
use qt_common::re;
use qt_net::{DESKTOP_UA, Http, header_of, headers, html::*, json::Jx};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub is_video: bool,
    pub url: String,
    pub thumbnail: Option<String>,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Post {
    pub title: String,
    pub thumbnail: Option<String>,
    pub items: Vec<Item>,
    pub duration_sec: Option<f64>,
    /// The song of a photo post.
    pub music: Option<String>,
}

pub fn shortcode(url: &str) -> Option<String> {
    let c = re!(r"instagram\.com/(?:[A-Za-z0-9_.]+/)?(?:p|reel|reels|tv)/([A-Za-z0-9_-]{5,})").captures(url)?;
    Some(c[1].to_string())
}

/// A shortcode is the media id in base 64; longer private codes add a suffix after 11 characters.
pub fn media_id(code: &str) -> String {
    const ABC: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    code.chars().take(11).fold(0u128, |n, c| n << 6 | ABC.find(c).unwrap_or(0) as u128).to_string()
}

pub async fn load(http: &Http, url: &str, extra: &[(String, String)]) -> Option<Post> {
    let code = shortcode(url)?;
    let mut h = headers(&[
        ("User-Agent", DESKTOP_UA),
        ("X-IG-App-ID", "936619743392459"),
        ("X-Requested-With", "XMLHttpRequest"),
    ]);
    if let Some(c) = header_of(extra, "Cookie") {
        h.push(("Cookie".into(), c.into()));
        let api = format!("https://www.instagram.com/api/v1/media/{}/info/", media_id(&code));
        if let Ok(v) = http.get_json(&api, &h).await
            && let Some(p) = parse_api(&v)
        {
            return Some(p);
        }
    }
    let embed = format!("https://www.instagram.com/p/{code}/embed/captioned/");
    parse_embed(&http.page(&embed, &headers(&[("User-Agent", DESKTOP_UA)])).await.ok()?.body)
}

fn first_line(caption: Option<String>) -> Option<String> {
    let c = caption?;
    c.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().chars().take(80).collect())
}

fn title(caption: Option<String>, owner: Option<String>, items: &[Item]) -> String {
    let kind = match items {
        [one] if one.is_video => "Video",
        [_] => "Photo",
        _ => "Post",
    };
    first_line(caption)
        .or_else(|| owner.map(|o| format!("{kind} by {o}")))
        .unwrap_or_else(|| format!("Instagram {}", kind.to_lowercase()))
}

pub fn parse_api(v: &Value) -> Option<Post> {
    let m = v.at("items/0");
    let children = m.list("carousel_media");
    let nodes: Vec<&Value> = if children.is_empty() { vec![m] } else { children.iter().collect() };
    let items: Vec<Item> = nodes
        .iter()
        .filter_map(|n| {
            let (img, vid) = (n.at("image_versions2/candidates/0"), n.at("video_versions/0"));
            let is_video = vid.text("url").is_some();
            let src = if is_video { vid } else { img };
            Some(Item {
                is_video,
                url: src.text("url")?,
                thumbnail: img.text("url"),
                width: src.int("width").unwrap_or(0) as i32,
                height: src.int("height").unwrap_or(0) as i32,
            })
        })
        .collect();
    let thumbnail = items.first()?.thumbnail.clone();
    let song = m.at("music_metadata/music_info/music_asset_info");
    let music = song.text("progressive_download_url").or_else(|| song.text("fast_start_progressive_download_url"));
    Some(Post {
        title: title(m.text("caption/text"), m.text("user/username"), &items),
        thumbnail,
        music: music.filter(|_| items.iter().any(|i| !i.is_video)),
        duration_sec: m.num("video_duration").filter(|d| *d > 0.0),
        items,
    })
}

/// `None` when the page holds no media (removed, private, or a login page).
pub fn parse_embed(html: &str) -> Option<Post> {
    let context = re!(r#""contextJSON":"((?:[^"\\]|\\.)*)""#).captures(html).and_then(|c| json_unquote(&c[1]));
    if let Some(v) = context.and_then(|c| serde_json::from_str::<Value>(&c).ok())
        && let Some(p) = from_media(v.at("gql_data/shortcode_media"))
    {
        return Some(p);
    }
    // A single photo isn't in the data: take the biggest size of the post's image.
    let tag = re!(r#"<img[^>]*class="EmbeddedMediaImage"[^>]*>"#).find(html)?.as_str();
    let url = re!(r#"srcset="([^"]+)""#)
        .captures(tag)
        .and_then(|c| largest(&decode_entities(&c[1])))
        .or_else(|| re!(r#"\ssrc="([^"]+)""#).captures(tag).map(|c| decode_entities(&c[1])))?;
    let owner = re!(r#"alt="([^"]*)""#)
        .captures(tag)
        .and_then(|c| decode_entities(&c[1]).split_once('@').map(|x| x.1.trim().to_string()))
        .filter(|o| !o.is_empty());
    let items = vec![Item { is_video: false, url: url.clone(), thumbnail: Some(url.clone()), width: 0, height: 0 }];
    Some(Post { title: title(None, owner, &items), thumbnail: Some(url), items, duration_sec: None, music: None })
}

fn from_media(m: &Value) -> Option<Post> {
    let children = m.list("edge_sidecar_to_children/edges");
    let nodes: Vec<&Value> =
        if children.is_empty() { vec![m] } else { children.iter().map(|c| c.at("node")).collect() };
    let items: Vec<Item> = nodes.into_iter().filter_map(item).collect();
    let first = items.first()?.thumbnail.clone();
    Some(Post {
        title: title(m.text("edge_media_to_caption/edges/0/node/text"), m.text("owner/username"), &items),
        thumbnail: m.text("display_url").or(first),
        duration_sec: m.num("video_duration").filter(|d| *d > 0.0),
        items,
        music: None,
    })
}

fn item(n: &Value) -> Option<Item> {
    let (w, h) = (n.int("dimensions/width").unwrap_or(0) as i32, n.int("dimensions/height").unwrap_or(0) as i32);
    let display = n
        .list("display_resources")
        .iter()
        .max_by_key(|r| r.int("config_width"))
        .and_then(|r| r.text("src"))
        .or_else(|| n.text("display_url"));
    if n.flag("is_video")
        && let Some(url) = n.text("video_url")
    {
        // The post's size is the upload's; the file is often a smaller encoding, named in its address.
        let (width, height) = match encoded_short_side(&url) {
            Some(s) if w > 0 && h > 0 && s < w.min(h) => {
                let even = |x: i32| {
                    let v = (x as f64 * s as f64 / w.min(h) as f64) as i32;
                    v + (v & 1)
                };
                (even(w), even(h))
            }
            _ => (w, h),
        };
        return Some(Item { is_video: true, url, thumbnail: display, width, height });
    }
    display.map(|d| Item { is_video: false, url: d.clone(), thumbnail: Some(d), width: w, height: h })
}

/// Video addresses carry `efg`: base64 JSON whose tag names the encoding ("…C3.720.dash…" → 720).
fn encoded_short_side(url: &str) -> Option<i32> {
    let u = url::Url::parse(url).ok()?;
    let efg = u.query_pairs().find(|(k, _)| k == "efg")?.1.replace('+', "-").replace('/', "_");
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(efg.trim_end_matches('=')).ok()?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    re!(r"\.(\d{3,4})\.").captures(&v.text("vencode_tag")?)?[1].parse().ok()
}

/// "url1 640w, url2 1080w" → the widest.
fn largest(srcset: &str) -> Option<String> {
    srcset
        .split(',')
        .filter_map(|p| {
            let mut bits = p.split_whitespace();
            let u = bits.next().filter(|u| u.starts_with("http"))?;
            Some((bits.next().and_then(|w| w.trim_end_matches('w').parse::<i32>().ok()).unwrap_or(0), u))
        })
        .max_by_key(|x| x.0)
        .map(|x| x.1.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The embed page carries the post as a JSON string inside a script.
    fn page(media: Value) -> String {
        let ctx = json!({"gql_data": {"shortcode_media": media}}).to_string();
        format!(r#"<script>{{"require":[["X",{{"contextJSON":{}}}]]}}</script>"#, serde_json::to_string(&ctx).unwrap())
    }

    #[test]
    fn links_and_ids() {
        assert_eq!(
            shortcode("https://www.instagram.com/natgeo/reel/DfAWxdIFmVB/?igsh=x").as_deref(),
            Some("DfAWxdIFmVB")
        );
        assert_eq!(shortcode("https://instagram.com/p/DeuOR-CjKE9/").as_deref(), Some("DeuOR-CjKE9"));
        assert_eq!(shortcode("https://www.instagram.com/tv/Abc_12345").as_deref(), Some("Abc_12345"));
        assert_eq!(shortcode("https://www.instagram.com/natgeo/"), None);
        assert_eq!(media_id("CPV9YtPLYU5"), "2582239940044490041");
    }

    #[test]
    fn a_video() {
        let p = parse_embed(&page(json!({"is_video": true, "video_url": "https://cdn/v.mp4", "display_url": "https://cdn/poster.jpg", "owner": {"username": "natgeo"}}))).unwrap();
        assert_eq!(
            (p.items.len(), p.items[0].is_video, p.items[0].url.as_str(), p.title.as_str()),
            (1, true, "https://cdn/v.mp4", "Video by natgeo")
        );
    }

    #[test]
    fn every_carousel_item_at_its_biggest() {
        let res = |w: i32| json!({"src": format!("https://cdn/{w}.jpg"), "config_width": w});
        let p = parse_embed(&page(json!({"edge_sidecar_to_children": {"edges": [
            {"node": {"is_video": false, "display_resources": [res(640), res(1080), res(750)]}},
            {"node": {"is_video": true, "video_url": "https://cdn/k.mp4", "display_url": "https://cdn/k.jpg"}}]}})))
        .unwrap();
        assert_eq!(
            p.items.iter().map(|i| (i.is_video, i.url.as_str())).collect::<Vec<_>>(),
            [(false, "https://cdn/1080.jpg"), (true, "https://cdn/k.mp4")]
        );
    }

    #[test]
    fn a_single_photo_from_its_image() {
        let html = r#"<script>{"contextJSON":null}</script><img class="EmbeddedMediaImage" alt="Instagram post shared by &#064;natgeo" src="https://cdn/s.jpg?a=1&amp;b=2" srcset="https://cdn/640.jpg?x=1&amp;y=2 640w,https://cdn/1080.jpg?x=1&amp;y=2 1080w,https://cdn/750.jpg 750w">"#;
        let p = parse_embed(html).unwrap();
        assert_eq!((p.items[0].url.as_str(), p.title.as_str()), ("https://cdn/1080.jpg?x=1&y=2", "Photo by natgeo"));
        assert_eq!(parse_embed("<html><body>Log in</body></html>"), None);
    }

    #[test]
    fn size_comes_from_the_encoding() {
        let url = "https://cdn/v.mp4?efg=eyJ2ZW5jb2RlX3RhZyI6Inhwdl9wcm9ncmVzc2l2ZS5JTlNUQUdSQU0uQ0xJUFMuQzMuNzIwLmRhc2hfYmFzZWxpbmVfMV92MSIsImR1cmF0aW9uX3MiOjY4fQ&_nc_ht=x";
        assert_eq!(encoded_short_side(url), Some(720));
        let p = parse_embed(&page(
            json!({"is_video": true, "video_url": url, "dimensions": {"width": 1080, "height": 1920}}),
        ))
        .unwrap();
        assert_eq!((p.items[0].width, p.items[0].height), (720, 1280));
    }

    #[test]
    fn the_api_gives_a_carousel_and_its_song() {
        let v = json!({"items": [{"media_type": 8, "user": {"username": "nat"}, "caption": {"text": "Sunset walk\nmore"}, "carousel_media": [
              {"image_versions2": {"candidates": [{"url": "https://cdn/p1.jpg", "width": 1080, "height": 1350}]}},
              {"image_versions2": {"candidates": [{"url": "https://cdn/v.jpg"}]}, "video_versions": [{"url": "https://cdn/v.mp4", "width": 720, "height": 1280}]}],
            "music_metadata": {"music_info": {"music_asset_info": {"progressive_download_url": "https://cdn/song.m4a"}}}}]});
        let p = parse_api(&v).unwrap();
        assert_eq!((p.title.as_str(), p.music.as_deref()), ("Sunset walk", Some("https://cdn/song.m4a")));
        assert_eq!(p.items.iter().map(|i| i.is_video).collect::<Vec<_>>(), [false, true]);
        assert_eq!(parse_api(&json!({"message": "login_required", "status": "fail"})), None);
    }
}
