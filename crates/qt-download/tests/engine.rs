//! The queue against a local server. Photos are used where ffmpeg isn't the point: they are saved byte for byte.
mod common;
use common::*;
use qt_download::bulk::Bulk;
use qt_download::choices::BatchQuality;
use qt_extract::Found;
use qt_model::*;
use qt_store::BulkStatus;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

const MB: usize = 1024 * 1024;

fn file(url: String, title: &str) -> DownloadRequest {
    DownloadRequest {
        title: title.into(),
        url,
        ext: "jpg".into(),
        mime_type: "image/jpeg".into(),
        ..Default::default()
    }
}

macro_rules! test {
    ($name:ident, $dir:ident, $server:ident, $body:block) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn $name() {
            let tmp = tempfile::tempdir().unwrap();
            let $dir = tmp.path();
            let $server = Server::start().await;
            $body
        }
    };
}

fn same(t: &DownloadTask, data: &[u8]) {
    assert_eq!(hash(&std::fs::read(&t.file_path).unwrap()), hash(data));
}

test!(a_big_file_comes_in_ranges_over_several_connections, dir, s, {
    let data = noise(26 * MB + 123);
    let b = bench(dir, is_online);
    let id = b.engine.enqueue(&file(s.put("a", File { data: data.clone(), ..Default::default() }), "Big")).unwrap();
    let t = b.done(id).await;
    same(&t, &data);
    assert_eq!(
        (s.ranges("a").len(), t.total_bytes, t.file_name()),
        (7, data.len() as i64, "Big - QuickTube edureminder.com.jpg")
    );
    assert_eq!(std::fs::read_dir(dir.join("parts")).unwrap().count(), 0);
});

test!(a_server_without_ranges_sends_it_in_one_go, dir, s, {
    let data = noise(5 * MB);
    let b = bench(dir, is_online);
    let id = b
        .engine
        .enqueue(&file(s.put("a", File { data: data.clone(), no_ranges: true, ..Default::default() }), "One"))
        .unwrap();
    same(&b.done(id).await, &data);
});

test!(cut_connections_go_on_where_they_stopped, dir, s, {
    let data = noise(9 * MB);
    let b = bench(dir, is_online);
    let id = b
        .engine
        .enqueue(&file(s.put("a", File { data: data.clone(), cut: Some((MB, 6)), ..Default::default() }), "Cut"))
        .unwrap();
    same(&b.done(id).await, &data);
    // The retries asked for the rest, not for everything again.
    assert!(
        s.ranges("a")
            .iter()
            .any(|r| !["bytes=0-4194303", "bytes=4194304-8388607", "bytes=8388608-9437183"].contains(&r.as_str()))
    );
});

test!(a_wrong_size_is_not_a_finished_file, dir, s, {
    let f = File { data: noise(MB), no_ranges: true, lies: Some(2 * MB as u64), ..Default::default() };
    let r = file(s.put("a", f), "Short");
    let fetcher = qt_download::fetch::Fetcher { http: qt_net::Http::new().unwrap(), limiter: Default::default() };
    let part = dir.join("p");
    let c = qt_download::fetch::Counter::new(-1);
    let got = tokio::time::timeout(Duration::from_secs(25), fetcher.file(&r.url, &[], &part, &c))
        .await
        .expect("gives up in time");
    assert!(got.is_err());
});

test!(an_expired_address_is_looked_up_again_and_continued, dir, s, {
    let data = noise(20 * MB);
    let old = s.put("old", File { data: data.clone(), refuse_after: Some((3, 403)), ..Default::default() });
    let new = s.put("new", File { data: data.clone(), ..Default::default() });
    let b = bench(dir, is_online);
    let page = "https://example.com/post/1";
    let option = DownloadOption { kind: FormatKind::Image, ext: "jpg".into(), url: new, ..Default::default() };
    b.pages.0.lock().unwrap().insert(page.into(), Found { options: vec![option], ..Default::default() });
    let id = b.engine.enqueue(&DownloadRequest { page_url: Some(page.into()), ..file(old, "Expired") }).unwrap();
    same(&b.done(id).await, &data);
    assert!(s.ranges("new").len() < 5, "the pieces from the old address are kept: {:?}", s.ranges("new"));
    assert_eq!(b.pages.1.load(Ordering::Relaxed), 1);
});

test!(without_a_new_address_it_fails_with_one_clear_line, dir, s, {
    let b = bench(dir, is_online);
    let id = b
        .engine
        .enqueue(&file(s.put("a", File { data: noise(100), refuse_after: Some((0, 403)), ..Default::default() }), "No"))
        .unwrap();
    let t = b.end(id).await;
    assert_eq!((t.status, t.error.as_deref()), (DownloadStatus::Failed, Some("Link expired. Click retry")));
    let html = File { data: noise(100), mime: "text/html", ..Default::default() };
    let id = b.engine.enqueue(&file(s.put("b", html), "Page")).unwrap();
    assert_eq!(b.end(id).await.error.as_deref(), Some("Link expired. Click retry"));
});

test!(redirects_are_followed, dir, s, {
    let data = noise(3 * MB);
    let to = s.put("real", File { data: data.clone(), ..Default::default() });
    let b = bench(dir, is_online);
    let id = b.engine.enqueue(&file(s.put("a", File { redirect: Some(to), ..Default::default() }), "Moved")).unwrap();
    same(&b.done(id).await, &data);
});

test!(pause_keeps_the_pieces_and_resume_fetches_the_rest, dir, s, {
    let data = noise(24 * MB);
    let b = bench(dir, is_online);
    let url = s.put("a", File { data: data.clone(), slow: Some(Duration::from_millis(12)), ..Default::default() });
    let id = b.engine.enqueue(&file(url, "Slow")).unwrap();
    b.until(id, |t| t.downloaded_bytes > 6 * MB as i64).await;
    tokio::time::sleep(Duration::from_millis(550)).await;
    assert!(b.engine.speed(id) > 0);
    b.engine.pause(id).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let asked = s.ranges("a").len();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!((b.task(id).status, s.ranges("a").len()), (DownloadStatus::Paused, asked));
    let had = b.task(id).downloaded_bytes;
    b.engine.resume(id).unwrap();
    same(&b.done(id).await, &data);
    // Unfinished pieces go on where they stopped: nothing that was there is asked for again.
    let again: i64 = s.ranges("a")[asked..]
        .iter()
        .filter_map(|r| r.strip_prefix("bytes=")?.split_once('-'))
        .fold(0, |n, (a, z)| n + z.parse::<i64>().unwrap() + 1 - a.parse::<i64>().unwrap());
    assert!(again <= data.len() as i64 - had + MB as i64, "{again} asked for, {had} were there");
});

test!(cancelling_leaves_nothing_behind, dir, s, {
    let b = bench(dir, is_online);
    let url = s.put("a", File { data: noise(24 * MB), slow: Some(Duration::from_millis(12)), ..Default::default() });
    let id = b.engine.enqueue(&file(url, "Gone")).unwrap();
    b.until(id, |t| t.downloaded_bytes > 0).await;
    b.engine.cancel(id).await.unwrap();
    assert!(b.engine.store().download(id).unwrap().is_none());
    assert_eq!(std::fs::read_dir(dir.join("parts")).unwrap().count(), 0);
});

static ONLINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
test!(without_internet_it_waits_and_goes_on_by_itself, dir, s, {
    let data = noise(MB);
    let url = s.put("a", File { data: data.clone(), ..Default::default() });
    // Nothing listens there: like a cable pulled out.
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let b = bench(dir, || Box::pin(async { ONLINE.load(Ordering::Relaxed) }));
    let id = b.engine.enqueue(&file(format!("http://127.0.0.1:{dead}/a"), "Wait")).unwrap();
    b.until(id, |t| t.status == DownloadStatus::WaitingNetwork).await;
    b.engine.store().set_urls(id, &url, None, StreamProtocol::Http).unwrap();
    ONLINE.store(true, Ordering::Relaxed);
    same(&b.done(id).await, &data);
});

test!(only_so_many_at_once_and_later_ones_wait, dir, s, {
    let b = bench(dir, is_online);
    b.settings.update(|s| s.max_tasks = 2);
    let url = s.put("a", File { data: noise(2 * MB), slow: Some(Duration::from_millis(20)), ..Default::default() });
    let ids: Vec<i64> = (0..4).map(|n| b.engine.enqueue(&file(url.clone(), &format!("N{n}"))).unwrap()).collect();
    let later = b.engine.enqueue(&DownloadRequest { start_after: now_ms() + 60_000, ..file(url, "Later") }).unwrap();
    b.until(ids[1], |t| t.status == DownloadStatus::Running).await;
    assert_eq!([ids[2], ids[3], later].map(|i| b.task(i).status), [DownloadStatus::Queued; 3]);
    for i in ids {
        b.done(i).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(b.task(later).status, DownloadStatus::Queued);
    b.engine.resume(later).unwrap();
    b.done(later).await;
});

test!(the_speed_limit_holds, dir, s, {
    let b = bench(dir, is_online);
    b.settings.update(|s| s.speed_limit_kbps = 2048);
    b.engine.settings_changed();
    let start = std::time::Instant::now();
    let id =
        b.engine.enqueue(&file(s.put("a", File { data: noise(6 * MB), ..Default::default() }), "Limited")).unwrap();
    b.done(id).await;
    let took = start.elapsed().as_secs_f64();
    assert!((2.4..5.0).contains(&took), "6 MB at 2 MB/s took {took}");
});

test!(names_are_never_used_twice_and_never_too_long, dir, s, {
    let b = bench(dir, is_online);
    let url = s.put("a", File { data: noise(1000), ..Default::default() });
    let long = "বাংলা গান ".repeat(60);
    let (x, y) =
        (b.engine.enqueue(&file(url.clone(), &long)).unwrap(), b.engine.enqueue(&file(url.clone(), &long)).unwrap());
    let (x, y) = (b.done(x).await, b.done(y).await);
    assert!(x.file_path != y.file_path && y.file_name().ends_with(" (1).jpg") && x.file_name().len() < 255);
    let id = b.engine.enqueue(&file(url, "a/b\\c:d*e?\"<>|\n../x")).unwrap();
    let t = b.done(id).await;
    assert_eq!(Path::new(&t.file_path).parent().unwrap(), dir.join("out"));
    assert!(!t.file_name().contains(['\\', ':', '*', '?', '"', '<', '>', '|', '\n']));
});

test!(the_same_video_is_found_again, dir, s, {
    let b = bench(dir, is_online);
    let r = DownloadRequest {
        page_url: Some("https://www.youtube.com/watch?v=H3Kzh6RrnMc".into()),
        quality: Some("720p".into()),
        ..file(s.put("a", File { data: noise(1000), ..Default::default() }), "Same")
    };
    assert!(b.engine.find_existing(&r).unwrap().is_none());
    let id = b.engine.enqueue(&r).unwrap();
    let t = b.done(id).await;
    assert_eq!(b.engine.find_existing(&r).unwrap().unwrap().id, id);
    assert!(b.engine.find_existing(&DownloadRequest { quality: Some("360p".into()), ..r.clone() }).unwrap().is_none());
    std::fs::remove_file(&t.file_path).unwrap();
    assert!(b.engine.find_existing(&r).unwrap().is_none());
    assert_eq!((b.engine.archive_missing().unwrap(), b.engine.store().deleted_history().unwrap().len()), (1, 1));
});

test!(bin_restore_rename_and_delete_for_good, dir, s, {
    let b = bench(dir, is_online);
    let id = b.engine.enqueue(&file(s.put("a", File { data: noise(1000), ..Default::default() }), "Bin")).unwrap();
    let t = b.done(id).await;
    let srt = Path::new(&t.file_path).with_extension("en.srt");
    std::fs::write(&srt, "1").unwrap();
    b.engine.delete(&[id]).await.unwrap();
    assert!(!Path::new(&t.file_path).exists() && !srt.exists() && Path::new(&b.task(id).file_path).exists());
    assert_eq!((b.engine.store().downloads().unwrap().len(), b.engine.store().trash().unwrap().len()), (0, 1));
    b.engine.restore(&[id]).await.unwrap();
    assert!(b.task(id).file_path == t.file_path && srt.exists() && Path::new(&t.file_path).exists());
    assert!(!dir.join("out/.quicktube-bin").exists());
    b.engine.rename(id, "New: name").await.unwrap();
    let t = b.task(id);
    assert!(
        Path::new(&t.file_path).exists()
            && Path::new(&t.file_path).with_extension("en.srt").exists()
            && t.file_name().starts_with("New")
    );
    b.engine.delete_for_good(&[id]).await.unwrap();
    assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().count(), 0);
    assert_eq!(b.engine.store().deleted_history().unwrap().len(), 1);
});

test!(files_already_in_the_folder_are_listed, dir, s, {
    let b = bench(dir, is_online);
    drop(s);
    std::fs::create_dir_all(dir.join("out/Trip/.quicktube-bin")).unwrap();
    for f in [
        "A(720p) - QuickTube edureminder.com.mp4",
        "Trip/b.mp3",
        "notes.txt",
        ".hidden.mp4",
        "Trip/.quicktube-bin/c.mp4",
    ] {
        std::fs::write(dir.join("out").join(f), "x").unwrap();
    }
    assert_eq!((b.engine.find_files().unwrap(), b.engine.find_files().unwrap()), (2, 0));
    let mut l: Vec<_> = b.engine.store().downloads().unwrap().into_iter().map(|t| (t.title, t.quality)).collect();
    l.sort();
    assert_eq!(l, [("A".to_string(), Some("720p".to_string())), ("b".to_string(), None)]);
});

test!(a_bulk_looks_up_downloads_skips_and_retries, dir, s, {
    let b = bench(dir, is_online);
    let video = |n: &str| Found {
        title: format!("Post {n}"),
        page_url: format!("https://example.com/video/{n}"),
        options: vec![DownloadOption {
            kind: FormatKind::Image,
            ext: "jpg".into(),
            mime_type: "image/jpeg".into(),
            url: s.put(n, File { data: noise(1000), ..Default::default() }),
            ..Default::default()
        }],
        ..Default::default()
    };
    let link = |n: &str| format!("https://example.com/video/{n}");
    for n in ["1", "2"] {
        b.pages.0.lock().unwrap().insert(link(n), video(n));
    }
    b.pages.0.lock().unwrap().insert(link("3"), Found { error: Some("timed out".into()), ..Default::default() });
    let bulk = Bulk::start(b.engine.clone(), Duration::from_millis(300)).unwrap();
    let store = b.engine.store();
    let wait = async |job: i64| loop {
        let items = store.bulk_items(job).unwrap();
        if items.iter().all(|i| !matches!(i.status, BulkStatus::Pending | BulkStatus::Checking)) {
            return items;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    };
    let job = bulk.add("My: list", &["1", "2", "3", "4"].map(link), BatchQuality::P720).unwrap();
    let items = wait(job).await;
    assert_eq!(
        items.iter().map(|i| i.status).collect::<Vec<_>>(),
        [BulkStatus::Queued, BulkStatus::Queued, BulkStatus::Failed, BulkStatus::NotFound]
    );
    let t = b.done(items[0].download_id).await;
    assert_eq!(Path::new(&t.file_path).parent().unwrap().parent().unwrap(), dir.join("out"));
    b.pages.0.lock().unwrap().insert(link("3"), video("3"));
    bulk.retry(job).unwrap();
    assert_eq!(wait(job).await[2].status, BulkStatus::Queued);
    b.done(items[1].download_id).await;
    let again = bulk.add("", &[link("1")], BatchQuality::P720).unwrap();
    let items = wait(again).await;
    assert_eq!((items[0].status, items[0].download_id), (BulkStatus::Skipped, t.id));
});

/// Run by `a_killed_app_goes_on_with_what_it_had` in a program of its own.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "started by another test"]
async fn child() {
    let Ok(dir) = std::env::var("QT_TEST_DIR") else { return };
    let b = bench(Path::new(&dir), is_online);
    let id = b.engine.enqueue(&file(std::env::var("QT_TEST_URL").unwrap(), "Killed")).unwrap();
    b.done(id).await;
}

test!(a_killed_app_goes_on_with_what_it_had, dir, s, {
    let data = noise(30 * MB);
    let url = s.put("a", File { data: data.clone(), slow: Some(Duration::from_millis(15)), ..Default::default() });
    let mut c = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--ignored"])
        .envs([("QT_TEST_DIR", dir.to_str().unwrap()), ("QT_TEST_URL", &url)])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // "3" is a finished piece, "3 1048576" the beginning of one.
    let state = dir.join("parts/task-1.part.chunks");
    let finished =
        || std::fs::read_to_string(&state).map_or(0, |t| t.lines().skip(1).filter(|l| !l.contains(' ')).count());
    for _ in 0..400 {
        if finished() >= 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // SIGKILL: no chance to tidy up.
    c.kill().unwrap();
    c.wait().unwrap();
    let (had, before) = (finished(), s.ranges("a").len());
    assert!((4..8).contains(&had), "killed in the middle: {had} of 8 pieces");
    let b = bench(dir, is_online);
    let t = b.done(1).await;
    same(&t, &data);
    assert_eq!(s.ranges("a").len() - before, 8 - had, "only the missing pieces are fetched");
});

/// Run on a disk of 8 MB by `a_full_disk_is_said_plainly`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "started by another test"]
async fn on_a_small_disk() {
    let Ok(dir) = std::env::var("QT_TEST_DIR") else { return };
    let b = bench(Path::new(&dir), is_online);
    let s = Server::start().await;
    let known = File { data: noise(20 * MB), ..Default::default() };
    let unknown = File { no_ranges: true, no_length: true, ..known.clone() };
    for f in [known, unknown] {
        let id = b.engine.enqueue(&file(s.put("a", f), "Full")).unwrap();
        let t = b.end(id).await;
        assert_eq!(t.error.as_deref(), Some("Not enough storage"));
        b.engine.cancel(id).await.unwrap();
    }
    println!("SMALL DISK OK");
}

#[test]
#[cfg(target_os = "linux")]
fn a_full_disk_is_said_plainly() {
    let tmp = tempfile::tempdir().unwrap();
    // A disk only this program sees, made without any rights on the computer.
    let out = std::process::Command::new("unshare")
        .args(["-rm", "sh", "-c", "mount -t tmpfs -o size=8m tmpfs \"$QT_TEST_DIR\" && exec \"$0\" --exact on_a_small_disk --ignored --nocapture"])
        .arg(std::env::current_exe().unwrap())
        .env("QT_TEST_DIR", tmp.path())
        .output();
    match out {
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("unshare:") => {
            eprintln!("skipped: this system allows no private disks")
        }
        Ok(o) => assert!(String::from_utf8_lossy(&o.stdout).contains("SMALL DISK OK"), "{o:?}"),
        Err(_) => eprintln!("skipped: no unshare"),
    }
}
