//! Kinds of media addresses.
use qt_common::re;

/// A media address seen on a page, with the quality when the page told it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Candidate {
    pub url: String,
    pub label: Option<String>,
    pub height: i32,
    /// The address answers with a list of qualities instead of media.
    pub remote_list: bool,
    pub hls: bool,
}

impl Candidate {
    pub fn hls(url: impl Into<String>) -> Self {
        Self { url: url.into(), hls: true, ..Default::default() }
    }
    pub fn labelled(url: impl Into<String>, label: &str, height: i32) -> Self {
        Self { url: url.into(), label: Some(label.into()), height, ..Default::default() }
    }
}

fn path(u: &str) -> String {
    u.split('?').next().unwrap_or(u).to_lowercase()
}

pub fn is_playlist_url(u: &str) -> bool {
    let p = path(u);
    p.ends_with(".m3u8") || p.ends_with(".m3u") || u.to_lowercase().contains("mpegurl")
}

/// Pieces of a stream, never a whole video by themselves.
pub fn is_segment(u: &str) -> bool {
    let p = path(u);
    p.ends_with(".ts")
        || p.ends_with(".m4s")
        || p.ends_with(".aac") && u.contains("seg")
        || re!(r"[?&](bytestart|byteend|range)=").is_match(u)
        || re!(r"(?i)/seg-?\d+|segment\d+|frag\(?\d+").is_match(&p)
}

/// A site's own interface files (sounds, animations), not the post's media.
pub fn is_site_asset(u: &str) -> bool {
    re!(r"/rsrc\.php/|//static\.(?:cdninstagram\.com|xx\.fbcdn\.net|whatsapp\.net)/").is_match(&u.replace("\\/", "/"))
}

pub fn mime_for(url: &str) -> &'static str {
    let p = path(url);
    match p.rsplit('.').next().unwrap_or("") {
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "3gp" => "video/3gpp",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "video/mp4",
    }
}

pub fn ext_for(mime: &str) -> &'static str {
    match mime {
        "audio/mp4" => "m4a",
        "audio/mpeg" => "mp3",
        "audio/ogg" => "ogg",
        "audio/wav" => "wav",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/quicktime" => "mov",
        "video/3gpp" => "3gp",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "mp4",
    }
}

/// The height a quality label means; 0 when it says none.
pub fn height_of(label: &str) -> i32 {
    let l = label.to_lowercase();
    if l.contains("4k") || l.contains("2160") {
        return 2160;
    }
    match l.as_str() {
        "hd" => 720,
        "sd" => 360,
        _ => re!(r"(\d{3,4})")
            .captures(&l)
            .and_then(|c| c[1].parse().ok())
            .filter(|h| (100..=4320).contains(h))
            .unwrap_or(0),
    }
}

/// The length in an MP4's header (moov → mvhd) within `head`; `None` when it isn't there.
pub fn mp4_duration(head: &[u8]) -> Option<f64> {
    fn u32_at(b: &[u8], at: usize) -> Option<u64> {
        Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?).into())
    }
    fn u64_at(b: &[u8], at: usize) -> Option<u64> {
        Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
    }
    /// The content of the box named `want` among the boxes of `b`.
    fn find<'a>(b: &'a [u8], want: &[u8; 4]) -> Option<&'a [u8]> {
        let mut at = 0usize;
        loop {
            let mut size = u32_at(b, at)?;
            let mut header = 8usize;
            if size == 1 {
                size = u64_at(b, at + 8)?;
                header = 16;
            }
            if size == 0 {
                size = (b.len() - at) as u64;
            }
            if size < header as u64 {
                return None;
            }
            let end = at.checked_add(usize::try_from(size).ok()?)?;
            if b.get(at + 4..at + 8)? == want {
                return b.get(at + header..end.min(b.len()));
            }
            if end >= b.len() {
                return None;
            }
            at = end;
        }
    }
    let v = find(find(head, b"moov")?, b"mvhd")?;
    let (scale, duration) =
        if *v.first()? == 1 { (u32_at(v, 20)?, u64_at(v, 24)?) } else { (u32_at(v, 12)?, u32_at(v, 16)?) };
    (scale > 0 && duration > 0 && duration != 0xFFFF_FFFF).then_some(duration as f64 / scale as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &str, body: &[u8]) -> Vec<u8> {
        let mut v = ((8 + body.len()) as u32).to_be_bytes().to_vec();
        v.extend(kind.bytes());
        v.extend(body);
        v
    }
    fn mvhd(version: u8, scale: u32, duration: u64) -> Vec<u8> {
        let mut v = vec![version, 0, 0, 0];
        if version == 1 {
            v.extend([0; 16]);
            v.extend(scale.to_be_bytes());
            v.extend(duration.to_be_bytes());
        } else {
            v.extend([0; 8]);
            v.extend(scale.to_be_bytes());
            v.extend((duration as u32).to_be_bytes());
        }
        v.extend([0; 80]);
        boxed("mvhd", &v)
    }

    #[test]
    fn length_from_an_mp4_header() {
        let start = boxed("ftyp", b"isom0000");
        let a = [start.clone(), boxed("moov", &mvhd(0, 1000, 96_500)), boxed("mdat", &[0; 32])].concat();
        assert_eq!(mp4_duration(&a), Some(96.5));
        let b = [start, boxed("moov", &mvhd(1, 90_000, 90_000 * 63))].concat();
        assert_eq!(mp4_duration(&b), Some(63.0));
        let late = [&[0, 0x10, 0, 0][..], b"mdat", &[0; 100]].concat();
        for bad in [
            &late[..],
            b"<html>not a video</html>",
            b"",
            &[0, 0, 0, 1, b'm', b'o', b'o', b'v', 255, 255, 255, 255, 255, 255, 255, 255],
        ] {
            assert_eq!(mp4_duration(bad), None);
        }
    }

    #[test]
    fn kinds_of_addresses() {
        assert_eq!(
            (mime_for("https://a/b.m4a?x=1"), ext_for("audio/mpeg"), mime_for("https://a/b")),
            ("audio/mp4", "mp3", "video/mp4")
        );
        assert!(is_site_asset("https://static.cdninstagram.com/rsrc.php/y_/r/a.mp4"));
        assert!(!is_site_asset("https://scontent.cdninstagram.com/o1/v/t16/f2/m69/clip.mp4"));
        assert_eq!((height_of("1080p"), height_of("HD"), height_of("4K"), height_of("x")), (1080, 720, 2160, 0));
    }
}
