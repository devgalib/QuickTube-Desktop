//! Numbers and times as people read them.
use crate::re;

pub fn bytes(n: i64) -> String {
    if n < 0 {
        return "--".into();
    }
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit < 3 {
        v /= 1024.0;
        unit += 1;
    }
    format!("{v:.1} {}B", ["K", "M", "G", "T"][unit])
}

pub fn speed(bps: i64) -> String {
    if bps <= 0 { "0 KB/s".into() } else { format!("{}/s", bytes(bps)) }
}

/// "03:33", "1:00:21"; empty when unknown.
pub fn duration(sec: i64) -> String {
    if sec < 0 {
        return String::new();
    }
    let (h, m, s) = (sec / 3600, sec % 3600 / 60, sec % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

pub fn count(n: i64) -> String {
    let short = |v: f64, unit: &str| {
        let t = if v >= 100.0 { format!("{}", v as i64) } else { format!("{v:.1}") };
        format!("{}{unit}", t.strip_suffix(".0").unwrap_or(&t))
    };
    match n {
        ..0 => String::new(),
        0..1_000 => n.to_string(),
        1_000..1_000_000 => short(n as f64 / 1e3, "K"),
        1_000_000..1_000_000_000 => short(n as f64 / 1e6, "M"),
        _ => short(n as f64 / 1e9, "B"),
    }
}

/// "1.2M views", or "8.7K watching" for a live stream.
pub fn views(n: i64, live: bool) -> String {
    if n < 0 { String::new() } else { format!("{} {}", count(n), if live { "watching" } else { "views" }) }
}

/// "3 days ago" → about when (epoch ms); 0 when it isn't such a text.
pub fn published_at(text: &str, now: i64) -> i64 {
    let Some(m) = re!(r"(?i)(\d+)\s*(second|minute|hour|day|week|month|year)s?\s+ago").captures(text) else {
        return 0;
    };
    let n: i64 = m[1].parse().unwrap_or(0);
    let day = 86_400_000;
    let unit = match m[2].to_lowercase().as_str() {
        "second" => 1_000,
        "minute" => 60_000,
        "hour" => 3_600_000,
        "day" => day,
        "week" => 7 * day,
        "month" => 30 * day,
        _ => 365 * day,
    };
    now - n.saturating_mul(unit)
}

/// How long ago `then` was, in words.
pub fn ago(then: i64, now: i64) -> String {
    let min = (now - then) / 60_000;
    let (hours, days) = (min / 60, min / 1440);
    let p = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match () {
        _ if now < then => "Upcoming".into(),
        _ if min < 60 => p(min.max(1), "minute"),
        _ if hours < 24 => p(hours, "hour"),
        _ if days < 7 => p(days, "day"),
        _ if days < 30 => p(days / 7, "week"),
        _ if days < 365 => p(days / 30, "month"),
        _ => p(days / 365, "year"),
    }
}

/// "1:23" / "1:02:03", for cuts.
pub fn clip_time(ms: i64) -> String {
    let t = ms.max(0) / 1000;
    let (h, m, s) = (t / 3600, t % 3600 / 60, t % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// "83", "1:23", "1:02:03" → milliseconds.
pub fn parse_clip_time(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.trim().split([':', '.']).map(str::trim).collect();
    if parts.len() > 3 {
        return None;
    }
    let mut total = 0i64;
    for p in parts {
        if p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        total = total * 60 + p.parse::<i64>().ok()?;
    }
    Some(total * 1000)
}

/// What people call a picture of this size: a vertical video goes by its short side, a very wide one by the height
/// it would have as 16:9 (2560×1072 is "1440p"), and odd heights by the usual one beside them.
pub fn picture_height(width: i32, height: i32) -> i32 {
    let (short, long) = (width.min(height), width.max(height));
    if short <= 0 {
        return height.max(width).max(0);
    }
    let h = short.max(long * 9 / 16);
    const USUAL: [i32; 9] = [144, 240, 360, 480, 720, 1080, 1440, 2160, 4320];
    USUAL.into_iter().find(|u| (u - h).abs() * 25 <= *u).unwrap_or(h)
}

#[cfg(test)]
mod tests {
    use super::*;
    const DAY: i64 = 86_400_000;

    #[test]
    fn pictures_have_their_usual_names() {
        let l = [(1920, 1080), (1080, 1920), (2560, 1072), (1920, 804), (480, 360), (640, 358), (0, 720), (500, 500)];
        assert_eq!(l.map(|(w, h)| picture_height(w, h)), [1080, 1080, 1440, 1080, 360, 360, 720, 500]);
    }

    #[test]
    fn formatting() {
        assert_eq!(bytes(1024), "1.0 KB");
        assert_eq!(bytes(600_309_760), "572.5 MB");
        assert_eq!(bytes(-1), "--");
        assert_eq!(duration(213), "03:33");
        assert_eq!(duration(3621), "1:00:21");
        assert_eq!(count(1_800_000_000), "1.8B");
        assert_eq!(count(440_000), "440K");
        assert_eq!(views(8_700, true), "8.7K watching");
        assert_eq!(views(1_200_000, false), "1.2M views");
    }

    #[test]
    fn relative_times() {
        assert_eq!(published_at("Streamed 3 hours ago", 1_000_000), 1_000_000 - 3 * 3_600_000);
        assert_eq!(published_at("2 weeks ago", 10 * DAY), 10 * DAY - 14 * DAY);
        assert_eq!(published_at("Premieres tomorrow", 5), 0);
        assert_eq!(ago(0, 400 * DAY), "1 year ago");
        assert_eq!(ago(0, 15 * DAY), "2 weeks ago");
        assert_eq!(ago(10, 0), "Upcoming");
    }

    #[test]
    fn clip_times() {
        assert_eq!(parse_clip_time("83"), Some(83_000));
        assert_eq!(parse_clip_time("1:23"), Some(83_000));
        assert_eq!(parse_clip_time("1:02:03"), Some(3_723_000));
        for bad in ["", "a", "1:", "1:2:3:4", "-5", "99999"] {
            assert_eq!(parse_clip_time(bad), None, "{bad}");
        }
        assert_eq!(clip_time(3_723_000), "1:02:03");
        assert_eq!(clip_time(83_000), "1:23");
    }
}
