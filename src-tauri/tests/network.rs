//! Talks to the real BitTorrent network, so it does not run by default:
//!
//!     cargo test --release --test network -- --ignored --nocapture
//!
//! Finds the current Debian image by its hash alone, with no tracker to help, and reads the
//! beginning of it from strangers.

use std::time::{Duration, Instant};

use roy_lib::{
    engine::{Engine, EngineOptions},
    settings::Settings,
};
use tokio::time::timeout;

const DIR: &str = "https://cdimage.debian.org/debian-cd/current/amd64/bt-cd/";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn debian_by_hash_alone() {
    let d = tempfile::tempdir().unwrap();
    let e = Engine::start(EngineOptions {
        data_dir: d.path().join("data"),
        default_folder: d.path().to_owned(),
        public_network: true,
    })
    .await
    .unwrap();
    e.set_settings(Settings {
        down_limit: 5 << 20,
        ..e.settings()
    })
    .unwrap();

    let page = reqwest::get(DIR).await.unwrap().text().await.unwrap();
    let name = page
        .split('"')
        .find(|s| s.starts_with("debian-1") && s.ends_with("-netinst.iso.torrent"))
        .expect("Debian's page has changed");
    let web = e.preview(&format!("{DIR}{name}")).await.unwrap();
    println!("{} is {}", web.name, web.hash);
    e.forget_preview(&web.hash);

    let t0 = Instant::now();
    let magnet = format!("magnet:?xt=urn:btih:{}", web.hash);
    let found = timeout(Duration::from_secs(180), e.preview(&magnet))
        .await
        .expect("nobody answered")
        .unwrap();
    println!("found through DHT in {:?}", t0.elapsed());
    assert_eq!((found.name, found.total), (web.name, web.total));

    let id = e.add(&web.hash, d.path(), None, false).await.unwrap();
    let url = e.stream_url(id, 0).await.unwrap();
    let start = reqwest::Client::new()
        .get(url)
        .header("Range", "bytes=0-1048575")
        .send();
    let start = timeout(Duration::from_secs(180), async {
        start.await.unwrap().bytes().await
    })
    .await
    .expect("nobody sent anything")
    .unwrap();
    println!("first megabyte in {:?}", t0.elapsed());
    assert_eq!(start.len(), 1 << 20);
    assert_eq!(
        &start[32769..32774],
        b"CD001",
        "the signature of a disc image"
    );
    e.remove(id, true).await.unwrap();
}
