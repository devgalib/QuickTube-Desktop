//! One browser window at a time: a later start hands its link to the one that is open.
use qt_common::dirs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

pub struct One {
    listener: TcpListener,
    word: String,
    _lock: std::fs::File,
}

pub fn folder() -> std::path::PathBuf {
    dirs::data().join("browser")
}

/// `Ok(None)`: another one runs and has the link.
pub fn first(link: Option<&str>) -> std::io::Result<Option<One>> {
    let dir = folder();
    qt_bridge::private_dir(&dir)?;
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(dir.join("window.lock"))?;
    let port_file = dir.join("window");
    if fs4::FileExt::try_lock(&lock).is_err() {
        // It may be starting this very moment.
        for _ in 0..20 {
            if hand_over(&port_file, link).is_some() {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let word = format!(
        "{:x}{:x}",
        std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 1),
        std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), 2)
    );
    let port = listener.local_addr()?.port();
    qt_store::write_atomic(&port_file, format!("{port} {word}").as_bytes()).map_err(std::io::Error::other)?;
    Ok(Some(One { listener, word, _lock: lock }))
}

fn hand_over(port_file: &std::path::Path, link: Option<&str>) -> Option<()> {
    let text = std::fs::read_to_string(port_file).ok()?;
    let (port, word) = text.trim().split_once(' ')?;
    let mut s = TcpStream::connect(("127.0.0.1", port.parse().ok()?)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    s.write_all(format!("{word}\n{}\n", link.unwrap_or_default()).as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(s).read_line(&mut answer).ok()?;
    (answer.trim() == "ok").then_some(())
}

impl One {
    /// `got` runs for each later start, with its link ("" without one).
    pub fn listen(&self, got: impl Fn(String) + Send + 'static) {
        let Ok(l) = self.listener.try_clone() else { return };
        let word = self.word.clone();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut lines = BufReader::new((&s).take(16384)).lines();
                // Other programs on this computer don't know the word.
                if lines.next().and_then(Result::ok).as_deref() == Some(&word) {
                    let link = lines.next().and_then(Result::ok).unwrap_or_default();
                    let _ = (&s).write_all(b"ok\n");
                    got(link);
                }
            }
        });
    }
}
