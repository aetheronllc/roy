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

/// The folder is the only thing that changes: progress, number and pause stay.
#[tokio::test(flavor = "multi_thread")]
async fn moves_to_another_folder() {
    let files = [
        ("01.flac", noise(20 * MB, 81)),
        ("art/cover.jpg", noise(777, 82)),
    ];
    let s = Swarm::new(&files).await;
    let e = s.engine().await;
    e.set_settings(Settings {
        down_limit: 4 * MB as u32,
        ..e.settings()
    })
    .unwrap();
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();

    // Half way through.
    let (before, _) = wait(&e, "progress", |t| {
        t.state == State::Downloading && t.have > 6 * MB as u64
    })
    .await;
    let new = s.dir.path().join("Другая папка");
    e.move_to(id, &new).unwrap();
    assert!(e.move_to(id, &new).is_err(), "one at a time");
    let (t, _) = wait(&e, "moved", |t| {
        t.moving.is_none() && t.folder == new.join("Album")
    })
    .await;
    assert!(t.id == id && !s.downloads().join("Album").exists());
    let (t, _) = wait(&e, "goes on", |t| {
        t.state == State::Downloading && t.have > 0
    })
    .await;
    assert!(t.have >= before.have, "{} < {}", t.have, before.have);
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    assert_eq!(read(new.join("Album/01.flac")), files[0].1);

    // Files of the same name are left alone, and so is the torrent.
    let taken = s.dir.path().join("taken");
    std::fs::create_dir_all(taken.join("Album")).unwrap();
    std::fs::write(taken.join("Album/01.flac"), "mine").unwrap();
    e.move_to(id, &taken).unwrap();
    let (_, news) = wait(&e, "gives up", |t| t.moving.is_none()).await;
    assert_eq!(read(taken.join("Album/01.flac")), b"mine");
    let mut news = news;
    while news.is_empty() {
        tokio::time::sleep(Duration::from_millis(50)).await;
        news = e.tick(&e.snapshot()).await;
    }
    assert!(matches!(&news[0], Event::Trouble { error, .. } if error.contains("01.flac")));

    // A paused one stays paused, also after a restart.
    e.pause(id).await.unwrap();
    wait(&e, "pause", |t| t.state == State::Done).await;
    e.move_to(id, &s.downloads()).unwrap();
    let home = s.downloads().join("Album");
    wait(&e, "home", |t| {
        t.moving.is_none() && t.folder == home && t.state == State::Done
    })
    .await;
    assert!(!new.join("Album").exists());
    e.stop().await;
    drop(e);
    let e = s.engine().await;
    let (t, _) = wait(&e, "restored", |t| t.state == State::Done).await;
    assert_eq!(t.folder, home);
}

/// The files are being checked again, or are just about to be. Moving waits for that.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_waits_for_a_check() {
    let s = Swarm::new(&[("a.bin", noise(150 * MB, 93)), ("b.bin", noise(MB, 94))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    for (i, pause) in [0, 2, 10, 40, 120].into_iter().enumerate() {
        let checking = tokio::spawn({
            let e = e.clone();
            async move { e.recheck(id).await }
        });
        tokio::time::sleep(Duration::from_millis(pause)).await;
        let to = s.dir.path().join(format!("place {i}"));
        // At that instant it may be out of the list, then the button is not there either.
        while e.move_to(id, &to).is_err() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let to = to.join("Album");
        let (_, news) = wait(&e, "moved", |t| {
            t.moving.is_none() && t.folder == to && t.state == State::Seeding
        })
        .await;
        assert!(news.is_empty(), "after {pause} ms: {news:?}");
        checking.await.unwrap().unwrap();
    }
}

/// Killed between taking the torrent out and putting it back.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_cut_short_is_finished_on_the_next_start() {
    let s = Swarm::new(&[("a.bin", noise(MB, 83)), ("b.bin", noise(MB, 84))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    let (old, new) = (s.downloads().join("Album"), s.dir.path().join("new/Album"));
    e.remove(id, false).await.unwrap();
    e.stop().await;
    drop(e);
    // One file is there already, the other is not.
    std::fs::create_dir_all(&new).unwrap();
    std::fs::rename(old.join("a.bin"), new.join("a.bin")).unwrap();
    let note = serde_json::json!({
        "id": id, "hash": p.hash, "folder": new, "from": old, "files": ["a.bin", "b.bin"],
        "torrent": base64(&read(&s.torrent_file)),
    });
    std::fs::write(s.dir.path().join("data/moving.json"), note.to_string()).unwrap();
    let e = s.engine().await;
    let (t, _) = wait(&e, "put back", |t| t.state == State::Seeding).await;
    assert_eq!((t.id, &t.folder), (id, &new));
    assert!(!s.dir.path().join("data/moving.json").exists());
}

fn base64(b: &[u8]) -> String {
    use ::base64::{Engine, prelude::BASE64_STANDARD};
    BASE64_STANDARD.encode(b)
}

#[tokio::test(flavor = "multi_thread")]
async fn finished_downloads_go_to_their_folder() {
    let s = Swarm::new(&[("a.bin", noise(MB, 85))]).await;
    let e = s.engine().await;
    let done = s.dir.path().join("done");
    e.set_settings(Settings {
        done_folder: done.clone(),
        ..e.settings()
    })
    .unwrap();
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "put away", |t| t.folder == done && t.moving.is_none()).await;
    assert_eq!(read(done.join("a.bin")), noise(MB, 85));
    assert!(s.downloads().exists() && !s.downloads().join("a.bin").exists());
    e.remove(id, true).await.unwrap();

    // Put somewhere else by hand: it stays there.
    let p = e.preview(s.file()).await.unwrap();
    let other = s.dir.path().join("other");
    e.add(&p.hash, &other, None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (t, _) = wait(&e, "stays", |t| t.moving.is_none()).await;
    assert_eq!(t.folder, other);
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_again_and_repairs() {
    let s = Swarm::new(&[("a.bin", noise(3 * MB, 86)), ("b.bin", noise(MB, 87))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    let f = s.downloads().join("Album/a.bin");
    let mut bytes = read(&f);
    bytes[2 * MB..2 * MB + 9].fill(0);
    std::fs::write(&f, bytes).unwrap();
    e.recheck(id).await.unwrap();
    // The damage may be mended before anyone sees it, so only the result counts.
    wait(&e, "repair", |t| t.state == State::Seeding).await;
    assert_eq!(read(f), noise(3 * MB, 86));
}

#[tokio::test(flavor = "multi_thread")]
async fn trackers_can_be_changed() {
    let s = Swarm::new(&[("a.bin", noise(MB, 88))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let real = p.hash.clone();
    let id = e.add(&p.hash, &s.downloads(), None, true).await.unwrap();
    wait(&e, "pause", |t| t.state == State::Paused).await;
    let good = e.details(id).unwrap().trackers;
    assert_eq!(good.len(), 1);

    // Nobody to ask: nothing arrives.
    e.set_trackers(id, vec![]).await.unwrap();
    assert!(e.details(id).unwrap().trackers.is_empty());
    e.resume(id).await.unwrap();
    wait(&e, "start", |t| t.state == State::Downloading).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(e.snapshot().torrents[0].have, 0);

    for bad in [
        "nonsense",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "http://",
    ] {
        assert!(e.set_trackers(id, vec![bad.into()]).await.is_err(), "{bad}");
    }
    let list = vec![
        good[0].clone(),
        " udp://127.0.0.1:1/announce ".into(),
        good[0].clone(),
    ];
    e.set_trackers(id, list).await.unwrap();
    let (t, _) = wait(&e, "finish", |t| t.state == State::Seeding).await;
    assert_eq!((t.id, t.hash), (id, real));
    e.stop().await;
    drop(e);
    let e = s.engine().await;
    wait(&e, "restored", |t| t.state == State::Seeding).await;
    assert_eq!(
        e.details(id).unwrap().trackers.len(),
        2,
        "kept after a restart"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn one_torrent_can_be_slower() {
    let s = Swarm::new(&[("a.bin", noise(6 * MB, 89))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, true).await.unwrap();
    e.set_limits(id, MB as u32, 0).unwrap();
    wait(&e, "pause", |t| t.state == State::Paused).await;
    e.resume(id).await.unwrap();
    wait(&e, "start", |t| t.have > 0).await;
    let t0 = Instant::now();
    tokio::time::sleep(Duration::from_secs(2)).await;
    wait(&e, "still going", |t| {
        t.have < 5 * MB as u64 && t.state == State::Downloading
    })
    .await;
    // Off again, while it runs.
    e.set_limits(id, 0, 0).unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;
    assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
}

/// Another disk: the files are copied, while the torrent goes on seeding. /dev/shm is one
/// that every Linux has.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn moves_to_another_disk() {
    use std::os::unix::fs::MetadataExt;
    let s = Swarm::new(&[("a.bin", noise(300 * MB, 91)), ("dir/b.bin", noise(MB, 92))]).await;
    let Ok(disk) = tempfile::tempdir_in("/dev/shm") else {
        return eprintln!("no second disk here");
    };
    let dev = |p: &std::path::Path| std::fs::metadata(p).unwrap().dev();
    assert_ne!(dev(disk.path()), dev(s.dir.path()));
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let id = e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    wait(&e, "finish", |t| t.state == State::Seeding).await;

    // Cancelled on the way: nothing is left behind.
    e.move_to(id, disk.path()).unwrap();
    wait(&e, "copying", |t| {
        t.moving.is_some_and(|m| m > 0.0) && t.state == State::Seeding
    })
    .await;
    e.cancel_move(id).unwrap();
    let (t, news) = wait(&e, "stop", |t| t.moving.is_none()).await;
    assert!(news.is_empty() && t.folder == s.downloads().join("Album"));
    assert_eq!(std::fs::read_dir(disk.path()).unwrap().count(), 0);

    // Closed on the way: goes on by itself next time.
    e.move_to(id, disk.path()).unwrap();
    wait(&e, "copying", |t| t.moving.is_some_and(|m| m > 0.0)).await;
    e.stop().await;
    drop(e);
    let e = s.engine().await;
    let new = disk.path().join("Album");
    wait(&e, "moved", |t| t.moving.is_none() && t.folder == new).await;
    wait(&e, "seeding", |t| t.state == State::Seeding).await;
    assert_eq!(read(new.join("a.bin")), noise(300 * MB, 91));
    assert!(!s.downloads().join("Album").exists());
    let left: Vec<_> = walkdir::WalkDir::new(disk.path())
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(left.len(), 5, "{left:?}");
}

/// A qBittorrent with one finished torrent, one half done, one whose files are gone.
#[tokio::test(flavor = "multi_thread")]
async fn takes_over_from_qbittorrent() {
    use roy_lib::import::Shape;
    let whole = Swarm::new(&[("a.bin", noise(3 * MB, 93)), ("b.bin", noise(MB, 94))]).await;
    let half = Swarm::new(&[("c.bin", noise(3 * MB, 95)), ("d.bin", noise(MB, 96))]).await;
    let gone = Swarm::new(&[("e.bin", noise(MB, 97))]).await;
    let old = whole.dir.path().join("BT_backup");
    std::fs::create_dir(&old).unwrap();
    let put = |s: &Swarm, save: &std::path::Path, have: u8, skip: Option<usize>| {
        let (first, second) = (i32::from(skip != Some(0)), i32::from(skip != Some(1)));
        let hash = s.magnet.split([':', '&']).nth(3).unwrap();
        std::fs::copy(&s.torrent_file, old.join(format!("{hash}.torrent"))).unwrap();
        let save = save.to_str().unwrap();
        let resume = [
            format!(
                "d10:added_timei1700000000e13:file_priorityli{first}ei{second}ee6:pausedi0e6:pieces64:"
            )
            .into_bytes(),
            vec![have; 64],
            format!(
                "9:save_path{}:{save}16:total_downloadedi5e14:total_uploadedi1234ee",
                save.len()
            )
            .into_bytes(),
        ];
        std::fs::write(old.join(format!("{hash}.fastresume")), resume.concat()).unwrap();
    };
    // In a torrent the files come in any order.
    let e = whole.engine().await;
    let files = e.preview(half.file()).await.unwrap().files;
    let d = files.iter().position(|f| f.path == "d.bin");
    // Where the seeders keep their files serves as the finished download.
    put(&whole, &whole.dir.path().join("seed"), 1, None);
    let started = half.dir.path().join("dl");
    std::fs::create_dir_all(started.join("Album")).unwrap();
    std::fs::write(
        started.join("Album/c.bin.!qB"),
        &noise(3 * MB, 95)[..2 * MB],
    )
    .unwrap();
    put(&half, &started, 0, d);
    put(&gone, &gone.dir.path().join("nowhere"), 1, None);

    let list = e.look_for_others(Some(old.clone())).await.unwrap();
    let count = |s: Shape| list.iter().filter(|c| c.shape == s).count();
    assert_eq!(
        (count(Shape::Ready), count(Shape::Missing)),
        (2, 1),
        "{list:#?}"
    );
    for c in list.iter().filter(|c| c.shape == Shape::Ready) {
        e.import(c.key).await.unwrap();
        assert!(e.import(c.key).await.is_err(), "only once");
    }
    let total = 4 * MB as u64;
    let (t, _) = wait(&e, "the whole one", |t| {
        t.total == total && t.state == State::Seeding
    })
    .await;
    assert_eq!((t.added_at, t.uploaded), (1_700_000_000, 1234));
    assert_eq!(t.folder, whole.dir.path().join("seed/Album"));
    // The other goes on, without the file that was not wanted.
    let (t, _) = wait(&e, "the rest", |t| {
        t.total != total && t.state == State::Seeding
    })
    .await;
    assert_eq!(read(started.join("Album/c.bin")), noise(3 * MB, 95));
    assert!(!started.join("Album/c.bin.!qB").exists());
    assert!(
        !e.details(t.id)
            .unwrap()
            .files
            .iter()
            .any(|f| f.path == "d.bin" && f.included)
    );

    let again = e.look_for_others(Some(old)).await.unwrap();
    assert_eq!(again.iter().filter(|c| c.shape == Shape::Known).count(), 2);
    assert!(e.look_for_others(Some(started)).await.is_err());
}

/// What was in the feed before stays, what comes later is downloaded if it fits.
#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_downloads_what_is_new() {
    use roy_lib::feeds::{Change, Feeds};
    use std::sync::{Arc, Mutex};
    let (a, b) = (
        Swarm::new(&[("a.bin", noise(MB, 111)), ("film.mkv.exe", noise(9, 1))]).await,
        Swarm::new(&[("b.bin", noise(MB, 112))]).await,
    );
    let e = a.engine().await;
    let items = Arc::new(Mutex::new(String::new()));
    let add = |title: &str, link: &str| {
        let link = link.replace('&', "&amp;");
        *items.lock().unwrap() +=
            &format!("<item><title>{title}</title><link>{link}</link></item>");
    };
    add("Show S01E01", &b.magnet);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/rss", listener.local_addr().unwrap());
    let all = items.clone();
    let page = move || async move {
        let items = all.lock().unwrap();
        format!("<rss><channel><title>Shows</title>{items}</channel></rss>")
    };
    let app = Router::new().route("/rss", get(page));
    tokio::spawn(async move { axum::serve(listener, app).await });

    let path = a.dir.path().join("feeds.json");
    let feeds = Arc::new(Feeds::load(path.clone()));
    assert!(feeds.add(&e, "file:///etc/passwd").await.is_err());
    feeds.add(&e, &url).await.unwrap();
    assert!(feeds.add(&e, &url).await.is_err(), "twice");
    let folder = a.dir.path().join("shows");
    let change = Change {
        auto: true,
        must: "show".into(),
        must_not: "cam".into(),
        once: true,
        folder: folder.clone(),
    };
    feeds.change(&url, change).unwrap();
    feeds.check(&e, || ()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(e.snapshot().torrents.is_empty(), "it was there before");

    add("Show S01E02 CAM", &b.magnet);
    add("Show S01E02 1080p", &a.magnet);
    add("Show S01E02 720p", &b.magnet);
    let feeds = Arc::new(Feeds::load(path)); // remembered
    feeds.check(&e, || ()).await;
    wait(&e, "the episode", |t| t.state == State::Seeding).await;
    assert_eq!(read(folder.join("Album/a.bin")), noise(MB, 111));
    assert!(!folder.join("Album/film.mkv.exe").exists(), "left out");
    let files = e.details(0).unwrap().files;
    let odd = files
        .iter()
        .find(|f| f.path == "film.mkv.exe.blocked")
        .unwrap();
    assert!(!odd.included);
    tokio::time::sleep(Duration::from_millis(300)).await;
    feeds.check(&e, || ()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        e.snapshot().torrents.len(),
        1,
        "one version of each episode"
    );
    let v = &feeds.view()[0];
    assert_eq!((v.feed.title.as_str(), v.items.len()), ("Shows", 4));
    assert!(v.items[2].seen && v.items[2].fits && !v.items[1].fits);
}

/// Small torrents may be done before anyone has looked even once.
#[tokio::test(flavor = "multi_thread")]
async fn finishing_is_noticed_however_quick() {
    let s = Swarm::new(&[("a.bin", noise(999, 121)), ("b.bin", noise(99, 122))]).await;
    let e = s.engine().await;
    let p = e.preview(s.file()).await.unwrap();
    let a = p.files.iter().find(|f| f.path == "a.bin").unwrap().id;
    let id = e
        .add(&p.hash, &s.downloads(), Some(vec![a]), false)
        .await
        .unwrap();
    let news = async || {
        tokio::time::sleep(Duration::from_secs(1)).await; // without looking
        let snap = e.snapshot();
        assert_eq!(snap.torrents[0].state, State::Seeding);
        e.tick(&snap).await.len()
    };
    assert_eq!(news().await, 1);
    assert_eq!(news().await, 0, "only once");
    e.select_files(id, HashSet::from([0, 1])).await.unwrap();
    assert!(news().await <= 1);
    assert_eq!(news().await, 0);

    // The files are there already, so adding the torrent again is no news.
    e.remove(id, false).await.unwrap();
    let p = e.preview(s.file()).await.unwrap();
    e.add(&p.hash, &s.downloads(), None, false).await.unwrap();
    assert_eq!(news().await, 0);
}

/// The clock and the window change different settings at the same moment.
#[tokio::test(flavor = "multi_thread")]
async fn no_change_of_settings_undoes_another() {
    let s = Swarm::new(&[("a.bin", noise(9, 131))]).await;
    let e = s.engine().await;
    let (a, b) = (e.clone(), e.clone());
    let clock = tokio::task::spawn_blocking(move || {
        for i in 1..=200 {
            a.change_settings(|s| s.slow_up = i).unwrap();
        }
    });
    let window = tokio::task::spawn_blocking(move || {
        for i in 1..=200 {
            b.change_settings(|s| s.slow_down = i).unwrap();
            assert_eq!(b.settings().slow_down, i);
        }
    });
    clock.await.unwrap();
    window.await.unwrap();
    assert_eq!((e.settings().slow_up, e.settings().slow_down), (200, 200));
}
