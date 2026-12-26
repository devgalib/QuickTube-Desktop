//! Only one window at a time: later starts hand over their link and end.
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

pub struct Only {
    listener: Option<TcpListener>,
    secret: String,
    _lock: Option<std::fs::File>,
}

/// None when another one is running (it got the link).
pub fn first(link: Option<&str>) -> Option<Only> {
    let dir = qt_common::dirs::data();
    let port_file = dir.join("window");
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(dir.join("window.lock")).ok();
    let mine = lock.as_ref().is_none_or(|l| fs4::FileExt::try_lock(l).is_ok());
    if !mine {
        let text = std::fs::read_to_string(&port_file).unwrap_or_default();
        if let Some((port, secret)) = text.trim().split_once(' ')
            && let Ok(mut s) = TcpStream::connect(("127.0.0.1", port.parse().unwrap_or(0)))
        {
            let _ = s.write_all(format!("{secret}\n{}\n", link.unwrap_or_default().replace('\n', " ")).as_bytes());
        }
        return None;
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok();
    let secret = format!("{:x}", std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), std::process::id()));
    if let Some(port) = listener.as_ref().and_then(|l| l.local_addr().ok()).map(|a| a.port()) {
        let _ = qt_store::write_atomic(&port_file, format!("{port} {secret}").as_bytes());
    }
    Some(Only { listener, secret, _lock: lock })
}

impl Only {
    /// Runs `got` for every later start, with its link ("" when it had none).
    pub fn listen(&self, got: impl Fn(String) + Send + 'static) {
        let Some(l) = self.listener.as_ref().and_then(|l| l.try_clone().ok()) else { return };
        let secret = self.secret.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut text = String::new();
                let _ = (&mut s).take(8192).read_to_string(&mut text);
                let mut lines = text.lines();
                // Other programs on this computer don't know the word.
                if lines.next() == Some(&secret) {
                    got(lines.next().unwrap_or_default().to_string());
                }
            }
        });
    }
}
