//! Title, artist, cover and QuickTube's own description inside finished files, so music players show them.
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag};
use qt_common::branding;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: Option<String>,
    /// A JPEG.
    pub cover: Option<Vec<u8>>,
}

/// "Artist - Song", as most music uploads are named, becomes both; else the title and the channel's name.
pub fn from_title(title: &str, uploader: Option<&str>, cover: Option<Vec<u8>>) -> Tags {
    let split = [" - ", " – ", " — "].iter().filter_map(|s| title.split_once(s)).min_by_key(|x| x.0.len());
    match split.map(|(a, b)| (a.trim(), b.trim())) {
        Some((a, b)) if !a.is_empty() && !b.is_empty() && a.chars().count() <= 60 => {
            Tags { title: b.into(), artist: Some(a.into()), cover }
        }
        _ => Tags { title: title.into(), artist: uploader.filter(|u| !u.trim().is_empty()).map(Into::into), cover },
    }
}

/// Whether the file was tagged. The picture and the sound are never touched.
pub fn write(file: &Path, t: &Tags) -> bool {
    let done = (|| {
        // By content: a .ogg can hold Opus or Vorbis.
        let mut f = lofty::probe::Probe::open(file).ok()?.guess_file_type().ok()?.read().ok()?;
        let kind = f.primary_tag_type();
        let mut tag = Tag::new(kind);
        tag.set_title(t.title.clone());
        if let Some(a) = &t.artist {
            tag.set_artist(a.clone());
        }
        tag.set_comment(branding::DESCRIPTION.into());
        tag.insert_text(ItemKey::EncoderSoftware, branding::ENCODER.into());
        tag.insert_text(ItemKey::Publisher, branding::DOMAIN.into());
        if let Some(c) = &t.cover {
            tag.push_picture(
                Picture::unchecked(c.clone()).pic_type(PictureType::CoverFront).mime_type(MimeType::Jpeg).build(),
            );
        }
        f.clear();
        f.insert_tag(tag);
        f.save_to_path(file, WriteOptions::default()).ok()
    })();
    if done.is_none() {
        log::info!("file not tagged");
    }
    done.is_some()
}

/// Any picture as a JPEG small enough to put into a file.
pub fn cover(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let img = if img.width() > 1280 || img.height() > 1280 { img.thumbnail(1280, 1280) } else { img };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&img.to_rgb8()).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn artist_and_song_come_from_the_title() {
        let t = |a: &str, u: Option<&str>| {
            let t = from_title(a, u, None);
            (t.title, t.artist)
        };
        assert_eq!(t("Arijit Singh - Tum Hi Ho", None), ("Tum Hi Ho".into(), Some("Arijit Singh".into())));
        assert_eq!(
            t("Lofi beats to study to", Some("Lofi Girl")),
            ("Lofi beats to study to".into(), Some("Lofi Girl".into()))
        );
        assert_eq!(t("Just a title", None).1, None);
    }
    /// Every sample must still be where the file's index says, with the index before the data as ffmpeg leaves it.
    #[test]
    fn a_tagged_video_still_plays() {
        let dir = tempfile::tempdir().unwrap();
        let from = std::env::var("QT_TAG_FILE").ok();
        let file = dir.path().join("a.mp4");
        let ff = |a: &[&str]| {
            let o =
                std::process::Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y"]).args(a).output().unwrap();
            String::from_utf8_lossy(&o.stderr).into_owned()
        };
        let f = file.to_str().unwrap();
        let input: Vec<&str> = match &from {
            Some(x) => vec!["-i", x, "-c", "copy"],
            None => vec![
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=640x360:d=40",
                "-f",
                "lavfi",
                "-i",
                "sine=d=40",
                "-c:v",
                "mpeg4",
                "-b:v",
                "3M",
                "-c:a",
                "aac",
            ],
        };
        assert_eq!(ff(&[&input[..], &["-movflags", "+faststart", f]].concat()), "");
        assert_eq!(ff(&["-i", f, "-f", "null", "-"]), "", "before");
        assert!(write(&file, &Tags { title: "A title".into(), artist: Some("Somebody".into()), cover: None }));
        assert_eq!(ff(&["-i", f, "-f", "null", "-"]).lines().take(2).collect::<Vec<_>>(), [""; 0], "after");
    }
    #[test]
    fn covers_become_small_jpegs() {
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(2000, 1000)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let c = cover(&png).unwrap();
        let i = image::load_from_memory(&c).unwrap();
        assert_eq!((&c[..2], i.width(), i.height()), (&[0xff, 0xd8][..], 1280, 640));
        assert!(cover(b"<html>").is_none());
    }
}
