//! Everything Roy knows about torrents. No UI or Tauri types in here, so the whole
//! engine can be tested without a window.

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, bail};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, ConnectionOptions, DhtSessionConfig,
    ListOnlyResponse, ListenerMode, ListenerOptions, ManagedTorrent, PeerConnectionOptions,
    STORED_NAME, Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState,
    api::TorrentIdOrHash, dht::DhtPersistenceConfig, limits::LimitsConfig,
    storage::StorageFactoryExt,
};
use librqbit_tracker_comms::{TrackerPolicy, set_tracker_policy};
use parking_lot::{Mutex, RwLock};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use tokio::{io::AsyncReadExt, task::JoinSet};

use crate::{
    net::{Route, proxy_url},
    pieces,
    safety::{self, Risk, risk},
    settings::{self, MetaMap, RouteKind, Settings},
    share::{self, Progress},
    storage::{Factory, Shared},
    stream::StreamServer,
};

/// Cells in the thin ribbon of a list row, and in the big map of the side panel.
const ROW_CELLS: usize = 240;
const PANEL_CELLS: usize = 1600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Verifying what is already on disk.
    Checking,
    Downloading,
    /// Waits until one of the running downloads is done.
    Queued,
    Seeding,
    /// Paused before the download finished.
    Paused,
    /// Finished and not seeding.
    Done,
    Error,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Torrent {
    pub id: usize,
    pub hash: String,
    pub name: String,
    pub state: State,
    pub error: Option<String>,
    pub have: u64,
    /// Size of the files the user picked.
    pub total: u64,
    pub uploaded: u64,
    pub down: u64,
    pub up: u64,
    pub peers: usize,
    pub folder: PathBuf,
    pub added_at: u64,
    pub finished_at: Option<u64>,
    /// Made from the user's own files, which Roy only reads.
    pub shared: bool,
    /// Files on their way to another folder: how much is done, 0 to 1.
    pub moving: Option<f64>,
    /// Base64 of `pieces::cells`. None once everything is here.
    pub map: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Snapshot {
    pub torrents: Vec<Torrent>,
    pub down: u64,
    pub up: u64,
    /// Slow mode, which the clock may have switched.
    pub slow: bool,
    /// The port peers connect to. None while nobody can.
    pub port: Option<u16>,
    /// The chosen VPN or proxy is missing, so nothing goes out.
    pub blocked: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileRow {
    pub id: usize,
    /// Path inside the torrent, always with forward slashes.
    pub path: String,
    pub size: u64,
    pub have: u64,
    pub included: bool,
    pub risk: Option<Risk>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PeerRow {
    pub addr: String,
    pub client: Option<String>,
    /// Bytes since the connection opened; the UI turns these into speeds.
    pub down: u64,
    pub up: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub id: usize,
    pub files: Vec<FileRow>,
    pub peers: Vec<PeerRow>,
    pub map: String,
    pub piece_count: u32,
    pub piece_size: u32,
    pub magnet: String,
    pub trackers: Vec<String>,
    pub down_limit: u32,
    pub up_limit: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Preview {
    pub hash: String,
    pub name: String,
    pub total: u64,
    pub files: Vec<FileRow>,
    /// Already in the list.
    pub existing: Option<usize>,
}

struct Pending {
    torrent: bytes_type::Bytes,
    peers: Vec<SocketAddr>,
    subfolder: PathBuf,
    /// Names on the disk, with sizes.
    files: Vec<(PathBuf, u64)>,
}

/// `librqbit` hands out `bytes::Bytes`; name it once instead of adding a dependency.
mod bytes_type {
    pub type Bytes = axum::body::Bytes;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Finished {
        id: usize,
        name: String,
    },
    /// Something in the background did not work.
    Trouble {
        name: String,
        error: String,
    },
}

pub struct Engine {
    pub(crate) session: Arc<Session>,
    pub(crate) api: Api,
    streams: StreamServer,
    pub(crate) data_dir: PathBuf,
    /// The session's own default folder; only used to work out subfolder names.
    session_folder: PathBuf,
    settings: RwLock<Settings>,
    saving: Mutex<()>,
    pub(crate) meta: Mutex<MetaMap>,
    /// Torrents the user is looking at in the "add" sheet, by info hash.
    pending: Mutex<HashMap<String, Pending>>,
    pub(crate) shared: Shared,
    /// What the clock said last time; None while the schedule is off.
    scheduled: Mutex<Option<bool>>,
    /// Not finished when last seen, so finishing them is news. Small ones may be done before
    /// anyone sees them downloading, which is why they are put here beforehand.
    in_progress: Mutex<HashSet<usize>>,
    /// When each running download last got anything. The stuck ones do not hold up the queue.
    moved: Mutex<HashMap<usize, Instant>>,
    /// The download limit was lowered, and some of the running ones have to wait again.
    recount: AtomicBool,
    /// Torrents taken out for a moment, as they were. See moving.rs.
    pub(crate) out: Mutex<HashMap<usize, Torrent>>,
    pub(crate) seat_lock: tokio::sync::Mutex<()>,
    /// Torrents whose files are being carried to another folder.
    pub(crate) copying: Mutex<HashMap<usize, Arc<Progress>>>,
    pub(crate) leaving: AtomicBool,
    /// Torrents of other clients, found last time. See import.rs.
    pub(crate) others: Mutex<Vec<Option<crate::import::Ready>>>,
    /// News from background work, for the next `tick`.
    pub(crate) trouble: Mutex<Vec<Event>>,
    network: Network,
    /// Keeps the port that stands in for a proxy while the network is blocked.
    _dead_end: Option<DeadEnd>,
}

#[derive(Default)]
pub struct Unfinished {
    pending: HashMap<String, Pending>,
    scheduled: Option<bool>,
    in_progress: HashSet<usize>,
}

/// What the running engine was started with. To change any of it, the engine starts anew.
#[derive(Clone, Debug, PartialEq)]
struct Network {
    route: Route,
    port: u16,
    upnp: bool,
}

impl Network {
    fn now(s: &Settings) -> Self {
        Self {
            route: Route::now(s),
            port: s.port,
            upnp: s.upnp,
        }
    }
}

/// A proxy that hangs up on everyone. An engine pointed at it can look after files but reaches
/// nobody.
struct DeadEnd {
    url: String,
    task: tokio::task::JoinHandle<()>,
}

impl DeadEnd {
    async fn open() -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let url = format!("socks5h://{}", listener.local_addr()?);
        let task = tokio::spawn(async move { while listener.accept().await.is_ok() {} });
        Ok(Self { url, task })
    }
}

impl Drop for DeadEnd {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
pub struct EngineOptions {
    pub data_dir: PathBuf,
    pub default_folder: PathBuf,
    /// Off in tests, which talk only to peers they start themselves.
    pub public_network: bool,
}

impl Engine {
    pub async fn start(opts: EngineOptions) -> anyhow::Result<Arc<Self>> {
        let _ = STORED_NAME.set(safety::stored_name);
        let data_dir = opts.data_dir;
        std::fs::create_dir_all(&data_dir)
            .with_context(|| format!("cannot create {}", data_dir.display()))?;
        let mut settings: Settings = settings::load(&data_dir.join("settings.json"));
        if settings.folder.as_os_str().is_empty() {
            settings.folder = opts.default_folder;
        }

        let meta: MetaMap = settings::load(&data_dir.join("torrents.json"));
        let shared = Shared::default();
        *shared.write() = meta
            .iter()
            .filter_map(|(h, m)| Some((h.clone(), m.shared.clone()?)))
            .collect();

        let public = opts.public_network;
        let mut network = Network::now(&settings);
        let mut dead_end = None;
        let session_folder = data_dir.join("unsorted");

        let open = async |network: &Network, dead_end: &Option<DeadEnd>, port: u16| {
            let direct = network.route == Route::Direct;
            let vpn = match &network.route {
                Route::Vpn(link) => Some(link),
                _ => None,
            };
            let proxy_url = match &network.route {
                Route::Proxy(url) => Some(url.clone()),
                Route::Blocked => dead_end.as_ref().map(|d| d.url.clone()),
                _ => None,
            };
            let ipv4_only = !has_ipv6() || (cfg!(windows) && vpn.is_some());
            // A proxy carries outgoing TCP and nothing else. DHT, UDP trackers, uTP and incoming
            // connections would all go around it, so they are off.
            let sockets = direct || vpn.is_some();
            let listen_ip: IpAddr = match vpn.and_then(|l| l.v4) {
                // Windows ties only what is sent to an interface, not what is received.
                Some(ip) if cfg!(windows) => ip.into(),
                _ => Ipv6Addr::UNSPECIFIED.into(),
            };
            set_tracker_policy(TrackerPolicy {
                udp: sockets,
                http: network.route.client().ok(),
            });
            let options = SessionOptions {
                dht: (public && sockets).then(|| DhtSessionConfig {
                    persistence: Some(DhtPersistenceConfig {
                        config_filename: Some(data_dir.join("dht.json")),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                // These two talk to the local network, which is not where the VPN is.
                disable_local_service_discovery: !(public && direct),
                disable_trackers: network.route == Route::Blocked,
                fastresume: true,
                persistence: Some(SessionPersistenceConfig::Json {
                    folder: Some(data_dir.join("session")),
                }),
                bind_device_name: vpn.map(|l| l.name.clone()),
                listen: sockets.then(|| ListenerOptions {
                    mode: ListenerMode::TcpAndUtp,
                    listen_addr: (listen_ip, port).into(),
                    ipv4_only,
                    enable_upnp_port_forwarding: public && direct && network.upnp,
                    ..Default::default()
                }),
                connect: Some(ConnectionOptions {
                    enable_tcp: true,
                    proxy_url,
                    peer_opts: Some(PeerConnectionOptions {
                        connect_timeout: Some(Duration::from_secs(5)),
                        ..Default::default()
                    }),
                }),
                default_storage_factory: Some(
                    Factory {
                        shared: shared.clone(),
                    }
                    .boxed(),
                ),
                ratelimits: limits(&settings),
                ipv4_only,
                concurrent_init_limit: Some(2),
                client_name_and_version: Some(concat!("Roy ", env!("CARGO_PKG_VERSION")).into()),
                ..Default::default()
            };
            Session::new_with_opts(session_folder.clone(), options).await
        };

        if network.route == Route::Blocked {
            dead_end = Some(DeadEnd::open().await?);
        }
        let mut started = open(&network, &dead_end, network.port).await;
        // The chosen port may be taken, if only by the engine that ran a moment ago.
        for _ in 0..3 {
            if started.is_ok() || network.port == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            started = open(&network, &dead_end, network.port).await;
        }
        if let Err(e) = &started
            && network.port != 0
        {
            // Working on another one beats not starting.
            tracing::warn!(
                "port {} did not work, using a free one: {e:#}",
                network.port
            );
            started = open(&network, &dead_end, 0).await;
        }
        if let Err(e) = &started
            && network.route != Route::Direct
        {
            // The VPN went away this very moment, or the system does not let us tie to it.
            tracing::warn!("no way out through the VPN or proxy: {e:#}");
            network.route = Route::Blocked;
            dead_end = Some(DeadEnd::open().await?);
            started = open(&network, &dead_end, 0).await;
        }
        let session = started?;

        let streams = StreamServer::start(session.clone()).await?;
        let engine = Arc::new(Self {
            api: Api::new(session.clone(), None),
            session,
            streams,
            meta: Mutex::new(meta),
            data_dir,
            session_folder,
            settings: RwLock::new(settings),
            saving: Default::default(),
            pending: Default::default(),
            shared,
            scheduled: Default::default(),
            in_progress: Default::default(),
            moved: Default::default(),
            recount: AtomicBool::new(true),
            out: Default::default(),
            seat_lock: Default::default(),
            copying: Default::default(),
            leaving: Default::default(),
            others: Default::default(),
            trouble: Default::default(),
            network,
            _dead_end: dead_end,
        });
        for t in engine.snapshot().torrents {
            engine.apply_limits(t.id);
            if t.finished_at.is_none() && !t.shared {
                engine.in_progress.lock().insert(t.id);
            }
        }
        engine.finish_interrupted().await;
        Ok(engine)
    }

    /// Whether the settings or the VPN changed so that the engine has to start anew.
    pub fn outdated(&self) -> bool {
        Network::now(&self.settings.read()) != self.network
    }

    /// Nothing goes out until the chosen VPN or proxy is there.
    pub fn blocked(&self) -> bool {
        self.network.route == Route::Blocked
    }

    pub fn route(&self) -> &Route {
        &self.network.route
    }

    /// Takes out what the user was in the middle of, for the next engine. The old one must be
    /// gone before the next starts, or its sockets would still hold the port.
    pub fn leave(&self) -> Unfinished {
        Unfinished {
            pending: std::mem::take(&mut *self.pending.lock()),
            scheduled: *self.scheduled.lock(),
            in_progress: std::mem::take(&mut *self.in_progress.lock()),
        }
    }

    pub fn take_over(&self, u: Unfinished) {
        *self.pending.lock() = u.pending;
        *self.scheduled.lock() = u.scheduled;
        self.in_progress.lock().extend(u.in_progress);
    }

    pub fn listen_port(&self) -> Option<u16> {
        self.session.listen_addr().map(|a| a.port())
    }

    // ---- settings ----

    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    pub fn set_settings(&self, new: Settings) -> anyhow::Result<()> {
        self.change_settings(|s| *s = new)
    }

    /// Reading, changing and saving in one go. The window, the clock and a phone may all want
    /// to change something at the same moment, and none must undo what another has just done.
    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> anyhow::Result<()> {
        let _one_at_a_time = self.saving.lock();
        let mut new = self.settings();
        change(&mut new);
        if !new.folder.is_absolute() {
            bail!("the download folder must be a full path");
        }
        if new.route == RouteKind::Proxy {
            proxy_url(&new)?;
        }
        let l = limits(&new);
        self.session.ratelimits.set_download_bps(l.download_bps);
        self.session.ratelimits.set_upload_bps(l.upload_bps);
        settings::save(&self.data_dir.join("settings.json"), &new)?;
        let old = std::mem::replace(&mut *self.settings.write(), new);
        if old.max_active != self.settings.read().max_active {
            self.recount.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn set_slow(&self, on: bool) -> anyhow::Result<()> {
        self.change_settings(|s| s.slow = on)
    }

    // ---- adding ----

    /// Read a magnet link, info hash, web link or .torrent path and say what is inside.
    /// For a magnet this waits until some peer sends the file list, however long that
    /// takes; drop the future to give up.
    pub async fn preview(&self, source: &str) -> anyhow::Result<Preview> {
        let list = match classify(source)? {
            Source::Magnet(_) if self.blocked() => bail!(BLOCKED),
            Source::Magnet(m) => self.ask_peers(m).await?,
            Source::Web(u) => {
                let client = self.network.route.client()?;
                read_torrent(&self.session, download(&client, &u).await?).await?
            }
            Source::File(p) => {
                let bytes = read_file(&p)
                    .await
                    .with_context(|| format!("cannot read {}", p.display()))?;
                read_torrent(&self.session, bytes).await?
            }
        };

        let hash = list.info_hash.as_string();
        let files = list
            .info
            .iter_file_details()
            .enumerate()
            .map(|(id, f)| FileRow {
                id,
                path: slashes(&f.filename.to_pathbuf()),
                size: f.len,
                have: 0,
                included: true,
                risk: risk(&f.filename.to_pathbuf()),
            })
            .collect::<Vec<_>>();
        let subfolder = self.own_folder(&list);
        let on_disk = list
            .info
            .iter_file_details()
            .map(|f| (safety::stored_name(f.filename.to_pathbuf()), f.len))
            .collect();
        let name = match list.info.name() {
            Some(n) if !n.is_empty() => printable(&n),
            _ => files
                .first()
                .map(|f| f.path.clone())
                .unwrap_or_else(|| hash.clone()),
        };
        let existing = self.find(&hash);
        self.pending.lock().insert(
            hash.clone(),
            Pending {
                torrent: list.torrent_bytes,
                peers: list.seen_peers,
                subfolder,
                files: on_disk,
            },
        );
        Ok(Preview {
            hash,
            name,
            total: files.iter().map(|f| f.size).sum(),
            files,
            existing,
        })
    }

    /// The folder a torrent makes for itself. Empty for a single file, which needs none.
    fn own_folder(&self, list: &ListOnlyResponse) -> PathBuf {
        let inside = list.output_folder.strip_prefix(&self.session_folder);
        inside.map(Path::to_path_buf).unwrap_or_default()
    }

    /// Info hash, name, files, the torrent's own folder, and how many pieces there are.
    #[allow(clippy::type_complexity)]
    pub(crate) async fn read_plan(
        &self,
        torrent: &[u8],
    ) -> anyhow::Result<(String, String, Vec<(PathBuf, u64)>, Option<PathBuf>, usize)> {
        let list = read_torrent(&self.session, torrent.to_vec()).await?;
        let hash = list.info_hash.as_string();
        let files: Vec<_> = list
            .info
            .iter_file_details()
            .map(|f| (f.filename.to_pathbuf(), f.len))
            .collect();
        let name = list.info.name().map(|n| n.to_string());
        let own = Some(self.own_folder(&list)).filter(|p| !p.as_os_str().is_empty());
        let pieces = list.info.lengths().total_pieces() as usize;
        Ok((hash.clone(), name.unwrap_or(hash), files, own, pieces))
    }

    /// Adds a torrent whose files may be there already.
    pub(crate) async fn add_known(
        &self,
        torrent: Vec<u8>,
        folder: &Path,
        only_files: Option<Vec<usize>>,
        paused: bool,
        meta: impl FnOnce(&mut settings::Meta),
    ) -> anyhow::Result<usize> {
        let queued = !paused && !self.has_room();
        let opts = AddTorrentOptions {
            paused: paused || queued,
            only_files,
            overwrite: true,
            output_folder: Some(
                folder
                    .to_str()
                    .context("unsupported folder name")?
                    .to_owned(),
            ),
            ..Default::default()
        };
        let add = AddTorrent::from_bytes(torrent);
        match self.session.add_torrent(add, Some(opts)).await? {
            AddTorrentResponse::Added(id, h) => {
                let hash = h.info_hash().as_string();
                {
                    let mut g = self.meta.lock();
                    let m = g.entry(hash).or_default();
                    m.queued = queued;
                    meta(m);
                    if m.finished_at.is_none() {
                        self.in_progress.lock().insert(id);
                    }
                }
                self.save_meta();
                Ok(id)
            }
            AddTorrentResponse::AlreadyManaged(id, _) => Ok(id),
            AddTorrentResponse::ListOnly(_) => bail!("unexpected answer from the engine"),
        }
    }

    pub(crate) async fn subfolder(&self, torrent: bytes_type::Bytes) -> anyhow::Result<PathBuf> {
        let list = read_torrent(&self.session, torrent.to_vec()).await?;
        Ok(self.own_folder(&list))
    }

    /// Gets the list of files behind a magnet link.
    ///
    /// The engine asks every peer once, and hears of new ones when a tracker answers again,
    /// a minute later. One dropped connection to the only seeder would cost that minute, so
    /// start over a few times meanwhile. The first answer wins and the rest are dropped.
    async fn ask_peers(&self, magnet: String) -> anyhow::Result<ListOnlyResponse> {
        let mut tries = JoinSet::new();
        let ask = || {
            let (session, magnet) = (self.session.clone(), magnet.clone());
            async move { list_only(&session, AddTorrent::from_url(magnet)).await }
        };
        tries.spawn(ask());
        let mut pauses = [5, 10, 20, 40].into_iter();
        let mut pause = pauses.next();
        loop {
            tokio::select! {
                Some(done) = tries.join_next() => match done.context("the engine crashed")? {
                    Ok(list) => return Ok(list),
                    // Nobody else is asking: the link is bad, or there is no one to ask.
                    Err(e) if tries.is_empty() => return Err(e),
                    Err(e) => tracing::debug!("one of the tries failed: {e:#}"),
                },
                _ = tokio::time::sleep(Duration::from_secs(pause.unwrap_or(0))), if pause.is_some() => {
                    tries.spawn(ask());
                    pause = pauses.next();
                }
            }
        }
    }

    pub fn forget_preview(&self, hash: &str) {
        self.pending.lock().remove(hash);
    }

    /// How many of the torrent's files are already in `folder`. Adding the torrent keeps the
    /// parts that match and overwrites the rest, so the user should know beforehand.
    pub fn conflicts(&self, hash: &str, folder: &Path) -> usize {
        let g = self.pending.lock();
        let Some(p) = g.get(hash) else { return 0 };
        let root = folder.join(&p.subfolder);
        p.files
            .iter()
            .filter(|(f, _)| root.join(f).symlink_metadata().is_ok())
            .count()
    }

    /// Start a torrent that `preview` has read.
    pub async fn add(
        &self,
        hash: &str,
        folder: &Path,
        only_files: Option<Vec<usize>>,
        paused: bool,
    ) -> anyhow::Result<usize> {
        if !folder.is_absolute() {
            bail!("the download folder must be a full path");
        }
        if only_files.as_ref().is_some_and(Vec::is_empty) {
            bail!("no files selected");
        }
        let (torrent, peers, subfolder, files) = {
            let g = self.pending.lock();
            let p = g
                .get(hash)
                .context("this torrent is no longer open, add it again")?;
            (
                p.torrent.clone(),
                p.peers.clone(),
                p.subfolder.clone(),
                p.files.clone(),
            )
        };
        let target = folder.join(subfolder);
        let wanted = |i: &usize| only_files.as_ref().is_none_or(|o| o.contains(i));
        let there = files
            .iter()
            .enumerate()
            .filter(|(i, _)| wanted(i))
            .all(|(_, (f, size))| target.join(f).metadata().is_ok_and(|m| m.len() == *size));
        let queued = !paused && !self.has_room();
        let opts = AddTorrentOptions {
            paused: paused || queued,
            only_files,
            // Files already there are checked against the torrent and reused.
            overwrite: true,
            output_folder: Some(
                target
                    .to_str()
                    .context("unsupported folder name")?
                    .to_owned(),
            ),
            initial_peers: (!peers.is_empty()).then_some(peers),
            ..Default::default()
        };
        let resp = self
            .session
            .add_torrent(AddTorrent::from_bytes(torrent), Some(opts))
            .await?;
        self.forget_preview(hash);
        match resp {
            AddTorrentResponse::Added(id, _) => {
                {
                    let mut g = self.meta.lock();
                    let m = g.entry(hash.to_owned()).or_default();
                    m.added_at = now();
                    m.queued = queued;
                }
                if !there {
                    self.in_progress.lock().insert(id);
                }
                self.save_meta();
                Ok(id)
            }
            AddTorrentResponse::AlreadyManaged(id, _) => Ok(id),
            AddTorrentResponse::ListOnly(_) => bail!("unexpected answer from the engine"),
        }
    }

    // ---- sharing ----

    /// Makes a torrent of a file or folder of the user's and starts seeding it in place.
    pub async fn share(&self, path: PathBuf, progress: Arc<Progress>) -> anyhow::Result<usize> {
        let made = tokio::task::spawn_blocking(move || share::make(&path, &progress))
            .await
            .context("reading the files crashed")??;
        let hash = read_torrent(&self.session, made.torrent.clone())
            .await?
            .info_hash
            .as_string();
        if let Some(id) = self.find(&hash) {
            return Ok(id);
        }
        let folder = made
            .folder
            .to_str()
            .context("unsupported folder name")?
            .to_owned();
        // On record before the engine opens anything, so that it opens for reading only.
        self.shared
            .write()
            .insert(hash.clone(), made.folder.clone());
        {
            let mut g = self.meta.lock();
            let m = g.entry(hash.clone()).or_default();
            m.added_at = now();
            m.shared = Some(made.folder);
        }
        self.save_meta();
        let opts = AddTorrentOptions {
            overwrite: true,
            output_folder: Some(folder),
            ..Default::default()
        };
        match self
            .session
            .add_torrent(AddTorrent::from_bytes(made.torrent), Some(opts))
            .await
        {
            Ok(AddTorrentResponse::Added(id, _) | AddTorrentResponse::AlreadyManaged(id, _)) => {
                Ok(id)
            }
            Ok(AddTorrentResponse::ListOnly(_)) => bail!("unexpected answer from the engine"),
            Err(e) => {
                self.forget_meta(&hash);
                Err(e)
            }
        }
    }

    fn forget_meta(&self, hash: &str) {
        self.shared.write().remove(hash);
        self.meta.lock().remove(hash);
        self.save_meta();
    }

    pub(crate) fn find(&self, hash: &str) -> Option<usize> {
        self.session.with_torrents(|it| {
            for (id, t) in it {
                if t.info_hash().as_string() == hash {
                    return Some(id);
                }
            }
            None
        })
    }

    // ---- actions ----

    pub(crate) fn handle(&self, id: usize) -> anyhow::Result<Arc<ManagedTorrent>> {
        self.session
            .get(TorrentIdOrHash::Id(id))
            .context("this torrent is no longer in the list")
    }

    pub async fn pause(&self, id: usize) -> anyhow::Result<()> {
        let h = self.handle(id)?;
        self.set_queued(&h, false);
        self.resume_after_move(&h, false);
        if matches!(h.stats().state, TorrentStatsState::Paused) {
            return Ok(());
        }
        self.session.pause(&h).await
    }

    /// Starts a torrent, or puts it in the queue when enough of them download already.
    pub async fn resume(&self, id: usize) -> anyhow::Result<()> {
        let h = self.handle(id)?;
        if !h.stats().finished && self.resume_after_move(&h, true) {
            return Ok(());
        }
        if !h.stats().finished && h.is_paused() && !self.has_room() {
            self.set_queued(&h, true);
            return Ok(());
        }
        self.start_now(id).await
    }

    /// Starts a torrent out of turn.
    pub async fn start_now(&self, id: usize) -> anyhow::Result<()> {
        let h = self.handle(id)?;
        self.set_queued(&h, false);
        self.moved.lock().insert(id, Instant::now());
        let failed = matches!(h.stats().state, TorrentStatsState::Error);
        if !h.is_paused() && !failed && !matches!(h.stats().state, TorrentStatsState::Paused) {
            return Ok(());
        }
        if matches!(h.stats().state, TorrentStatsState::Live) {
            self.session.pause(&h).await?;
        }
        self.session.unpause(&h).await
    }

    /// A pause or a start at the very end of checking the files gets lost in the engine: it
    /// notes the wish and does the opposite.
    async fn keep_word(&self, t: &Torrent) {
        let Ok(h) = self.handle(t.id) else { return };
        let r = match h.stats().state {
            TorrentStatsState::Live if h.is_paused() => self.session.pause(&h).await,
            TorrentStatsState::Paused if !h.is_paused() => self.session.unpause(&h).await,
            _ => return,
        };
        if let Err(e) = r {
            tracing::warn!("cannot pause or start {}: {e:#}", t.name);
        }
    }

    /// Files must not change while they are copied. True if the torrent is being moved and will
    /// start, or not, when that is done.
    fn resume_after_move(&self, h: &ManagedTorrent, resume: bool) -> bool {
        let hash = h.info_hash().as_string();
        let busy = self.copying.lock().contains_key(&h.id());
        let mut g = self.meta.lock();
        match g.get_mut(&hash).and_then(|m| m.moving.as_mut()) {
            Some(m) if busy => {
                m.resume = resume;
                true
            }
            _ => false,
        }
    }

    fn set_queued(&self, h: &ManagedTorrent, queued: bool) {
        let hash = h.info_hash().as_string();
        self.meta.lock().entry(hash).or_default().queued = queued;
    }

    /// Downloads that take a place: running, and not stuck without anyone to download from.
    fn places_taken(&self) -> usize {
        let all: Vec<_> = self
            .session
            .with_torrents(|it| it.map(|(id, h)| (id, h.clone())).collect());
        let mut moved = self.moved.lock();
        let mut places = 0;
        for (id, h) in all {
            let s = h.stats();
            let checking = matches!(s.state, TorrentStatsState::Initializing { .. });
            // Paused ones are checked too, but do not go on to download.
            let running = matches!(s.state, TorrentStatsState::Live) && !s.finished
                || checking && !h.is_paused();
            if !running {
                moved.remove(&id);
                continue;
            }
            let speed = s.live.map_or(0, |l| l.download_speed.as_bytes());
            let last = moved.entry(id).or_insert_with(Instant::now);
            if speed > 0 || checking {
                *last = Instant::now();
            }
            places += usize::from(last.elapsed() < STUCK);
        }
        places
    }

    fn has_room(&self) -> bool {
        let max = self.settings.read().max_active as usize;
        max == 0 || self.places_taken() < max
    }

    /// Starts those whose turn has come, oldest first. Running ones are sent back to the queue
    /// only after the limit itself was lowered, newest first.
    async fn follow_queue(&self, snap: &Snapshot) {
        let max = self.settings.read().max_active as usize;
        let oldest_first = || snap.torrents.iter().rev();
        if self.recount.swap(false, Ordering::Relaxed) && max > 0 {
            let running = oldest_first().filter(|t| t.state == State::Downloading);
            for t in running.skip(max) {
                if let Ok(h) = self.handle(t.id)
                    && self.session.pause(&h).await.is_ok()
                {
                    self.set_queued(&h, true);
                }
            }
            return;
        }
        // Everything was on the disk already, so there is no turn to wait for.
        let complete = |t: &&Torrent| {
            t.state == State::Done && self.meta.lock().get(&t.hash).is_some_and(|m| m.queued)
        };
        let waiting = oldest_first().filter(|t| t.state == State::Queued);
        for t in oldest_first().filter(complete).chain(waiting) {
            if t.state == State::Queued && !self.has_room() {
                break;
            }
            if let Err(e) = self.start_now(t.id).await {
                tracing::warn!("cannot start {}: {e:#}", t.name);
            }
        }
    }

    pub async fn set_all_paused(&self, paused: bool) {
        let ids: Vec<_> = self
            .session
            .with_torrents(|it| it.map(|(id, _)| id).collect());
        for id in ids {
            let r = if paused {
                self.pause(id).await
            } else {
                self.resume(id).await
            };
            if let Err(e) = r {
                tracing::warn!("torrent {id}: {e:#}");
            }
        }
    }

    pub async fn remove(&self, id: usize, delete_files: bool) -> anyhow::Result<()> {
        let h = self.handle(id)?;
        let hash = h.info_hash().as_string();
        if delete_files && self.shared.read().contains_key(&hash) {
            bail!("these are your own files, Roy does not delete them");
        }
        let root = h.output_folder().to_path_buf();
        let files: Vec<PathBuf> = h.with_metadata(|m| {
            let real = m.file_infos.iter().filter(|f| !f.attrs.padding);
            real.map(|f| root.join(&f.relative_filename)).collect()
        })?;
        drop(h);
        self.stop_moves(Some(id)).await;
        self.session
            .delete(TorrentIdOrHash::Id(id), delete_files)
            .await?;
        self.in_progress.lock().remove(&id);
        self.moved.lock().remove(&id);
        self.forget_meta(&hash);
        if delete_files {
            finish_deleting(&root, files).await?;
        }
        Ok(())
    }

    pub async fn select_files(&self, id: usize, files: HashSet<usize>) -> anyhow::Result<()> {
        if files.is_empty() {
            bail!("no files selected");
        }
        let missing = files
            .iter()
            .any(|f| self.file(id, *f).is_ok_and(|(_, whole)| !whole));
        self.session
            .update_only_files(&self.handle(id)?, &files)
            .await?;
        if missing {
            self.in_progress.lock().insert(id);
        }
        Ok(())
    }

    // ---- files on disk ----

    /// Free bytes where `folder` is or will be. None when the system does not say.
    pub fn free_space(folder: &Path) -> Option<u64> {
        let there = folder.ancestors().find(|p| p.is_dir())?;
        fs4::available_space(there).ok()
    }

    /// The one thing to show in the file manager: the file itself, or the folder.
    pub fn location(&self, id: usize) -> anyhow::Result<PathBuf> {
        let h = self.handle(id)?;
        let folder = h.output_folder().to_path_buf();
        let only = h.with_metadata(|m| match &m.file_infos[..] {
            [f] => Some(f.relative_filename.clone()),
            _ => None,
        })?;
        Ok(match only.map(|f| folder.join(f)) {
            Some(f) if f.exists() => f,
            _ => folder,
        })
    }

    /// Path of one file, and whether it has fully arrived.
    pub fn file(&self, id: usize, file: usize) -> anyhow::Result<(PathBuf, bool)> {
        let h = self.handle(id)?;
        let (rel, len) = h
            .with_metadata(|m| {
                m.file_infos
                    .get(file)
                    .map(|f| (f.relative_filename.clone(), f.len))
            })?
            .context("no such file")?;
        let have = h.stats().file_progress.get(file).copied().unwrap_or(0);
        Ok((h.output_folder().join(rel), have >= len))
    }

    /// A URL a media player can open right now. Makes sure the file is being downloaded;
    /// the engine then fetches the part being watched first.
    pub async fn stream_url(&self, id: usize, file: usize) -> anyhow::Result<String> {
        let h = self.handle(id)?;
        let (path, _) = self.file(id, file)?;
        if let Some(mut only) = h.only_files()
            && !only.contains(&file)
        {
            only.push(file);
            self.select_files(id, only.into_iter().collect()).await?;
        }
        self.start_now(id).await?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(self.streams.url(id, file, &name))
    }

    // ---- looking ----

    pub fn snapshot(&self) -> Snapshot {
        // Before the handles: a torrent being put back is then in one of the two for sure.
        let out = self.out.lock().clone();
        let handles: Vec<_> = self
            .session
            .with_torrents(|it| it.map(|(_, h)| h.clone()).collect());
        let mut torrents: Vec<_> = handles.iter().map(|h| self.describe(h)).collect();
        for (id, t) in out {
            if !torrents.iter().any(|t| t.id == id) {
                torrents.push(t);
            }
        }
        torrents.sort_by_key(|t| std::cmp::Reverse((t.added_at, t.id)));
        Snapshot {
            down: torrents.iter().map(|t| t.down).sum(),
            up: torrents.iter().map(|t| t.up).sum(),
            slow: self.settings.read().slow,
            port: self.listen_port(),
            blocked: self.blocked(),
            torrents,
        }
    }

    pub(crate) fn describe(&self, h: &Arc<ManagedTorrent>) -> Torrent {
        let s = h.stats();
        let hash = h.info_hash().as_string();
        let state = match s.state {
            TorrentStatsState::Initializing { .. } => State::Checking,
            TorrentStatsState::Error => State::Error,
            TorrentStatsState::Live if s.finished => State::Seeding,
            TorrentStatsState::Live => State::Downloading,
            TorrentStatsState::Paused if s.finished => State::Done,
            TorrentStatsState::Paused => State::Paused,
        };
        let (uploaded, added_at, finished_at, shared, queued, moving) = {
            let mut g = self.meta.lock();
            let m = g.entry(hash.clone()).or_default();
            if s.finished && m.finished_at.is_none() {
                m.finished_at = Some(now());
            }
            let uploaded = m.track_upload(s.uploaded_bytes);
            (
                uploaded,
                m.added_at,
                m.finished_at,
                m.shared.is_some(),
                m.queued,
                m.moving.is_some(),
            )
        };
        let state = match state {
            State::Paused if queued => State::Queued,
            s => s,
        };
        // There is nothing to download here: if pieces are missing, the originals changed.
        let changed = shared && !s.finished && matches!(state, State::Downloading | State::Paused);
        let (state, error) = if changed {
            (
                State::Error,
                Some("the files were changed or moved, share them again".into()),
            )
        } else {
            (state, s.error.map(|e| first_line(&e)))
        };
        let unfinished = matches!(state, State::Downloading | State::Paused | State::Queued);
        let map = (!s.finished && unfinished)
            .then(|| self.cells(h, ROW_CELLS))
            .flatten();
        let live = s.live.as_ref();
        Torrent {
            id: h.id(),
            name: h.name().map_or_else(|| hash.clone(), |n| printable(&n)),
            hash,
            state,
            error,
            have: s.progress_bytes,
            total: s.total_bytes,
            uploaded,
            down: live.map_or(0, |l| l.download_speed.as_bytes()),
            up: live.map_or(0, |l| l.upload_speed.as_bytes()),
            peers: live.map_or(0, |l| l.snapshot.peer_stats.live as usize),
            folder: h.output_folder().to_path_buf(),
            added_at,
            finished_at,
            shared,
            moving: moving.then(|| match self.copying.lock().get(&h.id()) {
                Some(p) => {
                    let total = p.total.load(Ordering::Relaxed).max(1);
                    p.done.load(Ordering::Relaxed) as f64 / total as f64
                }
                None => 0.0,
            }),
            map,
        }
    }

    fn cells(&self, h: &Arc<ManagedTorrent>, max: usize) -> Option<String> {
        let (bits, count) = self.api.api_dump_haves(TorrentIdOrHash::Id(h.id())).ok()?;
        let have: Vec<bool> = bits.iter().by_vals().take(count as usize).collect();
        let mut wanted = vec![h.only_files().is_none(); have.len()];
        if let Some(only) = h.only_files() {
            h.with_metadata(|m| {
                for f in only.iter().filter_map(|i| m.file_infos.get(*i)) {
                    for p in f.piece_range_usize() {
                        if let Some(w) = wanted.get_mut(p) {
                            *w = true;
                        }
                    }
                }
            })
            .ok()?;
        }
        Some(BASE64_STANDARD.encode(pieces::cells(&have, &wanted, max)))
    }

    pub fn details(&self, id: usize) -> anyhow::Result<Details> {
        let h = self.handle(id)?;
        let only: Option<HashSet<usize>> = h.only_files().map(|v| v.into_iter().collect());
        let progress = h.stats().file_progress;
        let (files, piece_count, piece_size) = h.with_metadata(|m| {
            let files = m
                .file_infos
                .iter()
                .enumerate()
                .map(|(i, f)| FileRow {
                    id: i,
                    path: slashes(&f.relative_filename),
                    size: f.len,
                    have: progress.get(i).copied().unwrap_or(0),
                    included: only.as_ref().is_none_or(|o| o.contains(&i)),
                    risk: risk(&f.relative_filename),
                })
                .collect();
            (
                files,
                m.lengths().total_pieces(),
                m.lengths().default_piece_length(),
            )
        })?;
        let mut peers: Vec<PeerRow> = h
            .live()
            .map(|l| l.per_peer_stats_snapshot(Default::default()).peers)
            .unwrap_or_default()
            .into_iter()
            .map(|(addr, p)| PeerRow {
                addr,
                client: p.client_name,
                down: p.counters.fetched_bytes,
                up: p.counters.uploaded_bytes,
            })
            .collect();
        peers.sort_by(|a, b| {
            (b.down + b.up)
                .cmp(&(a.down + a.up))
                .then(a.addr.cmp(&b.addr))
        });
        let mut trackers: Vec<_> = h.shared().trackers.iter().map(|t| t.to_string()).collect();
        trackers.sort();
        let hash = h.info_hash().as_string();
        let (down_limit, up_limit) = self
            .meta
            .lock()
            .get(&hash)
            .map_or((0, 0), |m| (m.down_limit, m.up_limit));
        Ok(Details {
            trackers,
            down_limit,
            up_limit,
            id,
            files,
            peers,
            map: self.cells(&h, PANEL_CELLS).unwrap_or_default(),
            piece_count,
            piece_size,
            magnet: magnet(&h),
        })
    }

    // ---- housekeeping ----

    /// Follows the slow mode schedule, `minute` being minutes since midnight. It acts only when
    /// a period starts or ends, so the user can still switch by hand in between.
    pub fn follow_clock(&self, minute: u16) {
        let s = self.settings();
        let mut last = self.scheduled.lock();
        let now = s.slow_auto.then(|| s.slow_at(minute));
        if *last == now {
            return;
        }
        // Switching the schedule off in the middle of a slow period ends it.
        let slow = match (now, *last) {
            (Some(slow), _) => slow,
            (None, Some(true)) => false,
            (None, _) => s.slow,
        };
        *last = now;
        if s.slow != slow
            && let Err(e) = self.set_slow(slow)
        {
            tracing::warn!("cannot switch slow mode: {e:#}");
        }
    }

    /// Call every second or so. Reports finished downloads and applies the seeding limit.
    pub async fn tick(self: &Arc<Self>, snap: &Snapshot) -> Vec<Event> {
        let mut events = std::mem::take(&mut *self.trouble.lock());
        let ratio = self.settings.read().seed_ratio;
        for t in &snap.torrents {
            if t.shared && t.state == State::Error && self.pause(t.id).await.is_err() {
                continue;
            }
            self.keep_word(t).await;
            match t.state {
                State::Downloading => {
                    self.in_progress.lock().insert(t.id);
                }
                State::Seeding | State::Done if self.in_progress.lock().remove(&t.id) => {
                    events.push(Event::Finished {
                        id: t.id,
                        name: t.name.clone(),
                    });
                    self.save_meta();
                    self.mark_downloaded(t.id);
                    self.put_away(t);
                }
                _ => {}
            }
            let enough = ratio > 0.0 && t.total > 0 && t.uploaded as f64 >= ratio * t.total as f64;
            if t.state == State::Seeding
                && enough
                && let Err(e) = self.pause(t.id).await
            {
                tracing::warn!("cannot stop seeding {}: {e:#}", t.name);
            }
        }
        self.follow_queue(snap).await;
        self.follow_moves();
        events
    }

    /// Finished downloads may have a folder of their own. What the user put elsewhere stays.
    fn put_away(&self, t: &Torrent) {
        let s = self.settings();
        let to = &s.done_folder;
        let there = t.folder == *to || t.folder.parent() == Some(to);
        if t.shared || there || !to.is_absolute() || !t.folder.starts_with(&s.folder) {
            return;
        }
        if let Err(e) = self.move_to(t.id, to) {
            tracing::warn!("cannot move {}: {e:#}", t.name);
        }
    }

    /// Lets the system know that the finished files came from the internet.
    pub fn mark_downloaded(&self, id: usize) {
        let Ok(h) = self.handle(id) else { return };
        if self.shared.read().contains_key(&h.info_hash().as_string()) {
            return;
        }
        let root = h.output_folder().to_path_buf();
        let have = h.stats().file_progress;
        let files = h.with_metadata(|m| {
            let all = m.file_infos.iter().enumerate();
            all.filter(|(i, f)| {
                f.len > 0 && !f.attrs.padding && have.get(*i).is_some_and(|n| *n >= f.len)
            })
            .map(|(_, f)| root.join(&f.relative_filename))
            .collect::<Vec<_>>()
        });
        let Ok(files) = files else { return };
        tokio::task::spawn_blocking(move || {
            for f in files {
                // Some drives, such as FAT32 sticks, have no place for the mark.
                if let Err(e) = safety::mark_downloaded(&f) {
                    tracing::debug!("{} is not marked: {e}", f.display());
                }
            }
        });
    }

    pub fn save_meta(&self) {
        let copy = self.meta.lock().clone();
        if let Err(e) = settings::save(&self.data_dir.join("torrents.json"), &copy) {
            tracing::error!("cannot save torrents.json: {e}");
        }
    }

    pub async fn stop(&self) {
        self.leaving.store(true, Ordering::Relaxed);
        self.stop_moves(None).await;
        self.snapshot(); // takes the last upload counters
        self.save_meta();
        self.session.stop().await;
    }
}

fn limits(s: &Settings) -> LimitsConfig {
    let (down, up) = s.effective_limits();
    limits_of(down, up)
}

/// Data comes in chunks of 16 KB, and the engine cannot go slower than one a second.
pub(crate) fn limits_of(down: u32, up: u32) -> LimitsConfig {
    let bps = |n: u32| NonZeroU32::new(n).map(|n| n.max(const { NonZeroU32::new(16384).unwrap() }));
    LimitsConfig {
        download_bps: bps(down),
        upload_bps: bps(up),
    }
}

/// Some systems have IPv6 switched off entirely, and then even opening a socket fails.
pub fn has_ipv6() -> bool {
    std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).is_ok()
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

async fn list_only(
    session: &Arc<Session>,
    add: AddTorrent<'_>,
) -> anyhow::Result<ListOnlyResponse> {
    let opts = AddTorrentOptions {
        list_only: true,
        ..Default::default()
    };
    match session.add_torrent(add, Some(opts)).await? {
        AddTorrentResponse::ListOnly(l) => Ok(l),
        _ => bail!("unexpected answer from the engine"),
    }
}

async fn read_torrent(session: &Arc<Session>, bytes: Vec<u8>) -> anyhow::Result<ListOnlyResponse> {
    list_only(session, AddTorrent::from_bytes(bytes)).await
}

/// The engine only logs the files it could not delete. On Windows that happens whenever
/// another program has one open, so try for a while longer and then tell the user.
async fn finish_deleting(root: &Path, mut files: Vec<PathBuf>) -> anyhow::Result<()> {
    let own_folder = files.len() > 1;
    let there = |f: &PathBuf| f.symlink_metadata().is_ok();
    files.retain(there);
    if files.is_empty() {
        return Ok(());
    }
    let folders: HashSet<PathBuf> = files
        .iter()
        .flat_map(|f| f.ancestors().skip(1).take_while(|d| *d != root))
        .chain(own_folder.then_some(root))
        .map(Path::to_path_buf)
        .collect();
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        files.retain(|f| std::fs::remove_file(f).is_err() && there(f));
        if files.is_empty() {
            break;
        }
    }
    let Some(first) = files.first() else {
        let mut folders: Vec<_> = folders.into_iter().collect();
        folders.sort_by_key(|d| std::cmp::Reverse(d.as_os_str().len()));
        // Fails for a folder that holds something else, which is how it should be.
        folders.iter().for_each(|d| drop(std::fs::remove_dir(d)));
        return Ok(());
    };
    let name = first.strip_prefix(root).unwrap_or(first).display();
    bail!("some files are in use by another program and were not deleted: {name}")
}

/// A download that has got nothing for this long gives up its place to the next one.
const STUCK: Duration = Duration::from_secs(60);

pub const BLOCKED: &str = "the VPN or proxy is off, nothing was sent";

/// A torrent file with a million pieces is 20 MB. Anything far beyond is not a torrent.
const MAX_TORRENT_FILE: u64 = 64 * 1024 * 1024;

async fn read_file(path: &Path) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = tokio::fs::File::open(path).await?;
    file.take(MAX_TORRENT_FILE + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() as u64 > MAX_TORRENT_FILE {
        bail!("too big for a torrent file");
    }
    Ok(bytes)
}

/// Like `read_file`, for a web link: it may lead to something huge, or never end.
async fn download(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<u8>> {
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(part) = resp.chunk().await? {
        if (bytes.len() + part.len()) as u64 > MAX_TORRENT_FILE {
            bail!("too big for a torrent file");
        }
        bytes.extend_from_slice(&part);
    }
    Ok(bytes)
}

fn slashes(p: &Path) -> String {
    p.iter()
        .map(|c| printable(&c.to_string_lossy()))
        .collect::<Vec<_>>()
        .join("/")
}

/// Makes invisible characters visible. Some of them turn text around, so that
/// "film\u{202e}vkm.exe" would be shown as "filmexe.mkv".
pub fn printable(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{200e}' | '\u{200f}' | '\u{061c}' => '\u{fffd}',
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '\u{fffd}',
            c if c.is_control() => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// The engine formats errors with a backtrace after the first line.
fn first_line(e: &str) -> String {
    e.lines().next().unwrap_or_default().to_owned()
}

fn magnet(h: &ManagedTorrent) -> String {
    let enc = |s: &str| utf8_percent_encode(s, NON_ALPHANUMERIC).to_string();
    let mut m = format!("magnet:?xt=urn:btih:{}", h.info_hash().as_string());
    if let Some(n) = h.name() {
        m += &format!("&dn={}", enc(&n));
    }
    let mut trackers: Vec<_> = h.shared().trackers.iter().map(|t| t.as_str()).collect();
    trackers.sort();
    for t in trackers {
        m += &format!("&tr={}", enc(t));
    }
    m
}

#[derive(Debug, PartialEq)]
enum Source {
    Magnet(String),
    Web(String),
    File(PathBuf),
}

fn classify(raw: &str) -> anyhow::Result<Source> {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("magnet:") {
        // The engine expects the scheme in lower case.
        return Ok(Source::Magnet(format!("magnet:{}", &s["magnet:".len()..])));
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(Source::Web(s.to_owned()));
    }
    if s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(Source::Magnet(format!("magnet:?xt=urn:btih:{s}")));
    }
    let path = PathBuf::from(s);
    if path.is_absolute() {
        return Ok(Source::File(path));
    }
    bail!("not a magnet link, web link or .torrent file")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_sources() {
        let hash = "a".repeat(40);
        assert_eq!(
            classify(&format!(" {hash}\n")).unwrap(),
            Source::Magnet(format!("magnet:?xt=urn:btih:{hash}"))
        );
        assert_eq!(
            classify("MAGNET:?xt=urn:btih:X").unwrap(),
            Source::Magnet("magnet:?xt=urn:btih:X".into())
        );
        assert!(matches!(
            classify("https://a.b/c.torrent").unwrap(),
            Source::Web(_)
        ));
        let abs = std::env::temp_dir().join("x.torrent");
        assert_eq!(classify(abs.to_str().unwrap()).unwrap(), Source::File(abs));
        assert!(classify("just text").is_err());
        assert!(classify("-").is_err());
        assert!(classify("").is_err());
    }

    #[test]
    fn hidden_characters_show() {
        assert_eq!(printable("film\u{202e}vkm.exe"), "film\u{fffd}vkm.exe");
        assert_eq!(printable("a\nb"), "a\u{fffd}b");
        assert_eq!(printable("Кино – 1 🎬.mkv"), "Кино – 1 🎬.mkv");
    }
}
