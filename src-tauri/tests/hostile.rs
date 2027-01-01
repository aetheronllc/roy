//! Torrents and links come from strangers. These try to do harm.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{Router, body::Body, routing::get};
use roy_lib::engine::{Engine, EngineOptions, Preview};

fn s(b: &[u8]) -> Vec<u8> {
    [b.len().to_string().as_bytes(), b":", b].concat()
}

/// A .torrent made by hand, so it can say things no honest tool would.
struct Evil {
    name: Vec<u8>,
    /// None: a single file called `name`.
    files: Option<Vec<(Vec<Vec<u8>>, i64)>>,
    length: i64,
    piece_length: i64,
    hashes: usize,
}

impl Default for Evil {
    fn default() -> Self {
        Self {
            name: b"ok".to_vec(),
            files: None,
            length: 100,
            piece_length: 16384,
            hashes: 1,
        }
    }
}

impl Evil {
    fn bytes(&self) -> Vec<u8> {
        let mut b = b"d4:infod".to_vec();
        if let Some(files) = &self.files {
            b.extend(b"5:filesl");
            for (path, len) in files {
                b.extend(format!("d6:lengthi{len}e4:pathl").bytes());
                path.iter().for_each(|p| b.extend(s(p)));
                b.extend(b"ee");
            }
            b.extend(b"e");
        } else {
            b.extend(format!("6:lengthi{}e", self.length).bytes());
        }
        b.extend(b"4:name");
        b.extend(s(&self.name));
        b.extend(format!("12:piece lengthi{}e6:pieces", self.piece_length).bytes());
        b.extend(s(&vec![7u8; self.hashes * 20]));
        b.extend(b"ee");
        b
    }

    fn with_path(parts: &[&[u8]]) -> Self {
        let path = parts.iter().map(|p| p.to_vec()).collect();
        Self {
            files: Some(vec![(path, 50), (vec![b"b".to_vec()], 50)]),
            ..Default::default()
        }
    }
}

async fn engine(dir: &Path) -> Arc<Engine> {
    Engine::start(EngineOptions {
        data_dir: dir.join("data"),
        default_folder: dir.join("downloads"),
        public_network: false,
    })
    .await
    .unwrap()
}

/// Err(..) when refused; panics and hangs fail the test.
async fn open(e: &Arc<Engine>, dir: &Path, torrent: &[u8]) -> Result<Preview, String> {
    let file = dir.join("evil.torrent");
    std::fs::write(&file, torrent).unwrap();
    let e = e.clone();
    let job = tokio::spawn(async move { e.preview(file.to_str().unwrap()).await });
    tokio::time::timeout(Duration::from_secs(10), job)
        .await
        .expect("hangs")
        .expect("panics")
        .map_err(|e| format!("{e:#}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn names_cannot_leave_the_folder() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    let bad: Vec<Evil> = vec![
        Evil::with_path(&[b"..", b"x"]),
        Evil::with_path(&[b"a", b"..", b"..", b"x"]),
        Evil::with_path(&[b"/etc/passwd"]),
        Evil::with_path(&[b"..\\x"]),
        Evil::with_path(&[b""]),
        Evil::with_path(&[b"."]),
        Evil {
            name: b"../x".to_vec(),
            ..Default::default()
        },
        Evil {
            name: b"..".to_vec(),
            ..Default::default()
        },
        Evil {
            name: b"/abs".to_vec(),
            ..Default::default()
        },
        Evil {
            name: b"..".to_vec(),
            ..Evil::with_path(&[b"a"])
        },
    ];
    for (i, t) in bad.iter().enumerate() {
        let r = open(&e, d.path(), &t.bytes()).await;
        assert!(r.is_err(), "case {i} was accepted: {r:?}");
    }
    assert!(
        open(&e, d.path(), &Evil::with_path(&[b"a", b"x"]).bytes())
            .await
            .is_ok()
    );
}

/// On Windows these mean another drive, a device, or a hidden stream of a file.
#[tokio::test(flavor = "multi_thread")]
async fn windows_names() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    for name in [
        "C:",
        "C:x.exe",
        "film.mkv:evil.exe",
        "NUL",
        "con.txt",
        "COM1",
        "a|b",
        "a?b",
    ] {
        let r = open(
            &e,
            d.path(),
            &Evil::with_path(&[name.as_bytes(), b"y"]).bytes(),
        )
        .await;
        assert_eq!(r.is_err(), cfg!(windows), "{name}: {r:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn impossible_sizes() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    let bad = [
        Evil {
            piece_length: 0,
            ..Default::default()
        },
        Evil {
            piece_length: -1,
            ..Default::default()
        },
        Evil {
            length: 0,
            ..Default::default()
        },
        Evil {
            length: -5,
            ..Default::default()
        },
        // Claims four billion pieces, but has one hash: half a gigabyte of bookkeeping.
        Evil {
            length: u32::MAX as i64,
            piece_length: 1,
            ..Default::default()
        },
        // Wraps around a 32-bit piece count.
        Evil {
            length: 1 << 40,
            piece_length: 1,
            ..Default::default()
        },
        Evil {
            length: i64::MAX,
            piece_length: 1 << 20,
            ..Default::default()
        },
        Evil {
            hashes: 0,
            ..Default::default()
        },
        // Lengths that overflow when added up.
        Evil {
            files: Some((0..3).map(|i| (vec![vec![b'a' + i]], i64::MAX)).collect()),
            ..Default::default()
        },
    ];
    for (i, t) in bad.iter().enumerate() {
        let r = open(&e, d.path(), &t.bytes()).await;
        assert!(r.is_err(), "case {i} was accepted: {r:?}");
    }
}

/// Not every odd torrent is hostile: some tools, rqbit among them, add a spare hash.
#[tokio::test(flavor = "multi_thread")]
async fn spare_hash_is_fine() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    let t = Evil {
        length: 32768,
        hashes: 3,
        ..Default::default()
    };
    assert!(open(&e, d.path(), &t.bytes()).await.is_ok());
}

/// Flip bytes at random; the engine may refuse but never fall over.
#[tokio::test(flavor = "multi_thread")]
async fn damaged_files() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    let good = Evil::with_path(&[b"dir", b"\xcf\xe5\xf1\xed\xff.mp3"]).bytes();
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let mut rnd = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as usize % n
    };
    let t0 = Instant::now();
    for _ in 0..3000 {
        let mut t = good.clone();
        for _ in 0..1 + rnd(4) {
            if t.is_empty() {
                break;
            }
            let i = rnd(t.len());
            match rnd(4) {
                0 => t[i] = rnd(256) as u8,
                1 => drop(t.remove(i)),
                2 => t.insert(i, b"0123456789dlei:"[rnd(15)]),
                _ => t.truncate(i.max(1)),
            }
        }
        let shown = String::from_utf8_lossy(&t).into_owned();
        if let Ok(p) = open(&e, d.path(), &t).await {
            e.forget_preview(&p.hash);
            for f in &p.files {
                let path = Path::new(&f.path);
                assert!(
                    path.components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))),
                    "{shown}"
                );
            }
        }
    }
    // Deep nesting must not blow the stack.
    assert!(open(&e, d.path(), &vec![b'l'; 5_000_000]).await.is_err());
    assert!(t0.elapsed() < Duration::from_secs(60));
}

/// A link may lead to something that is not a torrent and never ends.
#[tokio::test(flavor = "multi_thread")]
async fn endless_download() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    let srv = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/big", srv.local_addr().unwrap());
    let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = sent.clone();
    let app = Router::new().route(
        "/big",
        get(move || async move {
            let stream =
                tokio_util::io::ReaderStream::with_capacity(tokio::io::repeat(b'x'), 1 << 20);
            Body::from_stream(Counted { stream, count })
        }),
    );
    tokio::spawn(async move { axum::serve(srv, app).await });
    let r = tokio::time::timeout(Duration::from_secs(20), e.preview(&url)).await;
    let mb = sent.load(std::sync::atomic::Ordering::Relaxed) >> 20;
    assert!(r.is_ok_and(|r| r.is_err()), "still reading after {mb} MB");
    assert!(mb < 100, "read {mb} MB");
}

struct Counted<S> {
    stream: S,
    count: Arc<std::sync::atomic::AtomicUsize>,
}
impl<S> futures_core::Stream for Counted<S>
where
    S: futures_core::Stream<Item = std::io::Result<axum::body::Bytes>> + Unpin,
{
    type Item = S::Item;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<S::Item>> {
        let r = std::pin::Pin::new(&mut self.stream).poll_next(cx);
        if let std::task::Poll::Ready(Some(Ok(b))) = &r {
            self.count
                .fetch_add(b.len(), std::sync::atomic::Ordering::Relaxed);
        }
        r
    }
}

/// Files the user already has are counted before anything touches them.
#[tokio::test(flavor = "multi_thread")]
async fn warns_about_existing_files() {
    let d = tempfile::tempdir().unwrap();
    let e = engine(d.path()).await;
    let p = open(&e, d.path(), &Evil::with_path(&[b"a", b"x"]).bytes())
        .await
        .unwrap();
    let to = d.path().join("downloads");
    assert_eq!(e.conflicts(&p.hash, &to), 0);
    std::fs::create_dir_all(to.join("ok/a")).unwrap();
    std::fs::write(to.join("ok/a/x"), "mine").unwrap();
    assert_eq!(e.conflicts(&p.hash, &to), 1);
    assert_eq!(std::fs::read(to.join("ok/a/x")).unwrap(), b"mine");
}
