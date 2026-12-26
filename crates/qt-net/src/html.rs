//! Reading values out of pages without building a document tree.
use qt_common::re;
use regex::Regex;

/// JSON and HTML escapes of an address found inside a page.
pub fn unescape(s: &str) -> String {
    let s = s.replace("\\/", "/");
    let s = re!(r"\\u([0-9a-fA-F]{4})").replace_all(&s, |c: &regex::Captures| {
        u32::from_str_radix(&c[1], 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default()
    });
    s.replace("&amp;", "&")
}

/// HTML entities, numeric ones included (Facebook writes Bengali and emoji that way).
pub fn decode_entities(s: &str) -> String {
    re!(r"&(#[xX][0-9a-fA-F]+|#\d+|amp|quot|lt|gt|apos|nbsp);")
        .replace_all(s, |c: &regex::Captures| match &c[1] {
            "amp" => "&".to_string(),
            "quot" => "\"".into(),
            "lt" => "<".into(),
            "gt" => ">".into(),
            "apos" => "'".into(),
            "nbsp" => " ".into(),
            n => {
                let n = &n[1..];
                let code = match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16),
                    None => n.parse(),
                };
                code.ok().and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_string())
            }
        })
        .into_owned()
}

/// Text of a small HTML fragment: line breaks kept, tags dropped.
pub fn plain(s: &str) -> String {
    let s = re!(r"(?i)<br\s*/?>").replace_all(s, "\n");
    decode_entities(&re!(r"<[^>]+>").replace_all(&s, ""))
}

/// `<meta property="…" content="…">` in either attribute order.
pub fn meta(html: &str, prop: &str) -> Option<String> {
    let p = regex::escape(prop);
    let find = |pat: String| {
        let c = Regex::new(&pat).ok()?.captures(html)?;
        c.get(1).or(c.get(2)).map(|m| m.as_str().to_string())
    };
    let value = r#"content=(?:"([^"]*)"|'([^']*)')"#;
    find(format!(r#"(?i)<meta[^>]+(?:property|name)=["']{p}["'][^>]+{value}"#))
        .or_else(|| find(format!(r#"(?i)<meta[^>]+{value}[^>]+(?:property|name)=["']{p}["']"#)))
        .map(|v| decode_entities(&v))
        .filter(|v| !v.trim().is_empty())
}

/// The first `"key": "value"` in the page, still escaped.
pub fn json_string<'a>(html: &'a str, key: &str) -> Option<&'a str> {
    let r = Regex::new(&format!(r#""{}"\s*:\s*"((?:[^"\\]|\\.)+)""#, regex::escape(key))).ok()?;
    r.captures(html).and_then(|c| c.get(1)).map(|m| m.as_str())
}

/// The contents of a JSON string literal → the text it stands for.
pub fn json_unquote(s: &str) -> Option<String> {
    serde_json::from_str(&format!("\"{s}\"")).ok()
}

pub fn title(html: &str) -> Option<String> {
    let t = re!(r"(?i)<title[^>]*>([^<]*)</title>").captures(html)?;
    Some(decode_entities(t[1].trim())).filter(|t| !t.is_empty())
}

/// The JSON array or object that starts at `start`, with strings respected.
pub fn balanced(s: &str, start: usize) -> Option<&str> {
    let b = s.as_bytes();
    let open = *b.get(start)?;
    let close = match open {
        b'[' => b']',
        b'{' => b'}',
        _ => return None,
    };
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (i, &c) in b.iter().enumerate().skip(start).take(2_000_000) {
        if in_str {
            match c {
                _ if esc => esc = false,
                b'\\' => esc = true,
                b'"' => in_str = false,
                _ => {}
            }
        } else if c == b'"' {
            in_str = true;
        } else if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return s.get(start..=i);
            }
        }
    }
    None
}

/// `u` seen on the page `base`, as a full address.
pub fn absolute(u: &str, base: &str) -> String {
    match url::Url::parse(base).and_then(|b| b.join(u)) {
        Ok(x) => x.into(),
        Err(_) => u.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_from_pages() {
        let h = r#"<meta content='A &amp; "B"' property="og:title"><meta name="x" content="it's">{"k":"a\/b\u0026c"}"#;
        assert_eq!(meta(h, "og:title").unwrap(), "A & \"B\"");
        assert_eq!(meta(h, "x").unwrap(), "it's");
        assert_eq!(unescape(json_string(h, "k").unwrap()), "a/b&c");
        assert_eq!(decode_entities("&#x9ab;&#x9be; &#127918; &bogus;"), "ফা 🎮 &bogus;");
        assert_eq!(balanced(r#"x{"a":"}","b":[1,{}]}z"#, 1), Some(r#"{"a":"}","b":[1,{}]}"#));
        assert_eq!(balanced("{", 0), None);
        assert_eq!(plain("a<br>b <b>c</b> &lt;3"), "a\nb c <3");
    }
}
