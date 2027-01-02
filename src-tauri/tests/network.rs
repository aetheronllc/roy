//! Talks to the real BitTorrent network, so it does not run by default:
//!
//!     cargo test --release --test network -- --ignored --nocapture
//!
//! Finds the current Debian image by its hash alone, with no tracker to help, and reads the
//! beginning of it from strangers.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, Instant},
};

use librqbit_dualstack_sockets::{BindDevice, BindOpts, ConnectOpts, UdpSocket, tcp_connect};
use roy_lib::{
    engine::{Engine, EngineOptions, has_ipv6},
    net::{Route, links},
    settings::{self, RouteKind, Settings},
};
use tokio::time::timeout;

const DIR: &str = "https://cdimage.debian.org/debian-cd/current/amd64/bt-cd/";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn debian_by_hash_alone() {
    debian(Settings::default()).await;
}

/// The network card stands in for a VPN: every socket is tied to it and still has to work.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn debian_through_one_interface() {
    let all = links();
    println!("{all:#?}");
    let route = Route::Direct.client().unwrap();
    assert!(route.get(DIR).send().await.is_ok());
    // The card with the way out, if there are several.
    for link in all.into_iter().filter(|l| l.v4.is_some()) {
        let client = Route::Vpn(link.clone()).client().unwrap();
        if client.get(DIR).send().await.is_err() {
            println!("{} leads nowhere", link.name);
            continue;
        }
        return debian(Settings {
            route: RouteKind::Vpn,
            vpn: link.name,
            ..Default::default()
        })
        .await;
    }
    panic!("no interface leads to the internet");
}

/// Machines at GitHub have virtual networks that lead nowhere. A socket tied to one of them must
/// fail instead of quietly taking the way that works.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the internet"]
async fn a_dead_interface_lets_nothing_out() {
    let host = "cdimage.debian.org:443";
    let mut found = tokio::net::lookup_host(host).await.unwrap();
    let web = found.find(|a| a.is_ipv4()).unwrap();
    // "Where is example.com?", asked of a public name server.
    let question = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x01\0\x01";
    let server: SocketAddr = "8.8.8.8:53".parse().unwrap();
    let wait = Duration::from_secs(10);

    let mut ways = vec![];
    for link in links().into_iter().filter(|l| l.v4.is_some()) {
        let device = BindDevice::new_from_name(&link.name).unwrap();
        let http = Route::Vpn(link.clone()).client().unwrap();
        let http = timeout(wait, http.get(DIR).send()).await;
        let to = ConnectOpts {
            source_port: None,
            bind_device: Some(&device),
        };
        let tcp = timeout(wait, tcp_connect(web, to)).await;
        // The address the engine opens its UDP sockets on.
        let any: SocketAddr = if cfg!(windows) || !has_ipv6() {
            (Ipv4Addr::UNSPECIFIED, 0).into()
        } else {
            (Ipv6Addr::UNSPECIFIED, 0).into()
        };
        let opts = BindOpts {
            request_dualstack: true,
            reuseport: false,
            device: Some(&device),
        };
        let socket = UdpSocket::bind_udp(any, opts).unwrap();
        let udp = timeout(wait, async {
            socket.send_to(question, server).await?;
            socket.recv_from(&mut [0; 512]).await
        })
        .await;
        let ok = [
            matches!(http, Ok(Ok(_))),
            matches!(tcp, Ok(Ok(_))),
            matches!(udp, Ok(Ok(_))),
        ];
        println!("{}: http, tcp, udp: {ok:?}", link.name);
        ways.push(ok);
    }
    assert!(ways.contains(&[true; 3]), "no way out");
    for w in ways {
        assert!(w == [true; 3] || w == [false; 3], "something went around");
    }
}

async fn debian(set: Settings) {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("data");
    std::fs::create_dir(&data).unwrap();
    settings::save(&data.join("settings.json"), &set).unwrap();
    let e = Engine::start(EngineOptions {
        data_dir: data,
        default_folder: d.path().to_owned(),
        public_network: true,
    })
    .await
    .unwrap();
    assert!(!e.blocked());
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
