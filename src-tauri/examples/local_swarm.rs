//! A swarm of one, for trying Roy without the internet.
//!
//!     cargo run --example local_swarm -- /tmp/swarm 200
//!
//! Seeds a folder with the given number of megabytes of noise, runs a tracker for it,
//! and writes `demo.torrent` to open in Roy.

use std::{net::Ipv6Addr, path::PathBuf};

use axum::{Router, routing::get};
use librqbit::{
    AddTorrent, AddTorrentOptions, CreateTorrentOptions, ListenerOptions, Session, SessionOptions,
    create_torrent, spawn_utils::BlockingSpawner,
};
use roy_lib::engine::has_ipv6;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().unwrap_or_else(|| "swarm".into()));
    let mb: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(100);

    let content = dir.join("Demo");
    std::fs::create_dir_all(content.join("Extras"))?;
    let mut x = 88172645463325252u64;
    let mut noise = |len: usize| {
        let mut v = Vec::with_capacity(len + 8);
        while v.len() < len {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            v.extend_from_slice(&x.to_le_bytes());
        }
        v
    };
    std::fs::write(content.join("Film.mkv"), noise(mb * 1024 * 1024))?;
    std::fs::write(content.join("Extras/Notes.txt"), "Hello from the swarm\n")?;

    let seeder = Session::new_with_opts(
        dir.join("unused"),
        SessionOptions {
            dht: None,
            disable_local_service_discovery: true,
            ipv4_only: !has_ipv6(),
            listen: Some(ListenerOptions {
                listen_addr: (Ipv6Addr::UNSPECIFIED, 0).into(),
                ipv4_only: !has_ipv6(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await?;
    let port = seeder.listen_addr().expect("listening").port();

    let mut answer = b"d8:intervali60e5:peers6:\x7f\x00\x00\x01".to_vec();
    answer.extend_from_slice(&port.to_be_bytes());
    answer.push(b'e');
    let tracker = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let announce = format!("http://{}/announce", tracker.local_addr()?);

    let made = create_torrent(
        &content,
        CreateTorrentOptions {
            name: Some("Demo"),
            piece_length: Some(256 * 1024),
            trackers: vec![announce.clone()],
        },
        &BlockingSpawner::new(1),
    )
    .await?;
    let bytes = made.as_bytes()?;
    std::fs::write(dir.join("demo.torrent"), &bytes)?;
    seeder
        .add_torrent(
            AddTorrent::from_bytes(bytes),
            Some(AddTorrentOptions {
                overwrite: true,
                output_folder: Some(content.to_string_lossy().into_owned()),
                disable_trackers: true,
                ..Default::default()
            }),
        )
        .await?;

    println!(
        "magnet:?xt=urn:btih:{}&dn=Demo&tr={announce}",
        made.info_hash().as_string()
    );
    let app = Router::new().route("/announce", get(move || async move { answer }));
    axum::serve(tracker, app).await?;
    Ok(())
}
