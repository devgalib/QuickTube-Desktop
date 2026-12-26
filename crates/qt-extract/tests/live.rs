//! Real sites, real bytes. Off by default: `cargo test -p qt-extract --test live -- --ignored --nocapture`.
//! A site that refuses this network is printed as REFUSED, never as passed. YouTube itself must work.
use futures_util::{StreamExt, stream};
use qt_extract::LinkResolver;
use qt_model::*;

const SITES: [(&str, &str); 15] = [
    ("YouTube", "https://www.youtube.com/watch?v=hUYP14z7zOQ"),
    ("YouTube short length", "https://www.youtube.com/watch?v=jNQXAC9IVRw"),
    ("TikTok", "https://www.tiktok.com/@scout2015/video/6718335390845095173"),
    ("Facebook", "https://www.facebook.com/watch/?v=10153231379946729"),
    ("Instagram reel", "https://www.instagram.com/reel/Chunk8-jurw/"),
    ("X", "https://x.com/SpaceX/status/1732824684683784516"),
    ("Reddit", "https://www.reddit.com/r/videos/comments/6rrwyj/that_small_heart_attack/"),
    ("Vimeo", "https://vimeo.com/336812686"),
    ("Dailymotion", "https://www.dailymotion.com/video/x5kesuj"),
    ("Bilibili", "https://www.bilibili.com/video/BV13x41117TL"),
    ("Twitch", "https://www.twitch.tv/videos/6528877"),
    ("SoundCloud", "https://soundcloud.com/forss/flickermood"),
    ("Bandcamp", "https://benprunty.bandcamp.com/track/lanius-battle"),
    (
        "media.ccc.de",
        "https://media.ccc.de/v/30C3_-_5443_-_en_-_saal_g_-_201312281830_-_introduction_to_processor_design_-_byterazor",
    ),
    ("Pinterest", "https://www.pinterest.com/pin/664281013778109217/"),
];

/// Bytes from the middle of the best choice: past the part a site gives away for free.
async fn bytes(r: &LinkResolver, f: &qt_extract::Found) -> Result<usize, String> {
    let o = f.options.last().ok_or("no formats")?;
    if o.protocol == StreamProtocol::Hls {
        let m = r.http.media_playlist(&o.url, &f.headers).await.map_err(|e| e.to_string())?;
        let s = m.segments.get(m.segments.len() * 3 / 4).ok_or("empty playlist")?;
        if s.key.as_ref().is_some_and(|k| !matches!(k.method.as_str(), "NONE" | "AES-128")) {
            return Err("encrypted (DRM)".into());
        }
        return r.http.get_bytes(&s.url, &f.headers, 64 << 20).await.map(|b| b.len()).map_err(|e| e.to_string());
    }
    // Sizes made from a bitrate are often a good deal too big.
    let from = (o.size_bytes * 2 / 5).max(1000);
    let ask = async |from: i64| {
        let mut h = f.headers.clone();
        h.push(("Range".into(), format!("bytes={from}-{}", from + 65535)));
        r.http.send(&o.url, &h).await.map_err(|e| e.to_string())
    };
    let mut x = ask(from).await?;
    // 416: the guess was beyond the end of the file.
    if x.status().as_u16() == 416 {
        x = ask(1000).await?;
    }
    match x.status().as_u16() {
        206 => x.bytes().await.map(|b| b.len()).map_err(|_| "broken off".into()),
        s => Err(format!("HTTP {s}")),
    }
}

#[tokio::test]
#[ignore = "needs the internet"]
async fn sites_give_real_bytes() {
    let r = LinkResolver::new(qt_net::Http::new().unwrap());
    // Fetched once, not by every site at the same time.
    if r.ytdlp.version().await.is_none() {
        r.ytdlp.update().await.unwrap();
    }
    let run = |(name, url): (&'static str, &'static str)| {
        let r = r.clone();
        async move {
            let t = std::time::Instant::now();
            let f = r.resolve(url, &[]).await;
            let got = match &f.error {
                Some(e) => Err(e.clone()),
                None => bytes(&r, &f).await,
            };
            println!(
                "{} {name}: {} formats, {got:?}, {:.1} s",
                if got.is_ok() { "OK     " } else { "REFUSED" },
                f.options.len(),
                t.elapsed().as_secs_f32()
            );
            (name, got.is_ok_and(|n| n > 0))
        }
    };
    let all: Vec<_> = stream::iter(SITES.map(run)).buffer_unordered(5).collect().await;
    println!("{} of {} sites gave data", all.iter().filter(|a| a.1).count(), all.len());
    assert!(all.iter().filter(|a| a.0.starts_with("YouTube")).all(|a| a.1), "YouTube must work");
}

#[tokio::test]
#[ignore = "needs the internet"]
async fn youtube_pages_can_be_read() {
    let yt = LinkResolver::new(qt_net::Http::new().unwrap()).youtube;
    let channel = "https://www.youtube.com/@BlenderStudio";
    let (search, shorts, music, chan, lists, trend, home, words) = tokio::join!(
        yt.search("blender", SearchFilter::All, None),
        yt.search("cooking", SearchFilter::Shorts, None),
        yt.search("coldplay", SearchFilter::Music, None),
        yt.channel(channel),
        yt.playlist("https://www.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI", None),
        yt.trending(None),
        yt.music_home(),
        yt.suggestions("rust pro"),
    );
    let search = search.unwrap();
    assert!(search.items.len() > 10 && search.next.is_some());
    assert!(!yt.search("blender", SearchFilter::All, search.next.as_deref()).await.unwrap().items.is_empty());
    assert!(!shorts.unwrap().items.is_empty() && !music.unwrap().items.is_empty() && !words.unwrap().is_empty());
    let (c, shelves) = chan.unwrap();
    assert!(c.tabs.len() > 2 && c.banner.is_some() && c.item.subscriber_count > 1000 && !shelves.is_empty());
    assert!(lists.unwrap().videos.items.len() > 50 && trend.unwrap().items.len() > 20 && !home.unwrap().is_empty());
    let page = yt.page("https://www.youtube.com/watch?v=aqz-KE-bpKQ").await.unwrap();
    let comments = yt.comments(page.comments.as_deref().unwrap()).await.unwrap();
    assert!(comments.items.len() > 5 && page.like_count > 0 && !page.related.is_empty());
}
