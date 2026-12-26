//! Captions saved next to a video, as SubRip (.srt): the format every player reads.
use qt_common::re;
use qt_model::SubtitleTrack;
use qt_net::html::decode_entities;

#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

fn lang(t: &SubtitleTrack) -> String {
    t.language.split('-').next().unwrap_or_default().to_lowercase()
}

/// The tracks worth saving, one per language and at most `max`: the user's language and English (people's own captions
/// before automatic ones), then other own captions; automatic ones in another language only when there is nothing else.
pub fn pick<'a>(tracks: &'a [SubtitleTrack], user: &str, max: usize) -> Vec<&'a SubtitleTrack> {
    let user = user.split(['-', '_']).next().unwrap_or("en").to_lowercase();
    let (auto, own): (Vec<_>, Vec<_>) = tracks.iter().partition(|t| t.auto_generated);
    let find = |l: &[&'a SubtitleTrack], w: &str| l.iter().find(|t| lang(t) == w).copied();
    let wanted = [user.as_str(), "en"].into_iter().filter_map(|w| find(&own, w).or_else(|| find(&auto, w)));
    let mut out: Vec<&SubtitleTrack> = Vec::new();
    for t in wanted.chain(own.iter().copied()) {
        if out.len() < max && !out.iter().any(|o| lang(o) == lang(t)) {
            out.push(t);
        }
    }
    if out.is_empty() { auto.first().copied().into_iter().collect() } else { out }
}

/// "Title(720p).mp4" + "en" → "Title(720p).en.srt": players find it by name.
pub fn name_for(video: &str, language: &str) -> String {
    let stem = video.rsplit_once('.').map_or(video, |x| x.0);
    let tag: String = language.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("{stem}.{tag}.srt")
}

/// WebVTT → captions without styles. YouTube's automatic captions repeat the last line in every cue and add 10 ms
/// filler cues: they become one clean line per cue.
pub fn cues(vtt: &str) -> Vec<Cue> {
    let timing = re!(r"^\s*((?:\d+:)?\d{1,2}:\d{2}\.\d{3})\s+-->\s+((?:\d+:)?\d{1,2}:\d{2}\.\d{3})");
    let vtt = vtt.replace("\r\n", "\n");
    let mut out = Vec::new();
    let mut previous: Vec<String> = Vec::new();
    for block in re!(r"\n\s*\n").split(&vtt) {
        let mut lines = block.lines();
        let Some(t) = lines.by_ref().find_map(|l| timing.captures(l)) else { continue };
        let text: Vec<String> = lines
            .map(|l| decode_entities(&re!(r"<[^>]*>").replace_all(l, "")).replace('\u{a0}', " ").trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if text.is_empty() {
            continue;
        }
        let (start_ms, end_ms) = (ms(&t[1]), ms(&t[2]));
        if end_ms - start_ms < 50 {
            previous = text;
            continue;
        }
        // A cue that starts with the last cue's text only adds its new line.
        let known = text.iter().take_while(|l| previous.contains(l)).count();
        let fresh = if known < text.len() {
            &text[known..]
        } else if text == previous {
            &[]
        } else {
            &text[..]
        };
        if !fresh.is_empty() {
            out.push(Cue { start_ms, end_ms, text: fresh.join("\n") });
        }
        previous = text;
    }
    out
}

pub fn srt(cues: &[Cue]) -> String {
    let time =
        |ms: i64| format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    cues.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n\n", i + 1, time(c.start_ms), time(c.end_ms), c.text))
        .collect()
}

fn ms(t: &str) -> i64 {
    let (whole, milli) = t.split_once('.').unwrap_or((t, "0"));
    whole.split(':').fold(0i64, |a, p| a.saturating_mul(60).saturating_add(p.parse().unwrap_or(0))).saturating_mul(1000)
        + milli.parse::<i64>().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_captions_become_srt() {
        let vtt = "WEBVTT\nKind: captions\nLanguage: en\n\n00:00:01.126 --> 00:00:03.879 align:start position:0%\n[RINGING]\n\n01:02:03.000 --> 01:02:04.500\n<i>Hello</i> &amp; welcome\nsecond line\n";
        assert_eq!(
            srt(&cues(vtt)),
            "1\n00:00:01,126 --> 00:00:03,879\n[RINGING]\n\n2\n01:02:03,000 --> 01:02:04,500\nHello & welcome\nsecond line\n\n"
        );
    }

    #[test]
    fn auto_captions_lose_their_repeats_and_fillers() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:03.000 align:start position:0%\nthe<00:00:01.500><c> club</c>\n\n00:00:03.000 --> 00:00:03.010 align:start position:0%\nthe club\n\n00:00:03.010 --> 00:00:05.000 align:start position:0%\nthe club\nisn't<00:00:03.500><c> the best</c>\n";
        assert_eq!(
            srt(&cues(vtt)),
            "1\n00:00:01,000 --> 00:00:03,000\nthe club\n\n2\n00:00:03,010 --> 00:00:05,000\nisn't the best\n\n"
        );
    }

    fn t(l: &str, auto: bool) -> SubtitleTrack {
        SubtitleTrack { language: l.into(), label: l.into(), url: format!("u/{l}/{auto}"), auto_generated: auto }
    }
    fn names(l: &[SubtitleTrack], max: usize) -> Vec<(&str, bool)> {
        pick(l, "bn", max).into_iter().map(|t| (t.language.as_str(), t.auto_generated)).collect()
    }

    #[test]
    fn the_best_track_comes_first() {
        assert_eq!(names(&[t("en", false), t("bn", false), t("bn", true)], 1), [("bn", false)]);
        assert_eq!(names(&[t("hi", false), t("en-GB", false)], 1), [("en-GB", false)]);
        assert_eq!(names(&[t("en", true), t("fr", true)], 1), [("en", true)]);
        assert_eq!(name_for("Song(720p).mp4", "en"), "Song(720p).en.srt");
    }

    #[test]
    fn up_to_three_languages_are_saved() {
        assert_eq!(
            names(&[t("fr", false), t("en", false), t("de", false), t("bn", true), t("en", true)], 3),
            [("bn", true), ("en", false), ("fr", false)]
        );
        assert_eq!(names(&[t("hi", true), t("ta", true)], 3), [("hi", true)]);
        assert!(names(&[], 3).is_empty());
    }
}
