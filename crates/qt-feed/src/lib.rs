//! The YouTube page's own feed ("For you"), made on this computer from the local watch history: nothing is sent anywhere
//! but the usual requests to YouTube. And the newest videos of the followed channels.
use futures_util::StreamExt;
use futures_util::future::join_all;
use qt_common::{re, urls};
use qt_model::{ChannelTab, ItemKind, MediaItem, Page, PlayHistoryEntry, SearchFilter, Subscription};
use qt_net::Result;
use qt_store::Store;
use qt_youtube::YouTube;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

const DAY: f64 = 86_400_000.0;
const SEEDS: usize = 6;
const CHANNELS: usize = 3;
const FOLLOWED: usize = 4;
const WATCHED: f32 = 0.9;

/// The chips above the feed: "For you", "Subscriptions", or one subject and what is searched for it.
pub const CATEGORIES: [(&str, Option<&str>); 13] = [
    ("For you", None),
    ("Subscriptions", None),
    ("Music", Some("new music video")),
    ("Gaming", Some("gaming")),
    ("News", Some("news today")),
    ("Sports", Some("sports highlights")),
    ("Learning", Some("explained")),
    ("Comedy", Some("comedy")),
    ("Tech", Some("tech review")),
    ("Movies", Some("movie trailer")),
    ("Food", Some("recipe")),
    ("Travel", Some("travel vlog")),
    ("Cars", Some("cars review")),
];

pub struct Feed {
    pub youtube: Arc<YouTube>,
    pub store: Arc<Store>,
}

/// What is left to load for one open feed.
#[derive(Debug, Default)]
pub struct More {
    category: usize,
    searches: VecDeque<String>,
    trending: Option<Option<String>>,
    next: Option<String>,
    watched: HashSet<String>,
    seen: HashSet<String>,
}
impl More {
    pub fn is_empty(&self) -> bool {
        self.searches.is_empty() && self.trending.is_none() && self.next.is_none()
    }
}

fn key(url: &str) -> &str {
    urls::youtube_video_id(url).unwrap_or(url)
}
fn is_plain(i: &MediaItem) -> bool {
    i.kind == ItemKind::Video && !i.is_short
}

impl Feed {
    pub async fn load(&self, category: usize) -> Result<(Vec<MediaItem>, More)> {
        let mut more = More { category, ..Default::default() };
        let items = match CATEGORIES.get(category) {
            Some((_, Some(q))) => {
                let p = self.youtube.search(q, SearchFilter::Videos, None).await?;
                more.next = p.next;
                p.items.into_iter().filter(is_plain).collect()
            }
            Some(("Subscriptions", _)) => self.subscriptions(12).await,
            _ => self.for_you(&mut more).await?,
        };
        more.seen.extend(items.iter().map(|i| key(&i.url).to_string()));
        Ok((items, more))
    }

    pub async fn more(&self, more: &mut More) -> Result<Vec<MediaItem>> {
        let found: Vec<MediaItem> = if !more.searches.is_empty() {
            // The remaining topics first, two at a time; then trending, so the feed never runs dry.
            let now: Vec<String> = more.searches.drain(..more.searches.len().min(2)).collect();
            mix(self.searches(&now).await, &more.watched)
        } else if let Some(cursor) = more.trending.take() {
            let p = self.youtube.trending(cursor.as_deref()).await?;
            more.trending = p.next.map(Some);
            p.items
        } else if let (Some(next), Some((_, Some(q)))) = (more.next.take(), CATEGORIES.get(more.category)) {
            let p = self.youtube.search(q, SearchFilter::Videos, Some(&next)).await?;
            more.next = p.next;
            p.items.into_iter().filter(is_plain).collect()
        } else {
            Vec::new()
        };
        Ok(found
            .into_iter()
            .filter(|i| !more.watched.contains(key(&i.url)) && more.seen.insert(key(&i.url).to_string()))
            .collect())
    }

    async fn searches(&self, words: &[String]) -> Vec<Vec<MediaItem>> {
        // Owned words: a borrowed one keeps the whole look-up from moving between threads.
        join_all(words.iter().cloned().map(|w| async move {
            self.youtube.search(&w, SearchFilter::Videos, None).await.map(|p| p.items).unwrap_or_default()
        }))
        .await
    }

    async fn for_you(&self, more: &mut More) -> Result<Vec<MediaItem>> {
        let entries: Vec<PlayHistoryEntry> = self
            .store
            .play_history()
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.page_url().and_then(urls::youtube_video_id).is_some())
            .collect();
        // A few followed channels each time, so the feed changes.
        let mut followed: Vec<String> =
            self.store.subscriptions().unwrap_or_default().into_iter().map(|s| s.url).collect();
        let turn = (qt_model::now_ms() / 60_000) as usize;
        if !followed.is_empty() {
            let n = followed.len();
            followed.rotate_left(turn % n);
        }
        followed.truncate(FOLLOWED);
        if entries.is_empty() && followed.is_empty() {
            return self.trending(more).await;
        }
        more.watched = entries
            .iter()
            .filter(|e| e.progress() > WATCHED)
            .filter_map(|e| Some(key(e.page_url()?).to_string()))
            .collect();
        let seeds = seeds(entries.clone(), qt_model::now_ms(), SEEDS);
        // Related videos of what was watched; their pages also name the channel.
        let links: Vec<String> = seeds.iter().filter_map(|s| s.page_url()).map(str::to_string).collect();
        let pages: Vec<_> = join_all(links.into_iter().map(|u| async move { self.youtube.page(&u).await }))
            .await
            .into_iter()
            .flatten()
            .collect();
        let mut lists: Vec<Vec<MediaItem>> = pages.iter().map(|d| d.related.clone()).collect();
        let mut often: HashMap<&str, usize> = HashMap::new();
        for c in pages.iter().filter_map(|d| d.item.uploader_url.as_deref()) {
            *often.entry(c).or_default() += 1;
        }
        let mut channels: Vec<(&str, usize)> = often.into_iter().collect();
        channels.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let mut channels: Vec<String> = channels.into_iter().take(CHANNELS).map(|c| c.0.to_string()).collect();
        channels.extend(followed);
        let mut once = HashSet::new();
        channels.retain(|c| once.insert(c.clone()));
        let titles: Vec<&str> = entries.iter().map(|e| e.title.as_str()).collect();
        let mut words: VecDeque<String> = topics(&titles, 5).into();
        let first: Vec<String> = words.drain(..words.len().min(2)).collect();
        let uploads = join_all(channels.clone().into_iter().map(|c| async move {
            let l = self.youtube.channel_tab(&c, ChannelTab::Videos, None).await.map(|p| p.items).unwrap_or_default();
            l.into_iter().take(8).collect::<Vec<_>>()
        }));
        let (uploads, found) = tokio::join!(uploads, self.searches(&first));
        lists.extend(uploads);
        lists.extend(found);
        let mixed = mix(lists, &more.watched);
        log::info!("feed: {} seeds, {} channels, {} videos", pages.len(), channels.len(), mixed.len());
        if mixed.is_empty() {
            return self.trending(more).await;
        }
        more.searches = words;
        more.trending = Some(None);
        Ok(mixed)
    }

    async fn trending(&self, more: &mut More) -> Result<Vec<MediaItem>> {
        let p: Page<MediaItem> = self.youtube.trending(None).await?;
        more.trending = p.next.map(Some);
        Ok(p.items)
    }

    async fn uploads(&self, s: &Subscription, count: usize) -> Result<Vec<MediaItem>> {
        let p = self.youtube.channel_tab(&s.url, ChannelTab::Videos, None).await?;
        let named = |mut i: MediaItem| {
            if i.uploader.trim().is_empty() {
                i.uploader = s.name.clone();
            }
            i.uploader_url = i.uploader_url.or_else(|| Some(s.url.clone()));
            i.uploader_avatar = i.uploader_avatar.or_else(|| s.avatar.clone());
            i
        };
        Ok(p.items.into_iter().filter(|i| is_plain(i) && !i.is_live).take(count).map(named).collect())
    }

    /// The newest videos of every followed channel together. A few channels at a time: quick, without a burst of requests.
    pub async fn subscriptions(&self, per_channel: usize) -> Vec<MediaItem> {
        let all = self.store.subscriptions().unwrap_or_default();
        let lists: Vec<_> = futures_util::stream::iter(all)
            .map(|s| async move { self.uploads(&s, per_channel).await.unwrap_or_default() })
            .buffered(4)
            .collect()
            .await;
        newest_first(lists)
    }

    /// Videos published since the last check. The first check of a channel only remembers its newest one.
    pub async fn new_uploads(&self) -> Vec<(Subscription, Vec<MediaItem>)> {
        let all = self.store.subscriptions().unwrap_or_default();
        let checked: Vec<_> = futures_util::stream::iter(all)
            .map(|s| async move {
                let latest = self.uploads(&s, 5).await.ok()?;
                let newest = latest.first()?.url.clone();
                self.store.set_last_video(&s.url, &newest).ok()?;
                let fresh = since(latest, s.last_video.as_deref());
                (!fresh.is_empty()).then_some((s, fresh))
            })
            .buffered(3)
            .collect()
            .await;
        checked.into_iter().flatten().collect()
    }
}

fn since(latest: Vec<MediaItem>, last: Option<&str>) -> Vec<MediaItem> {
    let Some(last) = last else { return Vec::new() };
    latest.into_iter().take_while(|i| i.url != last).collect()
}

/// What to base the feed on: newest count most (half the weight after a day), and a video watched to the end counts about
/// twice one left after a few seconds.
pub fn seeds(mut entries: Vec<PlayHistoryEntry>, now: i64, count: usize) -> Vec<PlayHistoryEntry> {
    let weight =
        |e: &PlayHistoryEntry| (0.5 + f64::from(e.progress())) / (1.0 + (now - e.opened_at).max(0) as f64 / DAY);
    entries.sort_by(|a, b| weight(b).total_cmp(&weight(a)));
    let mut once = HashSet::new();
    entries.retain(|e| once.insert(key(e.page_url().unwrap_or(&e.key)).to_string()));
    entries.truncate(count);
    entries
}

const FILLER: &str = "the a an and or of to in on for with at by from is are was be this that it its my your our you me we i \
    official video music lyrics lyric audio hd 4k full song new feat ft vs part episode ep live remix \
    how what why when who best top most first ever day year years time official_video mv shorts short tiktok";

/// Words that are in at least two watched titles, most frequent first. Hashtags count as words.
pub fn topics(titles: &[&str], count: usize) -> Vec<String> {
    let mut often: HashMap<String, usize> = HashMap::new();
    for t in titles {
        let plain = re!(r"[^\p{L}\p{M}\p{N}#\s]").replace_all(&t.to_lowercase(), " ").into_owned();
        let words: HashSet<&str> = plain.split_whitespace().map(|w| w.trim_start_matches('#')).collect();
        for w in words {
            if w.chars().count() >= 3
                && w.chars().any(char::is_alphabetic)
                && !FILLER.split_whitespace().any(|f| f == w)
            {
                *often.entry(w.to_string()).or_default() += 1;
            }
        }
    }
    let mut l: Vec<_> = often.into_iter().filter(|(_, n)| *n >= 2).collect();
    l.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    l.into_iter().take(count).map(|(w, _)| w).collect()
}

/// Takes from each list in turn, so no source fills the screen; each video once, without watched ones, Shorts and live.
pub fn mix(lists: Vec<Vec<MediaItem>>, watched: &HashSet<String>) -> Vec<MediaItem> {
    let mut seen = HashSet::new();
    let mut lists: Vec<_> = lists.into_iter().map(|l| l.into_iter().filter(|i| is_plain(i) && !i.is_live)).collect();
    let mut out = Vec::new();
    loop {
        let round: Vec<MediaItem> = lists.iter_mut().filter_map(Iterator::next).collect();
        if round.is_empty() {
            return out;
        }
        out.extend(
            round.into_iter().filter(|i| !watched.contains(key(&i.url)) && seen.insert(key(&i.url).to_string())),
        );
    }
}

/// All channels' videos, newest first; those without a date keep their channel's order at the end.
pub fn newest_first(lists: Vec<Vec<MediaItem>>) -> Vec<MediaItem> {
    let mut once = HashSet::new();
    let mut l: Vec<MediaItem> = lists.into_iter().flatten().filter(|i| once.insert(i.url.clone())).collect();
    l.sort_by_key(|i| std::cmp::Reverse(i.published_at));
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    const D: i64 = 86_400_000;
    fn entry(id: &str, age_days: f64, progress: f64) -> PlayHistoryEntry {
        PlayHistoryEntry {
            key: format!("web:https://www.youtube.com/watch?v={id}"),
            title: id.into(),
            position_ms: (progress * 1000.0) as i64,
            duration_ms: 1000,
            opened_at: 10 * D - (age_days * D as f64) as i64,
            ..Default::default()
        }
    }
    fn video(id: &str) -> MediaItem {
        MediaItem { url: format!("https://www.youtube.com/watch?v={id}"), title: id.into(), ..Default::default() }
    }
    fn titles(l: &[MediaItem]) -> Vec<&str> {
        l.iter().map(|i| i.title.as_str()).collect()
    }

    #[test]
    fn recent_and_finished_videos_lead() {
        let l = vec![
            entry("old-done-12", 5.0, 1.0),
            entry("new-start-1", 0.0, 0.05),
            entry("new-done-12", 0.1, 1.0),
            entry("new-done-12", 3.0, 1.0),
        ];
        let s = seeds(l, 10 * D, 2);
        assert_eq!(s.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["new-done-12", "new-start-1"]);
    }
    #[test]
    fn topics_are_words_that_repeat() {
        let t = [
            "Pomeranian puppy first bath #pomeranian",
            "My Pomeranian meets a cat",
            "iPhone 17 review",
            "iPhone 17 vs Galaxy camera",
            "Ed Sheeran - Perfect (Official Music Video)",
            "Cooking pasta",
        ];
        assert_eq!(topics(&t, 5), ["iphone", "pomeranian"]);
        assert_eq!(topics(&["রান্নার ভিডিও ১", "সহজ রান্নার রেসিপি"], 5), ["রান্নার"]);
    }
    #[test]
    fn mixing_takes_turns_and_drops_watched_repeated_and_short_ones() {
        let short = MediaItem { is_short: true, ..video("bbbbbbbbbb1") };
        let a = vec![video("aaaaaaaaaa1"), video("aaaaaaaaaa2"), video("watchedvid1")];
        let out = mix(
            vec![a, vec![short, video("aaaaaaaaaa1"), video("bbbbbbbbbb2")]],
            &HashSet::from(["watchedvid1".into()]),
        );
        assert_eq!(titles(&out), ["aaaaaaaaaa1", "aaaaaaaaaa2", "bbbbbbbbbb2"]);
    }
    #[test]
    fn only_videos_after_the_last_seen_one_are_new() {
        let l = || vec![video("c"), video("b"), video("a")];
        assert!(since(l(), None).is_empty());
        assert_eq!(titles(&since(l(), Some(&video("a").url))), ["c", "b"]);
        assert!(since(l(), Some(&video("c").url)).is_empty());
    }
    #[test]
    fn followed_channels_newest_first() {
        let at = |id: &str, t| MediaItem { published_at: t, ..video(id) };
        assert_eq!(
            titles(&newest_first(vec![vec![at("x", 5), at("y", 0)], vec![at("z", 9), at("x", 5)]])),
            ["z", "x", "y"]
        );
    }
}
