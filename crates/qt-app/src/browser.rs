//! The app's own browser: a separate program, so the web engine takes no memory until it is wanted.
use crate::app::App;
use crate::system;
use crate::text::t;
use qt_bridge::{Ask, Kind};
use qt_common::urls;
use qt_extract::link::Shown;
use qt_model::*;
use slint::ComponentHandle;
use std::rc::Rc;

impl App {
    /// Opens a page (or the start page) in the browser window.
    pub fn browse(self: &Rc<Self>, link: Option<&str>) {
        let link = link.filter(|l| urls::is_web_link(l)).map(String::from);
        let dark = self.ui.global::<qt_ui::Theme>().get_dark();
        let l = link.clone();
        self.blocking(
            move || qt_bridge::open(l.as_deref(), dark),
            move |a, r| {
                let Err(p) = r else { return };
                let why = crate::text::tr(p.text());
                // Without it a page can still be read in the system's browser.
                match link.clone() {
                    Some(l) => a.toast_with(why, &t!("Open in your browser"), move |a| {
                        if !system::open_web(&l) {
                            a.toast(t!("Your browser didn't open."));
                        }
                    }),
                    None => a.toast(why),
                }
            },
        );
    }

    /// What the user pressed "Download" on in the browser window.
    pub fn asked(self: &Rc<Self>, link: &str) {
        let Some(ask) = qt_bridge::receive(link) else { return };
        match ask.kind {
            Kind::All => {
                self.ui.global::<qt_ui::Plain>().set_bulk_name(ask.title.trim().into());
                self.bulk_with(&ask.links.join("\n"));
            }
            Kind::File => self.sheet_file(ask),
            Kind::Page | Kind::Media => self.sheet_shown(Shown {
                html: ask.html.filter(|h| !h.is_empty()),
                page: ask.page,
                title: ask.title,
                thumbnail: ask.thumbnail,
                seconds: ask.seconds,
                feed: ask.feed || ask.kind == Kind::Media,
                media: ask.media.into_iter().map(|m| (m.url, m.cookie)).collect(),
                user_agent: ask.user_agent,
            }),
        }
    }

    /// A plain file of any type: it goes straight into the list.
    fn sheet_file(self: &Rc<Self>, ask: Ask) {
        let Some(m) = ask.media.into_iter().next() else { return };
        let named = ask.file_name.filter(|n| !n.trim().is_empty()).or_else(|| {
            let path = m.url.split(['?', '#']).next()?;
            path.rsplit('/').next().map(String::from).filter(|n| !n.is_empty())
        });
        let named = named.unwrap_or_else(|| "file".into());
        let (title, ext) = match named.rsplit_once('.') {
            Some((t, e))
                if !t.is_empty() && (1..=5).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()) =>
            {
                (t.to_string(), e.to_ascii_lowercase())
            }
            _ => (named.clone(), "bin".into()),
        };
        let mime = qt_download::library::mime_of(&format!("x.{ext}"));
        let mut headers = vec![("Referer".to_string(), ask.page.clone())];
        headers.extend(ask.user_agent.map(|u| ("User-Agent".into(), u)));
        headers.extend(m.cookie.map(|c| ("Cookie".into(), c)));
        let r = DownloadRequest {
            title,
            url: m.url,
            ext,
            mime_type: mime.map_or("application/octet-stream".into(), |m| m.to_string()),
            page_url: Some(ask.page),
            headers,
            ..Default::default()
        };
        let Some(w) = self.works.get() else { return };
        match w.engine.enqueue(&r) {
            Ok(_) => self.toast_with(t!("Downloading"), &t!("Show"), |a| a.go("downloads", "")),
            Err(e) => self.toast(crate::text::tr(&qt_common::errors::friendly(&e.to_string()))),
        }
        self.refresh_downloads();
    }
}
