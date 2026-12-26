//! Words in the user's language: the same files the interface uses, for text that Rust puts together.
use std::cell::RefCell;
use std::collections::HashMap;

const BN: &str = include_str!("../../qt-ui/lang/bn/LC_MESSAGES/qt-ui.po");
/// The interface languages: code and own name.
pub const LANGUAGES: [(&str, &str); 2] = [("en", "English"), ("bn", "বাংলা")];

thread_local! {
    static WORDS: RefCell<HashMap<String, String>> = RefCell::default();
}

fn unquote(l: &str) -> String {
    l.trim()
        .trim_start_matches('"')
        .trim_end_matches('"')
        .replace("\\n", "\n")
        .replace("\\\"", "\"")
        .replace("\\\\", "\\")
}

/// msgid → msgstr. Of a plural only the general form is used here.
pub fn parse(po: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let (mut id, mut text, mut into) = (String::new(), String::new(), 0);
    for l in po.lines().chain(["msgid \"\""]) {
        if let Some(r) = l.strip_prefix("msgid_plural ") {
            id = unquote(r);
            into = 0;
        } else if let Some(r) = l.strip_prefix("msgid ") {
            if !id.is_empty() && !text.is_empty() {
                out.insert(std::mem::take(&mut id), std::mem::take(&mut text));
            }
            (id, text, into) = (unquote(r), String::new(), 1);
        } else if l.starts_with("msgstr") {
            text = l.split_once(' ').map(|(_, r)| unquote(r)).unwrap_or_default();
            into = 2;
        } else if l.starts_with('"') {
            match into {
                1 => id += &unquote(l),
                2 => text += &unquote(l),
                _ => {}
            }
        }
    }
    out
}

pub fn set_language(code: &str) {
    let words = if code == "bn" { parse(BN) } else { HashMap::new() };
    WORDS.with(|w| *w.borrow_mut() = words);
    // Before the first window there is no context yet; the app calls this again after making it.
    if let Err(e) = slint::select_bundled_translation(if code == "bn" { "bn" } else { "" }) {
        log::warn!("language: {e}");
    }
}

pub fn tr(s: &str) -> String {
    WORDS.with(|w| w.borrow().get(s).cloned()).unwrap_or_else(|| s.to_string())
}

/// Texts from other crates with a number in them, as `counted` looks them up.
// words
#[cfg(test)]
const COUNTED: [&str; 23] = [
    "{} views",
    "{} watching",
    "1 minute ago",
    "{} minutes ago",
    "1 hour ago",
    "{} hours ago",
    "1 day ago",
    "{} days ago",
    "1 week ago",
    "{} weeks ago",
    "1 month ago",
    "{} months ago",
    "1 year ago",
    "{} years ago",
    "Upcoming",
    "Fast ({}p)",
    "Standard ({}p)",
    "High quality ({}p)",
    "Full HD ({}p)",
    "Video {}",
    "Photo {}",
    "Quality {}",
    "1 view",
];
/// Translates a text that is already made: "3 days ago" is known as "{} days ago".
pub fn counted(s: &str) -> String {
    let whole = tr(s);
    let Some(from) = s.find(|c: char| c.is_ascii_digit()).filter(|_| whole == s) else { return whole };
    let len = s[from..].find(|c: char| !(c.is_ascii_digit() || ".KMB".contains(c))).unwrap_or(s.len() - from);
    let general = format!("{}{{}}{}", &s[..from], &s[from + len..]);
    let known = WORDS.with(|w| w.borrow().get(&general).cloned());
    known.map_or(whole, |t| t.replacen("{}", &s[from..from + len], 1))
}

/// `{}` in the (translated) text becomes the next value.
pub fn fill(s: &str, values: &[&dyn std::fmt::Display]) -> String {
    let t = tr(s);
    let mut out = String::with_capacity(t.len() + 16);
    let mut parts = t.split("{}");
    out += parts.next().unwrap_or_default();
    for (i, p) in parts.enumerate() {
        out += &values.get(i).map(|v| v.to_string()).unwrap_or_default();
        out += p;
    }
    out
}
macro_rules! t {
    ($s:literal) => { $crate::text::tr($s) };
    ($s:literal, $($v:expr),+) => { $crate::text::fill($s, &[$(&$v),+]) };
}
/// One text for 1, another for every other number: `many!(n, "1 file", "{} files")`.
macro_rules! many {
    ($n:expr, $one:literal, $many:literal) => {
        if $n == 1 { $crate::text::tr($one) } else { $crate::text::fill($many, &[&$n]) }
    };
}
pub(crate) use {many, t};

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_language_file() {
        let w = super::parse(
            "msgid \"\"\nmsgstr \"x\"\n\nmsgid \"Hi {}\"\nmsgstr \"হাই {}\"\n\nmsgid \"a \"\n\"b\"\nmsgstr \"\"\n\"ক\\n\"\n",
        );
        assert_eq!((w["Hi {}"].as_str(), w["a b"].as_str()), ("হাই {}", "ক\n"));
        let bn = super::parse(super::BN);
        assert!(super::COUNTED.iter().all(|t| bn.contains_key(*t)));
        super::WORDS.with(|w| *w.borrow_mut() = bn);
        let days = super::tr("{} days ago").replace("{}", "3");
        assert_ne!(days, "3 days ago");
        assert_eq!(super::counted("3 days ago"), days);
        assert_eq!(super::counted("1.2M views"), super::tr("{} views").replace("{}", "1.2M"));
        assert_eq!(super::counted("My 3 cats"), "My 3 cats");
        assert_eq!(super::fill("{} of {}", &[&1, &"x"]), "1 of x");
    }
}
