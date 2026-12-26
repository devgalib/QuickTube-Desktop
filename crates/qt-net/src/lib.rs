//! HTTP with limits, HLS playlists, and small readers for JSON and HTML that other sites send.
pub mod hls;
pub mod html;
pub mod json;
pub mod relay;

use futures_util::StreamExt;
use reqwest::{Client, Method, Response, StatusCode, header};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

pub use reqwest;

pub const DESKTOP_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
pub const MOBILE_UA: &str =
    "Mozilla/5.0 (Linux; Android 12) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Mobile Safari/537.36";

/// The most text read from a page or an API answer.
const MAX_TEXT: usize = 24 * 1024 * 1024;

pub type Headers = Vec<(String, String)>;

pub fn header_of<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// `[("A", "b")]` as owned headers.
pub fn headers(list: &[(&str, &str)]) -> Headers {
    list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[derive(Debug, Clone, thiserror::Error, PartialEq)]
pub enum Error {
    #[error("HTTP {0}")]
    Http(u16),
    #[error("timeout")]
    Timeout,
    #[error("no network connection")]
    Offline,
    #[error("The connection was cut")]
    Cut,
    #[error("The answer was too large")]
    TooLarge,
    #[error("{0}")]
    Bad(String),
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        // Never the address: it can hold a private token.
        let e = e.without_url();
        if e.is_timeout() {
            Self::Timeout
        } else if e.is_connect() {
            Self::Offline
        } else if let Some(s) = e.status() {
            Self::Http(s.as_u16())
        } else if e.is_body() || e.is_decode() || e.is_request() {
            Self::Cut
        } else {
            let mut text = e.to_string();
            let mut source = std::error::Error::source(&e);
            while let Some(s) = source {
                text = s.to_string();
                source = s.source();
            }
            Self::Bad(text)
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A page as read: its text, where redirects ended, and the cookies set on the way.
#[derive(Debug, Clone)]
pub struct Page {
    pub body: String,
    pub url: String,
    pub cookies: Option<String>,
}

#[derive(Clone)]
pub struct Http {
    client: Client,
    /// Doesn't follow redirects, so the cookies set by each step can be read.
    stepping: Client,
    trusted: bool,
}

/// Development builds only: with QT_REPLAY=folder an answer is asked for once and then read from the folder, so testing
/// the pages again and again doesn't burden the sites. Addresses of streams run out, so those are always asked for.
#[cfg(debug_assertions)]
mod replay {
    use super::{Result, Value};
    use std::hash::{Hash, Hasher};
    use std::path::{Path, PathBuf};

    pub fn file(url: &str, body: &Value) -> Option<PathBuf> {
        let dir = PathBuf::from(std::env::var_os("QT_REPLAY")?);
        if url.contains("/player") {
            return None;
        }
        let mut body = body.clone();
        if let Some(c) = body.pointer_mut("/context/client").and_then(Value::as_object_mut) {
            c.remove("visitorData");
        }
        let mut h = std::hash::DefaultHasher::new();
        (url, body.to_string()).hash(&mut h);
        Some(dir.join(format!("{:016x}.json", h.finish())))
    }

    pub async fn get(file: &Path, ask: impl AsyncFnOnce() -> Result<String>) -> Result<String> {
        if let Ok(t) = std::fs::read_to_string(file) {
            return Ok(t);
        }
        let t = ask().await?;
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, &t);
        Ok(t)
    }
}

impl Http {
    pub fn new() -> Result<Self> {
        let base = || {
            Client::builder()
                .user_agent(DESKTOP_UA)
                .connect_timeout(Duration::from_secs(15))
                .read_timeout(Duration::from_secs(30))
                .pool_idle_timeout(Duration::from_secs(60))
                .tcp_keepalive(Duration::from_secs(30))
        };
        let both = |b: &dyn Fn() -> reqwest::ClientBuilder, trusted| {
            Ok(Self {
                client: b().redirect(reqwest::redirect::Policy::limited(10)).build()?,
                stepping: b().redirect(reqwest::redirect::Policy::none()).build()?,
                trusted,
            })
        };
        // Without the system's certificates no site can be trusted, but the app still opens and plays local files.
        both(&base, true).or_else(|_| both(&|| base().tls_certs_only([]), false))
    }

    /// False when this computer has no certificates to check sites with.
    pub fn trusted(&self) -> bool {
        self.trusted
    }

    /// For streams and downloads.
    pub fn client(&self) -> &Client {
        &self.client
    }

    pub async fn get_text(&self, url: &str, headers: &[(String, String)]) -> Result<String> {
        text(ok(self.send(url, headers).await?)?).await
    }

    /// The answer, whatever its status.
    pub async fn send(&self, url: &str, headers: &[(String, String)]) -> Result<Response> {
        let mut r = self.client.get(checked(url)?);
        for (k, v) in headers {
            r = r.header(k, v);
        }
        Ok(r.send().await?)
    }

    pub async fn get_json(&self, url: &str, headers: &[(String, String)]) -> Result<Value> {
        parse(&self.get_text(url, headers).await?)
    }

    pub async fn post_json(&self, url: &str, headers: &[(String, String)], body: &Value) -> Result<Value> {
        let mut r = self.client.request(Method::POST, checked(url)?).json(body).timeout(Duration::from_secs(40));
        for (k, v) in headers {
            r = r.header(k, v);
        }
        let ask = async || text(ok(r.send().await?)?).await;
        #[cfg(debug_assertions)]
        if let Some(kept) = replay::file(url, body) {
            return parse(&replay::get(&kept, ask).await?);
        }
        parse(&ask().await?)
    }

    /// Where `url` ends after its redirects.
    pub async fn final_url(&self, url: &str, ua: &str) -> Result<String> {
        Ok(self.send(url, &headers(&[("User-Agent", ua)])).await?.url().to_string())
    }

    /// A web page as a browser would ask for it, with the cookies set along its redirects (short links set them early).
    pub async fn page(&self, url: &str, extra: &[(String, String)]) -> Result<Page> {
        let mut at = checked(url)?;
        let mut jar: BTreeMap<String, (String, String)> = BTreeMap::new();
        for _ in 0..10 {
            let site = site_of(at.host_str().unwrap_or_default());
            let mut r = self
                .stepping
                .get(at.clone())
                .header(header::ACCEPT, "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .header(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
            let first_site = site == site_of(host_of(url).as_deref().unwrap_or_default());
            for (k, v) in extra {
                // The user's cookies only ever go to the site they belong to.
                if first_site || !k.eq_ignore_ascii_case("cookie") {
                    r = r.header(k, v);
                }
            }
            let got = r.send().await?;
            for c in got.headers().get_all(header::SET_COOKIE) {
                let Some((name, value)) =
                    c.to_str().ok().and_then(|c| c.split(';').next()).and_then(|p| p.split_once('='))
                else {
                    continue;
                };
                if !name.trim().is_empty() {
                    jar.insert(name.trim().into(), (site.clone(), value.trim().into()));
                }
            }
            if got.status().is_redirection()
                && let Some(to) = got.headers().get(header::LOCATION).and_then(|l| l.to_str().ok())
            {
                at = at.join(to).map_err(|e| Error::Bad(e.to_string()))?;
                checked(at.as_str())?;
                continue;
            }
            let cookies = jar
                .iter()
                .filter(|(_, (s, _))| *s == site)
                .map(|(k, (_, v))| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ");
            let body = text(ok(got)?).await?;
            return Ok(Page { body, url: at.into(), cookies: (!cookies.is_empty()).then_some(cookies) });
        }
        Err(Error::Bad("too many redirects".into()))
    }

    /// The first `max` bytes of a file, its type and its full length (-1 unknown).
    pub async fn head_bytes(
        &self,
        url: &str,
        headers: &[(String, String)],
        max: usize,
    ) -> Result<(Vec<u8>, String, i64)> {
        let mut h = headers.to_vec();
        h.push(("Range".into(), format!("bytes=0-{}", max.saturating_sub(1))));
        let r = ok(self.send(url, &h).await?)?;
        let mime = r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let len = total_length(&r);
        let mut out = Vec::new();
        let mut s = r.bytes_stream();
        // A server that ignores the range sends the whole file: stop after the beginning.
        while out.len() < max
            && let Some(b) = s.next().await
        {
            out.extend_from_slice(&b?);
        }
        out.truncate(max);
        Ok((out, mime, len))
    }

    /// A whole small file (a picture, a caption file).
    pub async fn get_bytes(&self, url: &str, headers: &[(String, String)], max: usize) -> Result<Vec<u8>> {
        bytes(ok(self.send(url, headers).await?)?, max).await
    }
}

/// The file's full length from a ranged or plain answer, -1 when it doesn't say.
pub fn total_length(r: &Response) -> i64 {
    match r.headers().get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
        Some(range) => range.rsplit('/').next().and_then(|n| n.parse().ok()).unwrap_or(-1),
        None if r.status() == StatusCode::PARTIAL_CONTENT => -1,
        None => r.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(-1),
    }
}

fn checked(url: &str) -> Result<reqwest::Url> {
    match reqwest::Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => Ok(u),
        _ => Err(Error::Bad("Not a web link".into())),
    }
}

fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok()?.host_str().map(str::to_string)
}

/// "www.tiktok.com" → "tiktok.com".
fn site_of(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').collect();
    parts[parts.len().saturating_sub(2)..].join(".").to_lowercase()
}

fn ok(r: Response) -> Result<Response> {
    if r.status().is_success() { Ok(r) } else { Err(Error::Http(r.status().as_u16())) }
}

async fn bytes(r: Response, max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut s = r.bytes_stream();
    while let Some(b) = s.next().await {
        out.extend_from_slice(&b?);
        if out.len() > max {
            return Err(Error::TooLarge);
        }
    }
    Ok(out)
}

async fn text(r: Response) -> Result<String> {
    let b = bytes(r, MAX_TEXT).await?;
    Ok(String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

fn parse(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|_| Error::Bad("The site answered with something unexpected".into()))
}
