//! End-to-end: a real seeder, a real HTTP tracker and the real engine, all on localhost.

mod common;

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use axum::{Router, routing::get};
use common::{MB, Swarm, noise, read, sha, wait};
use roy_lib::engine::{Engine, EngineOptions, Event, State};
use roy_lib::settings::Settings;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

/// A single file goes straight into the download folder, which is the user's and has to stay,
/// even when nothing else is in it.
#[tokio::test(flavor = "multi_thread")]
async fn removing_the_last_file_leaves_the_folder() {
    let s = Swarm::new(&[("a.bin", noise(MB, 21))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    assert!(s.downloads().join("a.bin").exists());
    e.remove(id, true).await.unwrap();
    assert!(!s.downloads().join("a.bin").exists());
    assert!(s.downloads().exists(), "the download folder is gone");
}

/// Another program holds the file: say so instead of pretending it was deleted.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn says_when_a_file_cannot_be_deleted() {
    use std::os::windows::fs::OpenOptionsExt;
    let s = Swarm::new(&[("a.bin", noise(MB, 22)), ("dir/b.bin", noise(MB, 23))]).await;
    let e = s.engine().await;
    let open = |p: &std::path::Path| {
        // Reading and writing by others is fine, deleting is not: what most players do.
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(p)
            .unwrap()
    };
    for stays in [true, false] {
        let p = e.preview(s.file()).await.unwrap();
        let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
        wait(&e, "finish", |t| t.state == State::Seeding).await;
        let held = open(&s.downloads().join("Album/dir/b.bin"));
        if stays {
            let err = e.remove(id, true).await.unwrap_err().to_string();
            assert!(err.contains("in use") && err.contains("b.bin"), "{err}");
            assert!(
                e.snapshot().torrents.is_empty() && !s.downloads().join("Album/a.bin").exists()
            );
            drop(held);
        } else {
            // Let go a moment later, like a player that is just closing.
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(500)).await;
                drop(held);
            });
            e.remove(id, true).await.unwrap();
            assert!(!s.downloads().join("Album").exists());
        }
    }
}

/// One Roy shares a folder, another gets it. The original is never touched.
#[tokio::test(flavor = "multi_thread")]
async fn shares_own_files() {
    let s = Swarm::new(&[("unused", noise(10, 1))]).await;
    let mine = s.dir.path().join("Отпуск 2026");
    std::fs::create_dir_all(mine.join("видео")).unwrap();
    // Exactly two pieces, then an empty file at the very end: both are easy to get wrong.
    let video = noise(128 * 1024, 11);
    std::fs::write(mine.join("видео/море.mp4"), &video).unwrap();
    std::fs::write(mine.join("я.txt"), "").unwrap();
    std::fs::write(mine.join("Thumbs.db"), "junk").unwrap();

    let a = s.engine().await;
    let id = a.share(mine.clone(), Default::default()).await.unwrap();
    let (t, _) = wait(&a, "sharing", |t| t.state == State::Seeding).await;
    assert!(t.shared && t.name == "Отпуск 2026" && t.have == video.len() as u64);
    assert_eq!(
        a.share(mine.clone(), Default::default()).await.unwrap(),
        id,
        "not twice"
    );
    assert_eq!(a.details(id).unwrap().files.len(), 2, "no junk");

    // The receiver learns the address from a tracker in the link.
    let port = a.listen_port().unwrap();
    let mut answer = b"d8:intervali60e5:peers6:\x7f\x00\x00\x01".to_vec();
    answer.extend_from_slice(&port.to_be_bytes());
    answer.push(b'e');
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let link = format!(
        "{}&tr=http://{}/a",
        a.details(id).unwrap().magnet,
        l.local_addr().unwrap()
    );
    let app = Router::new().route("/a", get(move || async move { answer }));
    tokio::spawn(async move { axum::serve(l, app).await });
    let b = Engine::start(EngineOptions {
        data_dir: s.dir.path().join("data-b"),
        default_folder: s.dir.path().join("b"),
        public_network: false,
    })
    .await
    .unwrap();
    let p = b.preview(&link).await.unwrap();
    b.add(&p.hash, &s.dir.path().join("b"), None, false)
        .await
        .unwrap();
    wait(&b, "the copy", |t| t.state == State::Seeding).await;
    assert_eq!(
        read(s.dir.path().join("b/Отпуск 2026/видео/море.mp4")),
        video
    );
    b.stop().await;

    // Roy refuses to delete what is not its own.
    assert!(a.remove(id, true).await.is_err());
    a.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_original_is_left_alone() {
    let s = Swarm::new(&[("a.bin", noise(MB, 12))]).await;
    let mine = s.dir.path().join("mine/Album");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("a.bin"), noise(MB, 12)).unwrap();
    let e = s.engine().await;
    let id = e.share(mine.clone(), Default::default()).await.unwrap();
    wait(&e, "sharing", |t| t.state == State::Seeding).await;
    e.stop().await;
    drop(e);

    // Shorter than before: an ordinary download would be stretched back to its full size.
    let edited = [noise(MB - 100, 12), vec![0; 50]].concat();
    std::fs::write(mine.join("a.bin"), &edited).unwrap();
    // Without the saved bitmap the engine checks the files again.
    for f in std::fs::read_dir(s.dir.path().join("data/session")).unwrap() {
        let f = f.unwrap().path();
        if f.extension().is_some_and(|x| x == "bitv") {
            std::fs::remove_file(f).unwrap();
        }
    }
    let e = s.engine().await;
    let (t, _) = wait(&e, "the warning", |t| t.state == State::Error).await;
    assert!(t.error.unwrap().contains("share them again"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        read(mine.join("a.bin")),
        edited,
        "an edited original stays as it is"
    );
    e.remove(id, false).await.unwrap();
    assert!(mine.join("a.bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_mode_follows_the_clock() {
    let s = Swarm::new(&[("a", noise(10, 1))]).await;
    let e = s.engine().await;
    let slow = || e.snapshot().slow;
    e.follow_clock(600);
    assert!(!slow(), "no schedule yet");
    let set = Settings {
        slow_auto: true,
        slow_from: 540,
        slow_to: 1080,
        ..e.settings()
    };
    e.set_settings(set).unwrap();
    e.follow_clock(600);
    assert!(slow());
    // By hand in between, until the next border.
    e.set_settings(Settings {
        slow: false,
        ..e.settings()
    })
    .unwrap();
    e.follow_clock(601);
    assert!(!slow());
    e.follow_clock(1080);
    assert!(!slow());
    e.follow_clock(540);
    assert!(slow());
    e.set_settings(Settings {
        slow_auto: false,
        ..e.settings()
    })
    .unwrap();
    e.follow_clock(700);
    assert!(!slow());
    // Switched on by hand and no schedule: nobody interferes.
    e.set_settings(Settings {
        slow: true,
        ..e.settings()
    })
    .unwrap();
    e.follow_clock(1300);
    assert!(slow());
}

#[test]
fn free_space_of_a_folder_to_be() {
    let d = tempfile::tempdir().unwrap();
    assert!(Engine::free_space(&d.path().join("not/yet/there")).unwrap() > 0);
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

/// Two at a time: the third waits, moves up when a place is free, and can jump the queue.
#[tokio::test(flavor = "multi_thread")]
async fn downloads_take_turns() {
    let swarms = [
        Swarm::new(&[("a.bin", noise(6 * MB, 31))]).await,
        Swarm::new(&[("b.bin", noise(6 * MB, 32))]).await,
        Swarm::new(&[("c.bin", noise(6 * MB, 33))]).await,
    ];
    let e = swarms[0].engine().await;
    e.set_settings(Settings {
        down_limit: 2 * MB as u32,
        max_active: 1,
        ..e.settings()
    })
    .unwrap();
    let mut ids = vec![];
    for (i, s) in swarms.iter().enumerate() {
        let hash = e.preview(s.file()).await.unwrap().hash;
        let folder = swarms[0].downloads().join(i.to_string());
        ids.push(e.add(&hash, &folder, None, false).await.unwrap());
    }
    let state = |id: usize| {
        let snap = e.snapshot();
        snap.torrents.iter().find(|t| t.id == id).unwrap().state
    };
    wait(&e, "first", |t| {
        t.id == ids[0] && t.state == State::Downloading
    })
    .await;
    for id in &ids[1..] {
        wait(&e, "waiting", |t| t.id == *id && t.state == State::Queued).await;
    }

    // The user's own pause takes it out of the queue, and resuming puts it back.
    e.pause(ids[1]).await.unwrap();
    assert_eq!(state(ids[1]), State::Paused);
    e.resume(ids[1]).await.unwrap();
    assert_eq!(state(ids[1]), State::Queued);

    // Out of turn.
    e.start_now(ids[2]).await.unwrap();
    wait(&e, "third", |t| {
        t.id == ids[2] && t.state == State::Downloading
    })
    .await;
    assert_eq!(state(ids[1]), State::Queued);

    wait(&e, "second", |t| {
        t.id == ids[1] && t.state == State::Downloading
    })
    .await;
    wait(&e, "the end", |t| {
        t.id == ids[1] && t.state == State::Seeding
    })
    .await;

    // What is on the disk already has nothing to wait for.
    e.remove(ids[1], false).await.unwrap();
    e.set_settings(Settings {
        max_active: 1,
        ..e.settings()
    })
    .unwrap();
    let hash = e.preview(swarms[1].file()).await.unwrap().hash;
    let folder = swarms[0].downloads().join("1");
    let id = e.add(&hash, &folder, None, false).await.unwrap();
    wait(&e, "no wait", |t| t.id == id && t.state == State::Seeding).await;
}

/// The queue survives a restart, and a lower limit sends the newest back to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_lower_limit_pauses_the_newest() {
    let swarms = [
        Swarm::new(&[("a.bin", noise(8 * MB, 34))]).await,
        Swarm::new(&[("b.bin", noise(8 * MB, 35))]).await,
    ];
    let e = swarms[0].engine().await;
    e.set_settings(Settings {
        down_limit: MB as u32,
        ..e.settings()
    })
    .unwrap();
    let mut ids = vec![];
    for (i, s) in swarms.iter().enumerate() {
        let hash = e.preview(s.file()).await.unwrap().hash;
        let folder = swarms[0].downloads().join(i.to_string());
        ids.push(e.add(&hash, &folder, None, false).await.unwrap());
        wait(&e, "start", |t| {
            t.id == ids[i] && t.state == State::Downloading
        })
        .await;
    }
    e.set_settings(Settings {
        max_active: 1,
        ..e.settings()
    })
    .unwrap();
    let queued = |t: &roy_lib::engine::Torrent| t.id == ids[1] && t.state == State::Queued;
    wait(&e, "queued", queued).await;
    e.stop().await;
    drop(e);

    let e = swarms[0].engine().await;
    wait(&e, "first again", |t| {
        t.id == ids[0] && t.state == State::Downloading
    })
    .await;
    wait(&e, "still queued", queued).await;
    e.set_settings(Settings {
        max_active: 0,
        ..e.settings()
    })
    .unwrap();
    wait(&e, "both", |t| {
        t.id == ids[1] && t.state == State::Downloading
    })
    .await;
}

/// Windows asks before it runs a program with this mark.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn downloads_are_marked_as_coming_from_the_internet() {
    let s = Swarm::new(&[("setup.exe", noise(MB, 41)), ("dir/b.bin", noise(MB, 42))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    for f in ["setup.exe", "dir/b.bin"] {
        let f = s.downloads().join("Album").join(f);
        let mark = read(format!("{}:Zone.Identifier", f.display()));
        assert!(mark.ends_with(b"ZoneId=3\r\n"), "{}", f.display());
    }
    // The mark is beside the contents, so the torrent still checks out after a restart.
    assert_eq!(read(s.downloads().join("Album/setup.exe")), noise(MB, 41));
    e.stop().await;
    drop(e);
    let e = s.engine().await;
    wait(&e, "whole", |t| t.id == id && t.state == State::Seeding).await;
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn downloads_are_quarantined() {
    let s = Swarm::new(&[("a.bin", noise(MB, 41)), ("b.bin", noise(MB, 42))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let f = s.downloads().join("Album/a.bin");
    let mark = xattr::get(f, "com.apple.quarantine").unwrap().unwrap();
    assert!(mark.ends_with(b";Roy;"));
}
