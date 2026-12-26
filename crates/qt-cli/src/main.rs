//! Tries the engine from a terminal: `qt-cli search|suggest|trending|music|video|comments|channel|playlist|resolve|list|check …`.
use qt_common::format;
use qt_extract::{LinkResolver, profiles, sponsor};
use qt_model::*;
use std::time::Instant;

type Fail = Box<dyn std::error::Error>;

fn show(items: &[MediaItem]) {
    for i in items {
        let d = if i.duration_sec >= 0 { format::duration(i.duration_sec) } else { "-".into() };
        println!(
            "  {:?} {} | {} | {} | {d} | views {} | {} | n {} subs {}{}{}",
            i.kind,
            i.url,
            i.title,
            i.uploader,
            i.view_count,
            i.upload_date.as_deref().unwrap_or("-"),
            i.stream_count,
            i.subscriber_count,
            if i.is_live { " LIVE" } else { "" },
            if i.is_short { " SHORT" } else { "" }
        );
    }
}

fn filter(name: &str) -> SearchFilter {
    match name {
        "videos" => SearchFilter::Videos,
        "shorts" => SearchFilter::Shorts,
        "playlists" => SearchFilter::Playlists,
        "channels" => SearchFilter::Channels,
        "music" => SearchFilter::Music,
        "artists" => SearchFilter::MusicArtists,
        _ => SearchFilter::All,
    }
}

#[tokio::main]
async fn main() -> Result<(), Fail> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or_default();
    let r = LinkResolver::new(qt_net::Http::new()?);
    let yt = &r.youtube;
    let t = Instant::now();
    match arg(0) {
        "search" => {
            let mut p = yt.search(arg(1), filter(arg(2)), None).await?;
            show(&p.items);
            if let Some(n) = p.next.take() {
                let more = yt.search(arg(1), filter(arg(2)), Some(&n)).await?;
                println!("page 2: {} more, goes on: {}", more.items.len(), more.next.is_some());
            }
        }
        "suggest" => println!("{:?}", yt.suggestions(arg(1)).await?),
        "trending" => {
            yt.set_country(arg(1));
            show(&yt.trending(None).await?.items);
        }
        "music" => {
            yt.set_country(arg(1));
            for s in yt.music_home().await? {
                println!("# {}", s.title);
                show(&s.items);
            }
        }
        "video" => {
            let d = yt.details(arg(1)).await?;
            show(std::slice::from_ref(&d.item));
            println!(
                "likes {} subs {} date {:?} stream error {:?}",
                d.like_count, d.subscriber_count, d.upload_date, d.stream_error
            );
            println!(
                "related {} subtitles {} languages {} chapters {}",
                d.related.len(),
                d.subtitles.len(),
                d.audio_languages.len(),
                d.chapters.len()
            );
            d.chapters.iter().take(5).for_each(|c| println!("  chapter {} {}", format::clip_time(c.start_ms), c.title));
            d.audio_languages.iter().take(5).for_each(|c| println!("  language {} {}", c.language, c.label));
            d.options.iter().for_each(option);
            show(&d.related[..d.related.len().min(4)]);
            println!(
                "skip: {:?}",
                sponsor::segments(&r.http, qt_common::urls::youtube_video_id(arg(1)).unwrap_or_default()).await
            );
        }
        "comments" => {
            let d = yt.details(arg(1)).await?;
            let p = yt.comments(d.comments.as_deref().ok_or("no comments")?).await?;
            for c in p.items.iter().take(5) {
                println!(
                    "  {} ({} likes, {} replies, {:?}): {}",
                    c.author, c.like_count, c.reply_count, c.date, c.text
                );
            }
            if let Some(n) = p.items.iter().find_map(|c| c.replies.as_ref()) {
                println!("replies: {}", yt.comments(n).await?.items.len());
            }
            if let Some(n) = &p.next {
                println!("page 2: {}", yt.comments(n).await?.items.len());
            }
        }
        "channel" => {
            let (d, shelves) = yt.channel(arg(1)).await?;
            show(std::slice::from_ref(&d.item));
            println!("banner {} tabs {:?} about {:?}", d.banner.is_some(), d.tabs, d.description.map(|x| x.len()));
            show(&d.videos.items[..d.videos.items.len().min(3)]);
            shelves.iter().for_each(|s| println!("# {} ({})", s.title, s.items.len()));
            for tab in d.tabs {
                let p = yt.channel_tab(arg(1), tab, None).await?;
                print!("{tab:?}: {} items", p.items.len());
                if let Some(n) = &p.next {
                    print!(", page 2: {}", yt.channel_tab(arg(1), tab, Some(n)).await?.items.len());
                }
                println!();
                show(&p.items[..p.items.len().min(1)]);
            }
        }
        "playlist" => {
            let p = yt.playlist(arg(1), None).await?;
            show(std::slice::from_ref(&p.item));
            show(&p.videos.items[..p.videos.items.len().min(3)]);
            println!("{} videos", p.videos.items.len());
            if let Some(n) = &p.videos.next {
                println!("page 2: {}", yt.playlist(arg(1), Some(n)).await?.videos.items.len());
            }
        }
        "resolve" => {
            let f = r.resolve(arg(1), &[]).await;
            println!(
                "{} | {}s | picture {} | items {} | error {:?}",
                f.title,
                f.duration_sec,
                f.thumbnail.is_some(),
                f.items,
                f.error
            );
            f.options.iter().for_each(option);
            println!("{}", f.report.join("\n"));
            // One range from the middle of the first and the last choice: do they really give data?
            for o in [f.options.first(), f.options.last()]
                .into_iter()
                .flatten()
                .filter(|o| o.protocol == StreamProtocol::Http)
            {
                let mut h = f.headers.clone();
                h.push(("Range".into(), "bytes=1000-65535".into()));
                match r.http.send(&o.url, &h).await {
                    Ok(x) => println!(
                        "bytes of {}: HTTP {} {}",
                        o.id,
                        x.status().as_u16(),
                        x.bytes().await.map_or(0, |b| b.len())
                    ),
                    Err(e) => println!("bytes of {}: {e}", o.id),
                }
            }
        }
        "list" => {
            if let Some(p) = profiles::parse(arg(1))
                && p.site == profiles::Site::Facebook
            {
                qt_extract::facebook::list(&r.http, &p, None, 20)
                    .await
                    .iter()
                    .for_each(|e| println!("  {} {}", e.url, e.thumbnail.is_some()));
            } else {
                let (title, l) = r.ytdlp.list(arg(1), None, 20).await?;
                println!("{title:?}");
                show(&l);
            }
        }
        "ytdlp" => println!("{:?} / js {:?}", r.ytdlp.update().await, qt_extract::ytdlp::js_runtime()),
        "download" => {
            // The real queue; "arg 2" is a format's id or a quality like P720, MP3, BEST. "arg 3" = seconds "from-to".
            let f = r.resolve(arg(1), &[]).await;
            let options = qt_download::choices::with_mp3(f.options.clone(), f.duration_sec);
            let o = options
                .iter()
                .find(|o| o.id == arg(2))
                .or_else(|| qt_download::choices::default_choice(&options, arg(2)));
            let o = o.ok_or_else(|| f.error.clone().unwrap_or("no formats".into()))?;
            let about = qt_download::choices::Source {
                title: f.title,
                page_url: Some(f.page_url),
                thumbnail: f.thumbnail,
                duration_sec: f.duration_sec,
                headers: f.headers,
            };
            let mut want = qt_download::choices::request(o, &about);
            if let Some((a, b)) = arg(3).split_once('-') {
                want = qt_download::choices::cut(want, a.parse::<i64>()? * 1000, b.parse::<i64>()? * 1000);
            }
            let store = qt_store::Store::open(&qt_common::dirs::data().join("cli.db"))?;
            let settings = qt_store::SettingsStore::open(&qt_common::dirs::data().join("cli-settings.json"));
            let http = r.http.clone();
            let e = qt_download::Engine::start(store, settings, http, std::sync::Arc::new(r), Default::default())?;
            let mut ends = e.finished();
            let id = e.enqueue(&want)?;
            while ends.recv().await? != id {}
            let d = e.store().download(id)?.ok_or("gone")?;
            println!("{} {} {:?} {:?} {} bytes\n{}", o.id, o.title, d.status, d.error, d.total_bytes, d.file_path);
        }
        _ => {
            println!(
                "qt-cli search|suggest|trending|music|video|comments|channel|playlist|resolve|list|ytdlp|download …"
            )
        }
    }
    println!("{} ms", t.elapsed().as_millis());
    Ok(())
}

fn option(o: &DownloadOption) {
    println!(
        "  {:8} {:?} {} | {} {} {}fps | {} | sound apart {}",
        o.id,
        o.kind,
        o.title,
        o.ext,
        o.codec,
        o.fps,
        format::bytes(o.total_size()),
        o.audio_url.is_some()
    );
}
