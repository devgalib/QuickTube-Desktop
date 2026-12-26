//! The browser window's cookies, one private file for each site, in the format yt-dlp and curl read.
//! A site's cookies are only ever given for an address of that site.
use qt_common::dirs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq)]
pub struct Cookie {
    pub domain: String,
    /// Also for the domain's subdomains.
    pub wide: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Seconds since 1970; 0 lasts as long as the browser.
    pub expires: i64,
    pub name: String,
    pub value: String,
}

fn folder() -> PathBuf {
    dirs::data().join("cookies")
}
fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
fn host_of(url: &str) -> Option<(String, bool)> {
    let u = url::Url::parse(url).ok()?;
    matches!(u.scheme(), "http" | "https").then_some(())?;
    Some((u.host_str()?.to_lowercase(), u.scheme() == "https"))
}

/// "www.bbc.co.uk" → "bbc.co.uk": the name a site's cookies are kept under.
pub fn site(host: &str) -> String {
    let host = host.trim_start_matches('.').to_lowercase();
    if host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[') {
        return host;
    }
    let parts: Vec<&str> = host.split('.').collect();
    let n = parts.len();
    // Countries where names are given out below "co.uk", "com.bd"…
    let deep = n > 2
        && parts[n - 1].len() == 2
        && ["co", "com", "net", "org", "gov", "edu", "ac", "ne", "or", "go"].contains(&parts[n - 2]);
    parts[n.saturating_sub(if deep { 3 } else { 2 })..].join(".")
}
fn file(site: &str) -> Option<PathBuf> {
    let safe = !site.is_empty()
        && site.len() < 200
        && !site.starts_with('.')
        && site.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_[]:".contains(&b));
    // Colons (addresses such as [::1]) aren't allowed in file names everywhere.
    safe.then(|| folder().join(format!("{}.txt", site.replace([':', '[', ']'], "_"))))
}

/// Replaces what is kept for the site of `host`; without cookies its file goes away.
pub fn keep(host: &str, all: &[Cookie]) -> std::io::Result<()> {
    let site = site(host);
    let Some(path) = file(&site) else { return Ok(()) };
    let mut text = String::from("# Netscape HTTP Cookie File\n");
    let mut any = false;
    for c in all.iter().filter(|c| self::site(&c.domain) == site) {
        if [&c.domain, &c.path, &c.name, &c.value].iter().any(|s| s.contains(['\t', '\n', '\r'])) {
            continue;
        }
        let yes = |b: bool| if b { "TRUE" } else { "FALSE" };
        let domain = c.domain.trim_start_matches('.');
        text += &format!(
            "{}{}{domain}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            if c.http_only { "#HttpOnly_" } else { "" },
            if c.wide { "." } else { "" },
            yes(c.wide),
            c.path,
            yes(c.secure),
            c.expires,
            c.name,
            c.value
        );
        any = true;
    }
    if !any {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    use std::io::Write;
    let dir = folder();
    crate::private_dir(&dir)?;
    // Made with mode 0600, then swapped in.
    let mut f = tempfile::NamedTempFile::new_in(&dir)?;
    f.write_all(text.as_bytes())?;
    f.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn parse(text: &str) -> Vec<Cookie> {
    text.lines()
        .filter_map(|l| {
            let (l, http_only) = l.strip_prefix("#HttpOnly_").map_or((l, false), |l| (l, true));
            let f: Vec<&str> = l.split('\t').collect();
            let [domain, wide, path, secure, expires, name, value] = f[..] else { return None };
            (!domain.starts_with('#')).then(|| Cookie {
                domain: domain.trim_start_matches('.').to_lowercase(),
                wide: wide == "TRUE",
                path: path.into(),
                secure: secure == "TRUE",
                http_only,
                expires: expires.parse().unwrap_or(0),
                name: name.into(),
                value: value.into(),
            })
        })
        .collect()
}

/// The `Cookie` header a browser would send to this address.
pub fn header_from(all: &[Cookie], url: &str) -> Option<String> {
    let (host, https) = host_of(url)?;
    let path = url::Url::parse(url).ok()?.path().to_string();
    let now = now();
    let mut fit: Vec<&Cookie> = all
        .iter()
        .filter(|c| {
            let d = c.domain.trim_start_matches('.');
            let on = host == d || c.wide && qt_common::urls::on_domain(&host, d);
            let p = c.path.trim_end_matches('/');
            let under = path == p || path.strip_prefix(p).is_some_and(|r| r.starts_with('/'));
            on && under && (https || !c.secure) && (c.expires == 0 || c.expires > now)
        })
        .collect();
    fit.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    let l: Vec<String> = fit.iter().map(|c| format!("{}={}", c.name, c.value)).collect();
    (!l.is_empty()).then(|| l.join("; "))
}

/// The header for an address, from what the user's visits left. `None` when they never signed in or looked there.
pub fn header(url: &str) -> Option<String> {
    let text = std::fs::read_to_string(file(&site(&host_of(url)?.0))?).ok()?;
    header_from(&parse(&text), url)
}

/// Forgets every site.
pub fn forget_all() -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(domain: &str, name: &str) -> Cookie {
        Cookie {
            domain: domain.into(),
            wide: true,
            path: "/".into(),
            secure: true,
            http_only: name == "h",
            expires: now() + 100,
            name: name.into(),
            value: format!("{name}1"),
        }
    }

    #[test]
    fn a_site_is_its_registered_name() {
        for (h, s) in [
            ("www.instagram.com", "instagram.com"),
            (".x.com", "x.com"),
            ("a.b.bbc.co.uk", "bbc.co.uk"),
            ("news.site.com.bd", "site.com.bd"),
            ("t.co", "t.co"),
            ("127.0.0.1", "127.0.0.1"),
        ] {
            assert_eq!(site(h), s);
        }
        assert!(file("../x").is_none() && file("..").is_none() && file("a/b").is_none());
    }

    #[test]
    fn cookies_are_private_and_go_to_their_own_site_only() {
        let l = [cookie("one.example", "a"), cookie("one.example", "h"), cookie("other.example", "o")];
        keep("www.one.example", &l).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(file("one.example").unwrap()), mode(folder())), (0o600, 0o700));
        }
        assert_eq!(header("https://cdn.one.example/v.mp4").as_deref(), Some("a=a1; h=h1"));
        assert_eq!(header("https://other.example/"), None);
        assert_eq!(header("https://notone.example/"), None);
        // Secure ones not without encryption.
        assert_eq!(header("http://one.example/"), None);
        keep("one.example", &[]).unwrap();
        assert_eq!(header("https://one.example/"), None);
    }

    #[test]
    fn old_narrow_and_odd_cookies() {
        let mut old = cookie("a.example", "old");
        old.expires = 5;
        let mut narrow = cookie("a.example", "n");
        narrow.wide = false;
        let mut deep = cookie("a.example", "d");
        deep.path = "/in".into();
        deep.expires = 0;
        let l = [old, narrow, deep];
        assert_eq!(header_from(&l, "https://a.example/in/x").as_deref(), Some("d=d1; n=n1"));
        assert_eq!(header_from(&l, "https://a.example/inside").as_deref(), Some("n=n1"));
        assert_eq!(header_from(&l, "https://b.a.example/in").as_deref(), Some("d=d1"));
        assert!(parse("# x\nbad line\na\tb\n").is_empty());
    }
}
