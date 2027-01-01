//! Everything Roy knows about torrents. No UI or Tauri types in here, so the whole
//! engine can be tested without a window.

use std::{
    collections::{HashMap, HashSet},
    net::{Ipv6Addr, SocketAddr},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, bail};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, Api, ConnectionOptions, DhtSessionConfig,
    ListOnlyResponse, ListenerMode, ListenerOptions, ManagedTorrent, PeerConnectionOptions,
    Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState, api::TorrentIdOrHash,
    dht::DhtPersistenceConfig, limits::LimitsConfig, storage::StorageFactoryExt,
};
use parking_lot::{Mutex, RwLock};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use tokio::{io::AsyncReadExt, task::JoinSet};

use crate::{
    pieces,
    settings::{self, MetaMap, Settings},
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
}

#[derive(Clone, Debug, Serialize)]
pub struct FileRow {
    pub id: usize,
    /// Path inside the torrent, always with forward slashes.
    pub path: String,
    pub size: u64,
    pub have: u64,
    pub included: bool,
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
    paths: Vec<PathBuf>,
}

/// `librqbit` hands out `bytes::Bytes`; name it once instead of adding a dependency.
mod bytes_type {
    pub type Bytes = axum::body::Bytes;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Finished { id: usize, name: String },
}

pub struct Engine {
    session: Arc<Session>,
    api: Api,
    streams: StreamServer,
    data_dir: PathBuf,
    /// The session's own default folder; only used to work out subfolder names.
    session_folder: PathBuf,
    settings: RwLock<Settings>,
    meta: Mutex<MetaMap>,
    /// Torrents the user is looking at in the "add" sheet, by info hash.
    pending: Mutex<HashMap<String, Pending>>,
    shared: Shared,
    /// What the clock said last time; None while the schedule is off.
    scheduled: Mutex<Option<bool>>,
    /// Seen downloading in this run, so finishing them is news.
    in_progress: Mutex<HashSet<usize>>,
}

pub struct EngineOptions {
    pub data_dir: PathBuf,
    pub default_folder: PathBuf,
    /// Off in tests, which talk only to peers they start themselves.
    pub public_network: bool,
}

impl Engine {
    pub async fn start(opts: EngineOptions) -> anyhow::Result<Arc<Self>> {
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
        let ipv4_only = !has_ipv6();
        let session_opts = |port: u16, upnp: bool| SessionOptions {
            dht: public.then(|| DhtSessionConfig {
                persistence: Some(DhtPersistenceConfig {
                    config_filename: Some(data_dir.join("dht.json")),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            disable_local_service_discovery: !public,
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(data_dir.join("session")),
            }),
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpAndUtp,
                listen_addr: (Ipv6Addr::UNSPECIFIED, port).into(),
                ipv4_only,
                enable_upnp_port_forwarding: public && upnp,
                ..Default::default()
            }),
            connect: Some(ConnectionOptions {
                enable_tcp: true,
                peer_opts: Some(PeerConnectionOptions {
                    connect_timeout: Some(Duration::from_secs(5)),
                    ..Default::default()
                }),
                ..Default::default()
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

        let session_folder = data_dir.join("unsorted");
        let first = Session::new_with_opts(
            session_folder.clone(),
            session_opts(settings.port, settings.upnp),
        )
        .await;
        let session = match first {
            Ok(s) => s,
            // The chosen port may be taken. Working on another one beats not starting.
            Err(e) if settings.port != 0 => {
                tracing::warn!(
                    "port {} did not work, using a free one: {e:#}",
                    settings.port
                );
                Session::new_with_opts(session_folder.clone(), session_opts(0, settings.upnp))
                    .await?
            }
            Err(e) => return Err(e),
        };

        let streams = StreamServer::start(session.clone()).await?;
        Ok(Arc::new(Self {
            api: Api::new(session.clone(), None),
            session,
            streams,
            meta: Mutex::new(meta),
            data_dir,
            session_folder,
            settings: RwLock::new(settings),
            pending: Default::default(),
            shared,
            scheduled: Default::default(),
            in_progress: Default::default(),
        }))
    }

    pub fn listen_port(&self) -> Option<u16> {
        self.session.listen_addr().map(|a| a.port())
    }

    // ---- settings ----

    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    pub fn set_settings(&self, new: Settings) -> anyhow::Result<()> {
        if !new.folder.is_absolute() {
            bail!("the download folder must be a full path");
        }
        let l = limits(&new);
        self.session.ratelimits.set_download_bps(l.download_bps);
        self.session.ratelimits.set_upload_bps(l.upload_bps);
        settings::save(&self.data_dir.join("settings.json"), &new)?;
        *self.settings.write() = new;
        Ok(())
    }

    // ---- adding ----

    /// Read a magnet link, info hash, web link or .torrent path and say what is inside.
    /// For a magnet this waits until some peer sends the file list, however long that
    /// takes; drop the future to give up.
    pub async fn preview(&self, source: &str) -> anyhow::Result<Preview> {
        let list = match classify(source)? {
            Source::Magnet(m) => self.ask_peers(m).await?,
            Source::Web(u) => read_torrent(&self.session, download(&u).await?).await?,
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
            })
            .collect::<Vec<_>>();
        let subfolder = list
            .output_folder
            .strip_prefix(&self.session_folder)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let paths = list
            .info
            .iter_file_details()
            .map(|f| f.filename.to_pathbuf())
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
                paths,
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
        p.paths
            .iter()
            .filter(|f| root.join(f).symlink_metadata().is_ok())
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
        let (torrent, peers, subfolder) = {
            let g = self.pending.lock();
            let p = g
                .get(hash)
                .context("this torrent is no longer open, add it again")?;
            (p.torrent.clone(), p.peers.clone(), p.subfolder.clone())
        };
        let target = folder.join(subfolder);
        let opts = AddTorrentOptions {
            paused,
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
                self.meta
                    .lock()
                    .entry(hash.to_owned())
                    .or_default()
                    .added_at = now();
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

    fn find(&self, hash: &str) -> Option<usize> {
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

    fn handle(&self, id: usize) -> anyhow::Result<Arc<ManagedTorrent>> {
        self.session
            .get(TorrentIdOrHash::Id(id))
            .context("this torrent is no longer in the list")
    }

    pub async fn pause(&self, id: usize) -> anyhow::Result<()> {
        let h = self.handle(id)?;
        if h.is_paused() {
            return Ok(());
        }
        self.session.pause(&h).await
    }

    pub async fn resume(&self, id: usize) -> anyhow::Result<()> {
        let h = self.handle(id)?;
        let failed = matches!(h.stats().state, TorrentStatsState::Error);
        if !h.is_paused() && !failed {
            return Ok(());
        }
        self.session.unpause(&h).await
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
        self.session
            .delete(TorrentIdOrHash::Id(id), delete_files)
            .await?;
        self.in_progress.lock().remove(&id);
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
        self.session
            .update_only_files(&self.handle(id)?, &files)
            .await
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
            self.session
                .update_only_files(&h, &only.into_iter().collect())
                .await?;
        }
        self.resume(id).await?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(self.streams.url(id, file, &name))
    }

    // ---- looking ----

    pub fn snapshot(&self) -> Snapshot {
        let handles: Vec<_> = self
            .session
            .with_torrents(|it| it.map(|(_, h)| h.clone()).collect());
        let mut torrents: Vec<_> = handles.iter().map(|h| self.describe(h)).collect();
        torrents.sort_by_key(|t| std::cmp::Reverse((t.added_at, t.id)));
        Snapshot {
            down: torrents.iter().map(|t| t.down).sum(),
            up: torrents.iter().map(|t| t.up).sum(),
            slow: self.settings.read().slow,
            torrents,
        }
    }

    fn describe(&self, h: &Arc<ManagedTorrent>) -> Torrent {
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
        let (uploaded, added_at, finished_at, shared) = {
            let mut g = self.meta.lock();
            let m = g.entry(hash.clone()).or_default();
            if s.finished && m.finished_at.is_none() {
                m.finished_at = Some(now());
            }
            let uploaded = m.track_upload(s.uploaded_bytes);
            (uploaded, m.added_at, m.finished_at, m.shared.is_some())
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
        let map = (!s.finished && matches!(state, State::Downloading | State::Paused))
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
        Ok(Details {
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
        let mut s = self.settings();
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
        if s.slow != slow {
            s.slow = slow;
            if let Err(e) = self.set_settings(s) {
                tracing::warn!("cannot switch slow mode: {e:#}");
            }
        }
    }

    /// Call every second or so. Reports finished downloads and applies the seeding limit.
    pub async fn tick(&self, snap: &Snapshot) -> Vec<Event> {
        let mut events = Vec::new();
        let ratio = self.settings.read().seed_ratio;
        for t in &snap.torrents {
            if t.shared && t.state == State::Error && self.pause(t.id).await.is_err() {
                continue;
            }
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
        events
    }

    pub fn save_meta(&self) {
        let copy = self.meta.lock().clone();
        if let Err(e) = settings::save(&self.data_dir.join("torrents.json"), &copy) {
            tracing::error!("cannot save torrents.json: {e}");
        }
    }

    pub async fn stop(&self) {
        self.snapshot(); // takes the last upload counters
        self.save_meta();
        self.session.stop().await;
    }
}

fn limits(s: &Settings) -> LimitsConfig {
    let (down, up) = s.effective_limits();
    LimitsConfig {
        download_bps: NonZeroU32::new(down),
        upload_bps: NonZeroU32::new(up),
    }
}

/// Some systems have IPv6 switched off entirely, and then even opening a socket fails.
pub fn has_ipv6() -> bool {
    std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).is_ok()
}

fn now() -> u64 {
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
async fn download(url: &str) -> anyhow::Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("Roy/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(90))
        .build()?;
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
