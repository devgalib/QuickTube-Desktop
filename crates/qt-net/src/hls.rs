//! HLS (.m3u8) playlists.
use crate::{Error, Http, Result};
use qt_common::re;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub enum Playlist {
    Master(Master),
    Media(Media),
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub audios: Vec<Rendition>,
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Media {
    pub segments: Vec<Segment>,
    pub end_list: bool,
    pub init: Option<Segment>,
    pub media_sequence: u64,
}
impl Media {
    pub fn duration_sec(&self) -> f64 {
        self.segments.iter().map(|s| s.duration_sec).sum()
    }
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Variant {
    pub url: String,
    pub bandwidth: i64,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rendition {
    pub url: String,
    pub group_id: String,
    pub name: Option<String>,
    pub is_default: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub method: String,
    pub url: Option<String>,
    pub iv: Option<[u8; 16]>,
}
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Segment {
    pub url: String,
    pub duration_sec: f64,
    pub byte_range: Option<Range<u64>>,
    pub key: Option<Key>,
    pub sequence: u64,
}

pub fn is_playlist(body: &str) -> bool {
    body.trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U")
}

pub fn parse(body: &str, base: &str) -> Playlist {
    let lines: Vec<&str> = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.iter().any(|l| l.starts_with("#EXT-X-STREAM-INF")) {
        Playlist::Master(master(&lines, base))
    } else {
        Playlist::Media(media(&lines, base))
    }
}

fn attrs(s: &str) -> HashMap<&str, &str> {
    re!(r#"([A-Z0-9-]+)=("[^"]*"|[^,]*)"#)
        .captures_iter(s)
        .filter_map(|c| Some((c.get(1)?.as_str(), c.get(2)?.as_str().trim_matches('"'))))
        .collect()
}

fn resolve(base: &str, r: &str) -> String {
    crate::html::absolute(r, base)
}

fn master(lines: &[&str], base: &str) -> Master {
    let mut out = Master::default();
    let mut pending: Option<Variant> = None;
    for l in lines {
        if let Some(a) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let a = attrs(a);
            let (w, h) = a.get("RESOLUTION").and_then(|r| r.split_once('x')).unwrap_or_default();
            pending = Some(Variant {
                url: String::new(),
                bandwidth: a.get("AVERAGE-BANDWIDTH").or(a.get("BANDWIDTH")).and_then(|b| b.parse().ok()).unwrap_or(0),
                width: w.parse().unwrap_or(0),
                height: h.parse().unwrap_or(0),
                fps: a.get("FRAME-RATE").and_then(|f| f.parse::<f64>().ok()).unwrap_or(0.0).round() as i32,
                codecs: a.get("CODECS").map(|c| c.to_string()),
                audio_group: a.get("AUDIO").map(|c| c.to_string()),
            });
        } else if let Some(a) = l.strip_prefix("#EXT-X-MEDIA:") {
            let a = attrs(a);
            if a.get("TYPE") == Some(&"AUDIO")
                && let Some(u) = a.get("URI")
            {
                out.audios.push(Rendition {
                    url: resolve(base, u),
                    group_id: a.get("GROUP-ID").unwrap_or(&"").to_string(),
                    name: a.get("NAME").map(|n| n.to_string()),
                    is_default: a.get("DEFAULT") == Some(&"YES"),
                });
            }
        } else if !l.starts_with('#')
            && let Some(mut v) = pending.take()
        {
            v.url = resolve(base, l);
            out.variants.push(v);
        }
    }
    out
}

fn media(lines: &[&str], base: &str) -> Media {
    let mut out = Media::default();
    let mut duration = 0.0;
    let mut key: Option<Key> = None;
    let mut range: Option<Range<u64>> = None;
    let mut last_end = 0;
    let mut sequence = 0;
    for l in lines {
        if let Some(v) = l.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            out.media_sequence = v.trim().parse().unwrap_or(0);
            sequence = out.media_sequence;
        } else if let Some(v) = l.strip_prefix("#EXTINF:") {
            duration =
                v.split(',').next().and_then(|d| d.trim().parse().ok()).filter(|d: &f64| d.is_finite()).unwrap_or(0.0);
        } else if let Some(v) = l.strip_prefix("#EXT-X-KEY:") {
            let a = attrs(v);
            let method = a.get("METHOD").copied().unwrap_or("NONE");
            key = (method != "NONE").then(|| Key {
                method: method.into(),
                url: a.get("URI").map(|u| resolve(base, u)),
                iv: a.get("IV").and_then(|h| iv(h)),
            });
        } else if let Some(v) = l.strip_prefix("#EXT-X-MAP:") {
            let a = attrs(v);
            out.init = a.get("URI").map(|u| Segment {
                url: resolve(base, u),
                byte_range: a.get("BYTERANGE").and_then(|r| byte_range(r, 0)),
                ..Default::default()
            });
        } else if let Some(v) = l.strip_prefix("#EXT-X-BYTERANGE:") {
            range = byte_range(v, last_end);
        } else if l.starts_with("#EXT-X-ENDLIST") {
            out.end_list = true;
        } else if !l.starts_with('#') {
            if let Some(r) = &range {
                last_end = r.end;
            }
            out.segments.push(Segment {
                url: resolve(base, l),
                duration_sec: duration,
                byte_range: range.take(),
                key: key.clone(),
                sequence,
            });
            sequence += 1;
            duration = 0.0;
        }
    }
    out
}

/// "length[@offset]".
fn byte_range(v: &str, default_start: u64) -> Option<Range<u64>> {
    let (len, start) = v.split_once('@').unwrap_or((v, ""));
    let start = start.trim().parse().unwrap_or(default_start);
    Some(start..start.checked_add(len.trim().parse().ok()?)?)
}

fn iv(hex: &str) -> Option<[u8; 16]> {
    let h = hex.trim_start_matches("0x").trim_start_matches("0X");
    u128::from_str_radix(h, 16).ok().map(u128::to_be_bytes)
}

impl Http {
    /// Loads a playlist with the same headers (cookies, referer, agent) the page used.
    pub async fn playlist(&self, url: &str, headers: &[(String, String)]) -> Result<Playlist> {
        let r = self.send(url, headers).await?;
        let base = r.url().to_string();
        let body = crate::text(crate::ok(r)?).await?;
        if is_playlist(&body) { Ok(parse(&body, &base)) } else { Err(Error::Bad("Not an HLS playlist".into())) }
    }

    /// A media playlist, going through a master's best variant when needed.
    pub async fn media_playlist(&self, url: &str, headers: &[(String, String)]) -> Result<Media> {
        let mut at = url.to_string();
        for _ in 0..3 {
            match self.playlist(&at, headers).await? {
                Playlist::Media(m) => return Ok(m),
                Playlist::Master(m) => {
                    at = m
                        .variants
                        .into_iter()
                        .max_by_key(|v| v.bandwidth)
                        .ok_or(Error::Bad("Empty playlist".into()))?
                        .url;
                }
            }
        }
        Err(Error::Bad("Too many nested playlists".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_playlist() {
        let body = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"audio/en.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\",AUDIO=\"aud\"\n360p/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720\nhttps://cdn.example.com/720p.m3u8?token=a,b\n";
        let Playlist::Master(m) = parse(body, "https://site.example/hls/master.m3u8") else { panic!() };
        assert_eq!(m.variants.len(), 2);
        assert_eq!(
            (m.variants[0].url.as_str(), m.variants[0].height),
            ("https://site.example/hls/360p/index.m3u8", 360)
        );
        assert_eq!(m.variants[0].audio_group.as_deref(), Some("aud"));
        assert_eq!(m.variants[1].url, "https://cdn.example.com/720p.m3u8?token=a,b");
        assert_eq!(m.audios[0].url, "https://site.example/hls/audio/en.m3u8");
    }

    #[test]
    fn media_with_key_map_and_ranges() {
        let body = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:5\n#EXT-X-MAP:URI=\"init.mp4\"\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x0000000000000000000000000000000A\n#EXTINF:4.0,\n#EXT-X-BYTERANGE:1000@0\nvideo.mp4\n\
            #EXTINF:3.5,\n#EXT-X-BYTERANGE:500\nvideo.mp4\n#EXT-X-ENDLIST\n";
        let Playlist::Media(p) = parse(body, "https://s.example/a/b.m3u8") else { panic!() };
        assert!(p.end_list);
        assert!((p.duration_sec() - 7.5).abs() < 0.001);
        assert_eq!(p.init.unwrap().url, "https://s.example/a/init.mp4");
        assert_eq!(
            (p.segments[0].byte_range.clone(), p.segments[1].byte_range.clone()),
            (Some(0..1000), Some(1000..1500))
        );
        assert_eq!(p.segments[0].sequence, 5);
        let k = p.segments[1].key.clone().unwrap();
        assert_eq!((k.method.as_str(), k.iv.unwrap()[15]), ("AES-128", 10));
    }

    #[test]
    fn broken_values_never_panic() {
        parse(
            "#EXTM3U\n#EXT-X-BYTERANGE:18446744073709551615@9\n#EXTINF:nan,\nx\n#EXT-X-KEY:METHOD=A,IV=0xzz",
            "not a url",
        );
    }
}
