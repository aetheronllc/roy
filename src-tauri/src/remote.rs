//! Lets a phone in the same network look at the list and start or stop things.
//!
//! Off unless the user turns it on. The phone gets a key through a QR code and signs every
//! request with it, so whoever else is in the network can neither give orders nor repeat those
//! they have overheard. They could read names of torrents though: plain http is all a browser
//! accepts from a computer without a domain. That is why even a phone with the key can do little:
//! no settings, no file names, no folders, nothing that deletes or opens files.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, bail};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use hmac::{Hmac, KeyInit, Mac};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use tokio::net::TcpListener;

use crate::{engine::Engine, feeds::is_local, net, safety::Risk, settings};

/// Gets the engine in use. It may have been started anew since the last request.
pub type Ask = Arc<dyn Fn() -> Option<Arc<Engine>> + Send + Sync>;

const MAX_SESSIONS: usize = 200;
const PATIENCE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    on: bool,
    /// 32 random bytes in hex.
    key: String,
    /// Stays the same, or the page on the phone would stop working.
    port: u16,
}

/// What the settings show.
#[derive(Clone, Debug, Serialize)]
pub struct RemoteView {
    pub on: bool,
    /// One for each network the computer is in.
    pub links: Vec<String>,
    /// The first link as a QR code: rows of dark and light squares.
    pub code: Vec<bool>,
    pub error: Option<String>,
}

pub struct Remote {
    path: PathBuf,
    ask: Ask,
    /// `home_addresses`, except in tests.
    home: fn() -> Vec<Ipv4Addr>,
    state: Mutex<Running>,
}

struct Running {
    saved: Saved,
    addresses: Vec<SocketAddr>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    error: Option<String>,
}

struct Ctx {
    key: Vec<u8>,
    ask: Ask,
    hosts: Vec<String>,
    sessions: Mutex<HashMap<String, Session>>,
    /// How adding went, for the phone that asked.
    notes: Mutex<HashMap<String, Value>>,
}

struct Session {
    /// The highest number seen. Each request has a higher one, so none works twice.
    count: u64,
    used: Instant,
}

/// Addresses of this computer in networks around it. Not in a VPN, and not on the internet.
pub fn home_addresses() -> Vec<Ipv4Addr> {
    let all = net::links().into_iter().filter(|l| !l.vpn);
    all.filter_map(|l| l.v4)
        .filter(|a| a.is_private())
        .collect()
}

fn random(bytes: usize) -> anyhow::Result<String> {
    let mut raw = vec![0; bytes];
    getrandom::fill(&mut raw).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.state.lock().tasks.iter().for_each(|t| t.abort());
    }
}

impl Remote {
    pub fn new(path: PathBuf, ask: Ask, home: fn() -> Vec<Ipv4Addr>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(Running {
                saved: settings::load(&path),
                addresses: vec![],
                tasks: vec![],
                error: None,
            }),
            path,
            ask,
            home,
        })
    }

    pub fn view(&self) -> RemoteView {
        let g = self.state.lock();
        let link = |a: &SocketAddr| format!("http://{a}/#k={}", g.saved.key);
        let links: Vec<String> = match g.saved.on {
            true => g.addresses.iter().map(link).collect(),
            false => vec![],
        };
        let code = links.first().and_then(|l| qrcode::QrCode::new(l).ok());
        RemoteView {
            on: g.saved.on,
            code: code.map_or(vec![], |c| {
                c.to_colors()
                    .iter()
                    .map(|c| *c == qrcode::Color::Dark)
                    .collect()
            }),
            links,
            error: g.error.clone(),
        }
    }

    pub async fn set(&self, on: bool) -> anyhow::Result<()> {
        {
            let mut g = self.state.lock();
            g.saved.on = on;
            if g.saved.key.len() != 64 {
                g.saved.key = random(32)?;
            }
        }
        self.restart().await;
        self.save()
    }

    /// A new key. Every phone that knew the old one is out.
    pub async fn renew(&self) -> anyhow::Result<()> {
        self.state.lock().saved.key = random(32)?;
        self.restart().await;
        self.save()
    }

    fn save(&self) -> anyhow::Result<()> {
        let saved = self.state.lock().saved.clone();
        settings::save(&self.path, &saved).context("cannot write to the disk")
    }

    /// Call now and then: the computer may have joined another network.
    pub async fn follow(&self) {
        let (on, have) = {
            let g = self.state.lock();
            (
                g.saved.on,
                g.addresses.iter().map(SocketAddr::ip).collect::<Vec<_>>(),
            )
        };
        if on && (self.home)().into_iter().map(IpAddr::from).ne(have) {
            self.restart().await;
            if let Err(e) = self.save() {
                tracing::warn!("{e:#}");
            }
        }
    }

    async fn restart(&self) {
        let tasks = {
            let mut g = self.state.lock();
            g.addresses.clear();
            g.error = None;
            std::mem::take(&mut g.tasks)
        };
        for t in tasks {
            t.abort();
            let _ = t.await; // or the port is still taken
        }
        let saved = self.state.lock().saved.clone();
        if saved.on
            && let Err(e) = self.serve(saved).await
        {
            self.state.lock().error = Some(format!("{e:#}"));
        }
    }

    async fn serve(&self, saved: Saved) -> anyhow::Result<()> {
        let home = (self.home)();
        let first = *home
            .first()
            .context("this computer is not in a home network")?;
        let listener = match TcpListener::bind((first, saved.port)).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind((first, 0)).await?,
        };
        let port = listener.local_addr()?.port();
        let mut listeners = vec![listener];
        for a in &home[1..] {
            listeners.extend(TcpListener::bind((*a, port)).await.ok());
        }
        let addresses: Vec<SocketAddr> = listeners.iter().flat_map(|l| l.local_addr()).collect();
        let app = router(&saved.key, self.ask.clone(), &addresses);
        let mut g = self.state.lock();
        g.saved.port = port;
        g.addresses = addresses;
        for l in listeners {
            let app = app
                .clone()
                .into_make_service_with_connect_info::<SocketAddr>();
            g.tasks.push(tokio::spawn(async move {
                if let Err(e) = axum::serve(l, app).await {
                    tracing::error!("the page for phones stopped: {e}");
                }
            }));
        }
        Ok(())
    }
}

fn router(key: &str, ask: Ask, addresses: &[SocketAddr]) -> Router {
    let hex = |i: usize| u8::from_str_radix(key.get(i..i + 2)?, 16).ok();
    let ctx = Arc::new(Ctx {
        key: (0..key.len()).step_by(2).filter_map(hex).collect(),
        ask,
        hosts: addresses.iter().map(SocketAddr::to_string).collect(),
        sessions: Default::default(),
        notes: Default::default(),
    });
    let file = |kind: &'static str, body: &'static [u8]| {
        get(move || async move { ([(header::CONTENT_TYPE, kind)], body) })
    };
    Router::new()
        .route(
            "/",
            file(
                "text/html; charset=utf-8",
                include_bytes!("../phone/index.html"),
            ),
        )
        .route(
            "/app.js",
            file(
                "text/javascript; charset=utf-8",
                include_bytes!("../phone/app.js"),
            ),
        )
        .route(
            "/app.css",
            file(
                "text/css; charset=utf-8",
                include_bytes!("../phone/app.css"),
            ),
        )
        .route(
            "/icon.svg",
            file("image/svg+xml", include_bytes!("../phone/icon.svg")),
        )
        .route(
            "/digits.woff2",
            file("font/woff2", include_bytes!("../phone/digits.woff2")),
        )
        .route("/hello", post(hello))
        .route("/api", post(api))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .layer(middleware::from_fn_with_state(ctx.clone(), guard))
        .with_state(ctx)
}

/// Before anything else: only from this network, and only to this address. A page on the
/// internet can make a browser call a name that leads here, but the name gives it away.
async fn guard(
    State(ctx): State<Arc<Ctx>>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok());
    if !is_local(from.ip()) || !host.is_some_and(|h| ctx.hosts.iter().any(|x| x == h)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut r = next.run(request).await;
    for (name, value) in [
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
             font-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; \
             form-action 'none'; frame-ancestors 'none'",
        ),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        r.headers_mut()
            .insert(name, value.parse().expect("a plain header"));
    }
    r
}

/// A session is only a place to count requests. Having one allows nothing.
async fn hello(State(ctx): State<Arc<Ctx>>) -> Response {
    let Ok(id) = random(16) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut g = ctx.sessions.lock();
    if g.len() >= MAX_SESSIONS {
        let oldest = g
            .iter()
            .min_by_key(|(_, s)| s.used)
            .map(|(id, _)| id.clone());
        oldest.and_then(|id| g.remove(&id));
    }
    let session = Session {
        count: 0,
        used: Instant::now(),
    };
    g.insert(id.clone(), session);
    id.into_response()
}

/// Who sent this, if it is signed with the key and has not been seen before.
fn known(ctx: &Ctx, headers: &HeaderMap, body: &[u8]) -> Option<String> {
    let mut parts = headers.get("x-roy")?.to_str().ok()?.split('.');
    let (session, count, sign) = (parts.next()?, parts.next()?, parts.next()?);
    let hex = |i: usize| u8::from_str_radix(sign.get(i..i + 2)?, 16).ok();
    let sign: Vec<u8> = (0..sign.len()).step_by(2).map(hex).collect::<Option<_>>()?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&ctx.key).ok()?;
    mac.update(format!("{session}\n{count}\n").as_bytes());
    mac.update(body);
    mac.verify_slice(&sign).ok()?;
    let count: u64 = count.parse().ok()?;
    let mut g = ctx.sessions.lock();
    let s = g.get_mut(session)?;
    if count <= s.count {
        return None;
    }
    s.count = count;
    s.used = Instant::now();
    Some(session.to_owned())
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
enum Order {
    List,
    Pause { id: usize },
    Resume { id: usize },
    Slow { on: bool },
    Add { link: String },
}

async fn api(State(ctx): State<Arc<Ctx>>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(session) = known(&ctx, &headers, &body) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let answer = match serde_json::from_slice(&body) {
        Ok(order) => obey(&ctx, &session, order).await,
        Err(_) => Err(anyhow::anyhow!("unknown order")),
    };
    let answer = answer.unwrap_or_else(|e| json!({ "error": format!("{e:#}") }));
    let kind = [(header::CONTENT_TYPE, "application/json")];
    (kind, Body::from(answer.to_string())).into_response()
}

async fn obey(ctx: &Arc<Ctx>, session: &str, order: Order) -> anyhow::Result<Value> {
    let engine = (ctx.ask)().context("Roy is starting, try again")?;
    match order {
        Order::List => {
            let s = engine.snapshot();
            // Folders and addresses of other people stay at home.
            let torrents = s.torrents.iter().map(|t| {
                json!({
                    "id": t.id, "hash": t.hash, "name": t.name, "state": t.state, "have": t.have,
                    "total": t.total, "down": t.down, "up": t.up, "peers": t.peers, "map": t.map,
                })
            });
            return Ok(json!({
                "torrents": torrents.collect::<Vec<_>>(), "down": s.down, "up": s.up,
                "slow": s.slow, "blocked": s.blocked, "lang": engine.settings().lang,
                "note": ctx.notes.lock().remove(session),
            }));
        }
        Order::Pause { id } => engine.pause(id).await?,
        Order::Resume { id } => engine.resume(id).await?,
        Order::Slow { on } => {
            let mut s = engine.settings();
            s.slow = on;
            engine.set_settings(s)?;
        }
        Order::Add { link } => {
            let link = link.trim().to_owned();
            let lower = link.to_lowercase();
            // Anything else could be the path of a file on this computer.
            if !["magnet:?", "http://", "https://"]
                .iter()
                .any(|s| lower.starts_with(s))
            {
                bail!("not a magnet link, web link or .torrent file");
            }
            let (ctx, session) = (ctx.clone(), session.to_owned());
            tokio::spawn(async move {
                let done = tokio::time::timeout(PATIENCE, add(&engine, &link)).await;
                let note = match done.context("nobody has this torrent yet").flatten() {
                    Ok(name) => json!({ "added": name }),
                    Err(e) => json!({ "failed": format!("{e:#}") }),
                };
                ctx.notes.lock().insert(session, note);
            });
        }
    }
    Ok(json!({}))
}

async fn add(engine: &Engine, link: &str) -> anyhow::Result<String> {
    let found = engine.preview(link).await?;
    if found.existing.is_none() {
        let honest = found
            .files
            .iter()
            .filter(|f| f.risk != Some(Risk::Disguised));
        let honest: Vec<usize> = honest.map(|f| f.id).collect();
        let only = (honest.len() < found.files.len()).then_some(honest);
        let folder = engine.settings().folder;
        engine.add(&found.hash, &folder, only, false).await?;
    }
    Ok(found.name)
}
