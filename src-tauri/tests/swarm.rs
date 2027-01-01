//! End-to-end: a real seeder, a real HTTP tracker and the real engine, all on localhost.

use std::{
    collections::HashSet,
    net::Ipv6Addr,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{Router, routing::get};
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerOptions, Session, SessionOptions,
    create_torrent, spawn_utils::BlockingSpawner,
};
use roy_lib::engine::{Engine, EngineOptions, Event, Snapshot, State, Torrent, has_ipv6};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MB: usize = 1024 * 1024;

/// Bytes that do not repeat, so a misplaced piece cannot pass for the right one.
fn noise(len: usize, mut x: u64) -> Vec<u8> {
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.truncate(len);
    v
}

fn sha(b: &[u8]) -> Vec<u8> {
    Sha256::digest(b).to_vec()
}

struct Swarm {
    dir: TempDir,
    torrent_file: PathBuf,
    magnet: String,
    _seeder: Arc<Session>,
}

impl Swarm {
    /// Seeds "Album" with the given files.
    async fn new(files: &[(&str, Vec<u8>)]) -> Self {
        Self::with_drops(files, 0).await
    }

    /// The same, but the first few connections to the seeder are cut off.
    async fn with_drops(files: &[(&str, Vec<u8>)], mut drops: usize) -> Self {
        // RUST_LOG=librqbit=debug explains a failure.
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_test_writer()
            .try_init();
        let dir = tempfile::tempdir().unwrap();
        let content = dir.path().join("seed").join("Album");
        for (name, data) in files {
            let p = content.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        }

        let seeder = Session::new_with_opts(
            dir.path().join("unused"),
            SessionOptions {
                dht: None,
                disable_local_service_discovery: true,
                listen: Some(ListenerOptions {
                    listen_addr: (Ipv6Addr::UNSPECIFIED, 0).into(),
                    ipv4_only: !has_ipv6(),
                    ..Default::default()
                }),
                ipv4_only: !has_ipv6(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let mut port = seeder.listen_addr().unwrap().port();
        if drops > 0 {
            let front = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let behind = std::mem::replace(&mut port, front.local_addr().unwrap().port());
            tokio::spawn(async move {
                while let Ok((mut a, _)) = front.accept().await {
                    if drops > 0 {
                        drops -= 1;
                        continue;
                    }
                    tokio::spawn(async move {
                        let mut b = tokio::net::TcpStream::connect(("127.0.0.1", behind)).await?;
                        tokio::io::copy_bidirectional(&mut a, &mut b).await
                    });
                }
            });
        }

        // The smallest tracker that works: always answers "the seeder".
        let mut answer = b"d8:intervali60e5:peers6:\x7f\x00\x00\x01".to_vec();
        answer.extend_from_slice(&port.to_be_bytes());
        answer.push(b'e');
        let tracker = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let announce = format!("http://{}/announce", tracker.local_addr().unwrap());
        let app = Router::new().route("/announce", get(move || async move { answer }));
        tokio::spawn(async move { axum::serve(tracker, app).await });

        let made = create_torrent(
            &content,
            CreateTorrentOptions {
                name: Some("Album"),
                piece_length: Some(64 * 1024),
                trackers: vec![announce.clone()],
            },
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let bytes = made.as_bytes().unwrap();
        let magnet = format!(
            "magnet:?xt=urn:btih:{}&dn=Album&tr={announce}",
            made.info_hash().as_string()
        );
        let torrent_file = dir.path().join("album.torrent");
        std::fs::write(&torrent_file, &bytes).unwrap();

        let handle = seeder
            .add_torrent(
                AddTorrent::from_bytes(bytes),
                Some(AddTorrentOptions {
                    overwrite: true,
                    output_folder: Some(content.to_str().unwrap().into()),
                    disable_trackers: true,
                    ..Default::default()
                }),
            )
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        handle.wait_until_completed().await.unwrap();
        Self {
            dir,
            torrent_file,
            magnet,
            _seeder: seeder,
        }
    }

    async fn engine(&self) -> Arc<Engine> {
        Engine::start(EngineOptions {
            data_dir: self.dir.path().join("data"),
            default_folder: self.downloads(),
            public_network: false,
        })
        .await
        .unwrap()
    }

    fn downloads(&self) -> PathBuf {
        self.dir.path().join("downloads")
    }

    fn file(&self) -> &str {
        self.torrent_file.to_str().unwrap()
    }
}

/// Polls like the app does, collecting events, until `ok` holds.
async fn wait(e: &Engine, what: &str, ok: impl Fn(&Torrent) -> bool) -> (Torrent, Vec<Event>) {
    let t0 = Instant::now();
    let mut events = vec![];
    loop {
        let snap: Snapshot = e.snapshot();
        events.extend(e.tick(&snap).await);
        if let Some(t) = snap.torrents.iter().find(|t| ok(t)) {
            return (t.clone(), events);
        }
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "no {what}: {:#?}",
            snap.torrents
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn read(p: impl AsRef<Path>) -> Vec<u8> {
    std::fs::read(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_restarts_and_removes() {
    let (a, b) = (noise(5 * MB + 123, 1), noise(777, 2));
    let s = Swarm::new(&[("01 Песня.flac", a.clone()), ("art/cover.jpg", b.clone())]).await;
    let e = s.engine().await;

    let p = e.preview(s.file()).await.unwrap();
    assert_eq!(
        (p.name.as_str(), p.files.len(), p.existing),
        ("Album", 2, None)
    );
    assert!(
        p.files
            .iter()
            .any(|f| f.path == "art/cover.jpg" && f.size == 777)
    );

    // Slow enough to be seen downloading.
    let mut set = e.settings();
    set.down_limit = 4 * MB as u32;
    e.set_settings(set).unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    let (t, _) = wait(&e, "progress", |t| {
        t.state == State::Downloading && t.have > 0
    })
    .await;
    assert!(t.map.is_some());
    let (t, events) = wait(&e, "finish", |t| t.state == State::Seeding).await;
    assert_eq!(
        events,
        [Event::Finished {
            id,
            name: "Album".into()
        }]
    );
    assert!(t.map.is_none() && t.have == t.total && t.finished_at.is_some());

    let root = s.downloads().join("Album");
    assert_eq!(sha(&read(root.join("01 Песня.flac"))), sha(&a));
    assert_eq!(read(root.join("art/cover.jpg")), b);
    assert_eq!(e.location(id).unwrap(), root);
    assert!(e.file(id, 0).unwrap().1);
    assert_eq!(e.preview(s.file()).await.unwrap().existing, Some(id));
    e.pause(id).await.unwrap();
    wait(&e, "done", |t| t.state == State::Done).await;
    e.stop().await;
    drop(e);

    // A new run remembers the torrent, that it was paused, and the settings.
    let e = s.engine().await;
    let (again, events) = wait(&e, "restored", |t| t.state == State::Done).await;
    assert_eq!(
        (again.added_at, again.finished_at),
        (t.added_at, t.finished_at)
    );
    assert!(events.is_empty(), "no second notification: {events:?}");
    assert_eq!(e.settings().down_limit, 4 * MB as u32);

    e.remove(again.id, true).await.unwrap();
    assert!(e.snapshot().torrents.is_empty());
    assert!(!root.exists(), "files are gone");
    assert!(s.downloads().exists(), "the download folder itself stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn magnet_with_chosen_files() {
    let s = Swarm::new(&[
        ("a.bin", noise(MB, 3)),
        ("b.bin", noise(MB, 4)),
        ("c.bin", noise(MB, 5)),
    ])
    .await;
    let e = s.engine().await;
    let p = tokio::time::timeout(Duration::from_secs(20), e.preview(&s.magnet))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(p.files.len(), 3);
    assert!(
        e.add(&p.hash, &s.downloads(), Some(vec![]), false)
            .await
            .is_err()
    );

    let b = p.files.iter().find(|f| f.path == "b.bin").unwrap().id;
    let c = p.files.iter().find(|f| f.path == "c.bin").unwrap().id;
    let id = e
        .add(&p.hash, &s.downloads(), Some(vec![b]), false)
        .await
        .unwrap();
    wait(&e, "b", |t| t.state == State::Seeding).await;
    let d = e.details(id).unwrap();
    assert_eq!(
        d.files
            .iter()
            .filter(|f| f.included)
            .map(|f| f.id)
            .collect::<Vec<_>>(),
        [b]
    );
    assert!(d.magnet.contains("&tr=http"));
    assert!(!e.file(id, c).unwrap().1);

    // Changing your mind later works too.
    e.select_files(id, HashSet::from([b, c])).await.unwrap();
    wait(&e, "c", |t| {
        t.state == State::Seeding && t.total == 2 * MB as u64
    })
    .await;
    assert_eq!(read(s.downloads().join("Album/c.bin")), noise(MB, 5));
}

/// The only seeder hangs up at first. Waiting for the tracker would take a minute.
#[tokio::test(flavor = "multi_thread")]
async fn magnet_survives_a_dropped_connection() {
    let s = Swarm::with_drops(&[("a.bin", noise(MB, 9))], 2).await;
    let e = s.engine().await;
    let t0 = Instant::now();
    let p = tokio::time::timeout(Duration::from_secs(40), e.preview(&s.magnet)).await;
    assert_eq!(p.expect("still waiting").unwrap().files.len(), 1);
    assert!(t0.elapsed() > Duration::from_secs(4), "nothing was dropped");

    // A link that cannot work says so at once.
    let t0 = Instant::now();
    assert!(e.preview("magnet:?dn=nothing").await.is_err());
    assert!(t0.elapsed() < Duration::from_secs(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn plays_the_end_before_it_is_downloaded() {
    let film = noise(24 * MB, 6);
    let s = Swarm::new(&[("film.mkv", film.clone()), ("film.srt", noise(100, 7))]).await;
    let e = s.engine().await;
    let mut set = e.settings();
    set.down_limit = 3 * MB as u32;
    e.set_settings(set).unwrap();
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    let film_id = p.files.iter().find(|f| f.path == "film.mkv").unwrap().id;

    let url = e.stream_url(id, film_id).await.unwrap();
    let from = film.len() - 1000;
    let (head, body) = http_get(&url, &format!("bytes={from}-")).await;
    assert!(head.starts_with("HTTP/1.1 206"), "{head}");
    assert!(
        head.to_lowercase()
            .contains("content-type: video/x-matroska"),
        "{head}"
    );
    assert_eq!(body, film[from..]);
    let t = &e.snapshot().torrents[0];
    assert!(
        t.have < t.total,
        "the end arrived while the rest was still missing"
    );

    // Wrong token: nothing.
    let bad = url.replacen(url.split('/').nth(3).unwrap(), "00", 1);
    assert!(
        http_get(&bad, "bytes=0-")
            .await
            .0
            .starts_with("HTTP/1.1 404")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_rubbish() {
    let s = Swarm::new(&[("a.bin", noise(1000, 8))]).await;
    let e = s.engine().await;
    let junk = s.dir.path().join("junk.torrent");
    std::fs::write(&junk, b"<html>not a torrent</html>").unwrap();
    assert!(e.preview(junk.to_str().unwrap()).await.is_err());
    assert!(e.preview("hello").await.is_err());
    assert!(
        e.add(&"0".repeat(40), &s.downloads(), None, false)
            .await
            .is_err()
    );
    assert!(e.pause(99).await.is_err());
}

async fn http_get(url: &str, range: &str) -> (String, Vec<u8>) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut c = tokio::net::TcpStream::connect(host).await.unwrap();
    let req = format!(
        "GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: {range}\r\nConnection: close\r\n\r\n"
    );
    c.write_all(req.as_bytes()).await.unwrap();
    let mut all = vec![];
    c.read_to_end(&mut all).await.unwrap();
    let cut = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8_lossy(&all[..cut]).into_owned(),
        all[cut + 4..].to_vec(),
    )
}
