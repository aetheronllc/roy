//! What the tests share: a real seeder, a real HTTP tracker, and ways to wait and compare.

#![allow(dead_code)] // each test file uses its own part

use std::{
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
use roy_lib::engine::{Engine, EngineOptions, Event, Snapshot, Torrent, has_ipv6};
use roy_lib::safety::stored_name;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

pub const MB: usize = 1024 * 1024;

/// Bytes that do not repeat, so a misplaced piece cannot pass for the right one.
pub fn noise(len: usize, mut x: u64) -> Vec<u8> {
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

pub fn sha(b: &[u8]) -> Vec<u8> {
    Sha256::digest(b).to_vec()
}

pub struct Swarm {
    pub dir: TempDir,
    pub torrent_file: PathBuf,
    pub magnet: String,
    pub seeder_port: u16,
    _seeder: Arc<Session>,
}

impl Swarm {
    /// Seeds "Album" with the given files.
    pub async fn new(files: &[(&str, Vec<u8>)]) -> Self {
        Self::with_drops(files, 0).await
    }

    /// The same, but the first few connections to the seeder are cut off.
    pub async fn with_drops(files: &[(&str, Vec<u8>)], mut drops: usize) -> Self {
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

        // Roy's names for disguised programs hold for the whole process, the seeder included.
        let _ = librqbit::STORED_NAME.set(stored_name);
        for (name, _) in files {
            let stored = stored_name(name.into());
            std::fs::rename(content.join(name), content.join(stored)).unwrap();
        }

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
            seeder_port: port,
            _seeder: seeder,
        }
    }

    pub async fn engine(&self) -> Arc<Engine> {
        Engine::start(EngineOptions {
            data_dir: self.dir.path().join("data"),
            default_folder: self.downloads(),
            public_network: false,
        })
        .await
        .unwrap()
    }

    pub fn downloads(&self) -> PathBuf {
        self.dir.path().join("downloads")
    }

    pub fn file(&self) -> &str {
        self.torrent_file.to_str().unwrap()
    }
}

/// Polls like the app does, collecting events, until `ok` holds.
pub async fn wait(
    e: &Arc<Engine>,
    what: &str,
    ok: impl Fn(&Torrent) -> bool,
) -> (Torrent, Vec<Event>) {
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

pub fn read(p: impl AsRef<Path>) -> Vec<u8> {
    std::fs::read(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}
