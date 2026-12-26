//! How much of the first addresses works, and how quickly they come.
use std::time::Instant;
#[tokio::main]
async fn main() {
    let http = qt_net::Http::new().unwrap();
    let yt = qt_youtube::YouTube::new(http.clone());
    for id in ["aqz-KE-bpKQ", "dQw4w9WgXcQ", "jNQXAC9IVRw", "H3Kzh6RrnMc"] {
        let t = Instant::now();
        let Some(d) = yt.quick(&format!("https://www.youtube.com/watch?v={id}")).await else {
            println!("{id} none");
            continue;
        };
        println!("{id} {} options after {} ms", d.options.len(), t.elapsed().as_millis());
        let Some(o) = d.options.iter().find(|o| o.height == 1080).or(d.options.first()) else { continue };
        for (from, to) in [
            (0u64, "1000"),
            (0, ""),
            (0, "1000000"),
            (0, "4000000"),
            (0, "12000000"),
            (1_000_000, ""),
            (1_000_000, "2000000"),
        ] {
            let mut h = d.headers.clone();
            h.push(("Range".into(), format!("bytes={from}-{to}")));
            let r = http.send(&o.url, &h).await;
            println!(
                "   {}p {from}-{to}: {:?} at {} ms",
                o.height,
                r.map(|r| r.status().as_u16()).map_err(|e| e.to_string()),
                t.elapsed().as_millis()
            );
        }
    }
}
