//! "Only through the VPN" and "only through the proxy" have to hold whatever happens.
//!
//! How trackers are asked is set for the whole process, so these tests take turns.

mod common;

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use axum::{Router, routing::get};
use common::{MB, Swarm, noise, read, wait};
use roy_lib::{
    engine::{Engine, State},
    net::check_proxy,
    settings::{RouteKind, Settings},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{Mutex, mpsc},
};

static TURN: Mutex<()> = Mutex::const_new(());

/// The next engine with other settings, started the way the app does it.
async fn again(s: &Swarm, e: Arc<Engine>, set: Settings) -> Arc<Engine> {
    e.set_settings(set).unwrap();
    assert!(e.outdated());
    e.stop().await;
    let rest = e.leave();
    drop(e);
    let e = s.engine().await;
    e.take_over(rest);
    assert!(!e.outdated());
    e
}

/// Bytes with their number in front, which is how SOCKS writes everything.
async fn counted(c: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0; c.read_u8().await? as usize];
    c.read_exact(&mut b).await?;
    Ok(b)
}

/// A SOCKS5 proxy that knows places nobody else does: `tracker.invalid` and 203.0.113.7.
/// Returns its address and everywhere it was asked to go.
async fn proxy(
    tracker: SocketAddr,
    seeder: SocketAddr,
    login: Option<(&'static str, &'static str)>,
) -> (SocketAddr, mpsc::UnboundedReceiver<String>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                assert_eq!(c.read_u8().await?, 5);
                let methods = counted(&mut c).await?;
                if let Some((user, pass)) = login {
                    let known = methods.contains(&2);
                    c.write_all(&[5, if known { 2 } else { 255 }]).await?;
                    c.read_u8().await?; // the version of the login
                    let (u, p) = (counted(&mut c).await?, counted(&mut c).await?);
                    let ok = u == user.as_bytes() && p == pass.as_bytes();
                    c.write_all(&[1, u8::from(!ok)]).await?;
                    if !ok {
                        return Ok(());
                    }
                } else {
                    c.write_all(&[5, 0]).await?;
                }
                let mut ask = [0; 4];
                c.read_exact(&mut ask).await?;
                let host = match ask[3] {
                    1 => {
                        let mut ip = [0; 4];
                        c.read_exact(&mut ip).await?;
                        std::net::Ipv4Addr::from(ip).to_string()
                    }
                    3 => String::from_utf8_lossy(&counted(&mut c).await?).into_owned(),
                    _ => "something else".into(),
                };
                let port = c.read_u16().await?;
                let _ = tx.send(format!("{host}:{port}"));
                let to = match host.as_str() {
                    "tracker.invalid" => tracker,
                    "203.0.113.7" => seeder,
                    _ => return Ok(()),
                };
                let mut there = TcpStream::connect(to).await?;
                c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
                tokio::io::copy_bidirectional(&mut c, &mut there).await?;
                std::io::Result::Ok(())
            });
        }
    });
    (addr, rx)
}

struct Places {
    swarm: Swarm,
    magnet: String,
    tracker: SocketAddr,
    /// How often the HTTP tracker was asked.
    asked: Arc<AtomicUsize>,
    /// A UDP tracker that only listens.
    udp: UdpSocket,
}

/// A torrent whose HTTP tracker sends everyone to `seeder`, None being the real one.
async fn places(tracker_name: &str, seeder: Option<[u8; 4]>) -> Places {
    let swarm = Swarm::new(&[("a.bin", noise(MB, 51)), ("b.bin", noise(MB, 52))]).await;
    let asked = Arc::new(AtomicUsize::new(0));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tracker = l.local_addr().unwrap();
    let mut answer = b"d8:intervali60e5:peers6:".to_vec();
    answer.extend(seeder.unwrap_or([127, 0, 0, 1]));
    answer.extend(swarm.seeder_port.to_be_bytes());
    answer.push(b'e');
    let n = asked.clone();
    let app = Router::new().route(
        "/announce",
        get(move || async move {
            n.fetch_add(1, Relaxed);
            answer
        }),
    );
    tokio::spawn(async move { axum::serve(l, app).await });
    let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let hash = swarm.magnet.split("&dn").next().unwrap().to_owned();
    let magnet = format!(
        "{hash}&tr=http://{tracker_name}:{}/announce&tr=udp://{}/announce",
        tracker.port(),
        udp.local_addr().unwrap(),
    );
    Places {
        swarm,
        magnet,
        tracker,
        asked,
        udp,
    }
}

impl Places {
    #[cfg(not(windows))]
    /// Forgets what the UDP tracker was asked so far.
    async fn forget(&self) {
        while self.udp_asked(Duration::from_millis(300)).await {}
    }

    async fn udp_asked(&self, within: Duration) -> bool {
        let mut b = [0; 99];
        tokio::time::timeout(within, self.udp.recv(&mut b))
            .await
            .is_ok()
    }
}

/// The tracker's name and the seeder's address mean nothing outside the proxy, so getting the
/// files proves that everything went through it, the lookup of the name included.
#[tokio::test(flavor = "multi_thread")]
async fn a_proxy_carries_everything_or_nothing() {
    let _turn = TURN.lock().await;
    let p = places("tracker.invalid", Some([203, 0, 113, 7])).await;
    let seeder = ([127, 0, 0, 1], p.swarm.seeder_port).into();
    let (proxy, mut went) = proxy(p.tracker, seeder, Some(("me", "s@c:re/т%40"))).await;

    let e = p.swarm.engine().await;
    assert!(e.listen_port().is_some());
    let set = Settings {
        route: RouteKind::Proxy,
        proxy: proxy.to_string(),
        proxy_user: "me".into(),
        proxy_pass: "s@c:re/т%40".into(),
        ..e.settings()
    };
    check_proxy(&set).await.unwrap();
    let wrong = Settings {
        proxy_pass: "guess".into(),
        ..set.clone()
    };
    assert!(check_proxy(&wrong).await.is_err());

    let e = again(&p.swarm, e, set).await;
    assert_eq!(e.listen_port(), None, "nobody can connect around the proxy");
    let found = tokio::time::timeout(Duration::from_secs(20), e.preview(&p.magnet))
        .await
        .expect("no answer through the proxy")
        .unwrap();
    e.add(&found.hash, &p.swarm.downloads(), None, false)
        .await
        .unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    let got = read(p.swarm.downloads().join("Album/b.bin"));
    assert_eq!(got, noise(MB, 52));
    assert!(
        !p.udp_asked(Duration::from_secs(1)).await,
        "UDP went around"
    );
    let mut all = vec![];
    while let Ok(place) = went.try_recv() {
        all.push(place);
    }
    assert!(all.iter().any(|a| a.starts_with("tracker.invalid:")));
    assert!(all.iter().any(|a| a.starts_with("203.0.113.7:")));
    e.stop().await;
}

/// The same torrent without a proxy does ask the UDP tracker, so the test above can fail.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_proxy_udp_trackers_are_asked() {
    let _turn = TURN.lock().await;
    let p = places("127.0.0.1", None).await;
    let e = p.swarm.engine().await;
    e.preview(&p.magnet).await.unwrap();
    let found = e.preview(&p.magnet).await.unwrap();
    e.add(&found.hash, &p.swarm.downloads(), None, false)
        .await
        .unwrap();
    assert!(p.udp_asked(Duration::from_secs(10)).await);
    e.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_vpn_nothing_goes_out() {
    let _turn = TURN.lock().await;
    let p = places("127.0.0.1", None).await;
    let e = p.swarm.engine().await;
    // Read while the network was there, added after it was gone.
    let found = e.preview(&p.magnet).await.unwrap();
    let before = p.asked.load(Relaxed);
    let direct = e.settings();
    let vpn = Settings {
        route: RouteKind::Vpn,
        vpn: "no-such-vpn".into(),
        ..direct.clone()
    };
    let e = again(&p.swarm, e, vpn).await;
    assert!(e.blocked() && e.snapshot().blocked);
    assert_eq!(e.listen_port(), None);
    let id = e
        .add(&found.hash, &p.swarm.downloads(), None, false)
        .await
        .unwrap();
    let refused = e.preview(&p.magnet).await.unwrap_err().to_string();
    assert!(refused.contains("the VPN or proxy is off"), "{refused}");
    let web = format!("http://{}/a.torrent", p.tracker);
    assert!(e.preview(&web).await.is_err());
    tokio::time::sleep(Duration::from_secs(4)).await;
    let t = &e.snapshot().torrents[0];
    assert_eq!((t.id, t.state, t.have), (id, State::Downloading, 0));
    assert_eq!(p.asked.load(Relaxed), before, "the tracker was asked");

    // The way is open again: the download goes on by itself.
    let e = again(&p.swarm, e, direct).await;
    wait(&e, "finish", |t| t.id == id && t.state == State::Seeding).await;
    assert!(p.asked.load(Relaxed) > before);
    e.stop().await;
}

/// Tied to a network card, Roy cannot even reach its own computer, where the seeder is.
#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn sockets_stay_on_the_chosen_interface() {
    use roy_lib::net::{Route, links};
    let _turn = TURN.lock().await;
    let Some(link) = links().into_iter().find(|l| l.v4.is_some()) else {
        return eprintln!("no network card here, nothing to check");
    };
    let p = places("127.0.0.1", None).await;
    let e = p.swarm.engine().await;
    let found = e.preview(&p.magnet).await.unwrap();
    let before = p.asked.load(Relaxed);
    let set = Settings {
        route: RouteKind::Vpn,
        vpn: link.name.clone(),
        ..e.settings()
    };
    let e = again(&p.swarm, e, set).await;
    assert_eq!(e.route(), &Route::Vpn(link));
    assert!(e.listen_port().is_some());
    p.forget().await;
    e.add(&found.hash, &p.swarm.downloads(), None, false)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(e.snapshot().torrents[0].have, 0);
    assert_eq!(p.asked.load(Relaxed), before);
    // macOS lets UDP through to the computer itself whatever it is tied to. That it lets nothing
    // out is checked in network.rs, with an interface that leads nowhere.
    if !cfg!(target_os = "macos") {
        assert!(!p.udp_asked(Duration::from_millis(1)).await);
    }
    e.stop().await;
}

/// A new engine gets the chosen port back from the one before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_the_port() {
    let _turn = TURN.lock().await;
    let s = Swarm::new(&[("a.bin", noise(MB, 61))]).await;
    let e = s.engine().await;
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut set = Settings {
        port,
        ..e.settings()
    };
    let mut e = again(&s, e, set.clone()).await;
    for upnp in [true, false, true] {
        assert_eq!(e.listen_port(), Some(port));
        set.upnp = !upnp;
        e = again(&s, e, set.clone()).await;
    }
    assert_eq!(e.listen_port(), Some(port));
    e.stop().await;
}

/// The network may change right when the user pauses something. The pause has to stick.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_survives_a_restart_at_the_wrong_moment() {
    let _turn = TURN.lock().await;
    let s = Swarm::new(&[("a.bin", noise(20 * MB, 71)), ("b.bin", noise(MB, 72))]).await;
    let mut e = s.engine().await;
    let hash = e.preview(s.file()).await.unwrap().hash;
    let id = e.add(&hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    let mut set = e.settings();
    for just_before in [true, false, true, false, false, false] {
        if just_before {
            e.pause(id).await.unwrap();
        }
        set.upnp = !set.upnp;
        e = again(&s, e, set.clone()).await;
        if !just_before {
            e.pause(id).await.unwrap(); // the files are still being checked
        }
        wait(&e, "paused", |t| t.state == State::Done).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        wait(&e, "still paused", |t| t.state == State::Done).await;
        e.resume(id).await.unwrap();
        wait(&e, "on again", |t| t.state == State::Seeding).await;
    }
    e.stop().await;
}
