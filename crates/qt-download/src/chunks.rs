//! Which 4 MB pieces of a file are on the disk already, remembered beside the part file so a download goes on after a
//! pause, a crash or a power cut.
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const CHUNK: u64 = 4 * 1024 * 1024;

pub fn count(total: u64) -> usize {
    total.div_ceil(CHUNK) as usize
}
pub fn range(i: usize, total: u64) -> Range<u64> {
    let from = i as u64 * CHUNK;
    from..(from + CHUNK).min(total)
}
pub fn connections(total: u64) -> usize {
    match total {
        ..2_097_152 => 1,
        ..25_165_824 => 4,
        _ => 8,
    }
}

pub fn state_file(part: &Path) -> PathBuf {
    let mut n = part.as_os_str().to_owned();
    n.push(".chunks");
    n.into()
}

/// The first line is the file's size, then one number per finished piece. Lines are only ever added, so a cut-off
/// last line costs one piece and nothing else.
pub struct State {
    file: PathBuf,
    total: u64,
    done: Vec<bool>,
}

/// Whether every piece of a file of this size is there. Only looks: a wrong size must not forget anything.
pub fn complete(part: &Path, total: u64) -> bool {
    let right = std::fs::read_to_string(state_file(part))
        .is_ok_and(|t| t.lines().next().and_then(|l| l.parse().ok()) == Some(total))
        && std::fs::metadata(part).is_ok_and(|m| m.len() == total);
    right && State::load(part, total).pending().is_empty()
}

impl State {
    pub fn load(part: &Path, total: u64) -> Self {
        let file = state_file(part);
        let mut done = vec![false; count(total)];
        let part_len = std::fs::metadata(part).map_or(0, |m| m.len());
        match std::fs::read_to_string(&file) {
            Ok(t) if t.lines().next().and_then(|l| l.parse().ok()) == Some(total) && part_len == total => {
                // An unfinished last line has no newline and isn't trusted.
                let whole = t.rfind('\n').map_or("", |i| &t[..i]);
                for i in whole.lines().skip(1).filter_map(|l| l.parse::<usize>().ok()) {
                    if let Some(d) = done.get_mut(i) {
                        *d = true;
                    }
                }
            }
            _ => {
                let _ = std::fs::write(&file, format!("{total}\n"));
            }
        }
        Self { file, total, done }
    }

    pub fn pending(&self) -> Vec<usize> {
        self.done.iter().enumerate().filter(|(_, d)| !**d).map(|(i, _)| i).collect()
    }
    pub fn done_bytes(&self) -> u64 {
        self.done
            .iter()
            .enumerate()
            .filter(|(_, d)| **d)
            .map(|(i, _)| range(i, self.total))
            .map(|r| r.end - r.start)
            .sum()
    }
    pub fn mark(&mut self, i: usize) -> std::io::Result<()> {
        if let Some(d) = self.done.get_mut(i) {
            *d = true;
        }
        std::fs::OpenOptions::new().append(true).create(true).open(&self.file)?.write_all(format!("{i}\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_cover_every_byte() {
        let total = 10 * 1024 * 1024 + 123;
        assert_eq!((count(total), range(0, total), range(2, total).end), (3, 0..CHUNK, total));
        assert_eq!((0..3).map(|i| range(i, total)).map(|r| r.end - r.start).sum::<u64>(), total);
        assert_eq!((connections(500_000), connections(5 << 20), connections(500 << 20)), (1, 4, 8));
    }

    #[test]
    fn state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (part, total) = (dir.path().join("v.part"), 9 * 1024 * 1024);
        let open = |total: u64| {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&part)
                .unwrap()
                .set_len(total)
                .unwrap();
            State::load(&part, total)
        };
        let mut s = open(total);
        assert_eq!(s.pending(), [0, 1, 2]);
        assert!(!complete(&part, total));
        s.mark(1).unwrap();
        // Asking about another size leaves what is known alone.
        assert!(!complete(&part, total + 1));
        let s = open(total);
        assert_eq!((s.pending(), s.done_bytes()), (vec![0, 2], CHUNK));
        // A line cut off by a crash ("1" of "12") is not believed.
        std::fs::write(state_file(&part), format!("{total}\n0\n2")).unwrap();
        assert_eq!(open(total).pending(), [1, 2]);
        // Another size is another file.
        assert_eq!(open(10 * 1024 * 1024).pending().len(), 3);
    }

    #[test]
    fn a_lost_part_file_starts_over() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("v.part");
        std::fs::write(state_file(&part), format!("{CHUNK}\n0\n")).unwrap();
        assert_eq!(State::load(&part, CHUNK).pending(), [0]);
    }
}
