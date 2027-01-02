//! Changes the engine has no command for: another folder, other trackers, a new check of the
//! files. The torrent is taken out and put back under the same number. That takes an instant,
//! and a note on the disk makes sure it is put back even if Roy is killed in between.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering::Relaxed},
};

use anyhow::{Context, bail};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, TorrentStatsState, api::TorrentIdOrHash,
};
use serde::{Deserialize, Serialize};

use crate::{
    bencode,
    engine::{Engine, Event},
    settings::{self, Moving},
    share::Progress,
};

/// Everything needed to put a torrent back.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Seat {
    id: usize,
    hash: String,
    /// Base64, like `have`.
    torrent: String,
    /// Which pieces are there, so that they need not be read again.
    have: Option<String>,
    folder: PathBuf,
    /// Where the files were. Set while they are being renamed from there.
    from: Option<PathBuf>,
    files: Vec<PathBuf>,
    only_files: Option<Vec<usize>>,
    paused: bool,
}

const NOTE: &str = "moving.json";
/// Ends the names of copies until they are complete.
const PART: &str = ".roy-part";

pub(crate) struct Files {
    /// Where the torrent's files are now.
    pub root: PathBuf,
    /// Those on the disk, relative to `root`, with sizes.
    pub there: Vec<(PathBuf, u64)>,
    /// The name of the torrent's own folder. None for a single file, which goes without.
    pub subfolder: Option<PathBuf>,
}

impl Engine {
    // ---- limits ----

    /// Bytes per second, 0 for no limit.
    pub fn set_limits(&self, id: usize, down: u32, up: u32) -> anyhow::Result<()> {
        let hash = self.handle(id)?.info_hash().as_string();
        {
            let mut g = self.meta.lock();
            let m = g.entry(hash).or_default();
            (m.down_limit, m.up_limit) = (down, up);
        }
        self.save_meta();
        self.apply_limits(id);
        Ok(())
    }

    /// The engine does not remember them between runs.
    pub(crate) fn apply_limits(&self, id: usize) {
        let Ok(h) = self.handle(id) else { return };
        let hash = h.info_hash().as_string();
        let meta = self.meta.lock();
        let (down, up) = meta
            .get(&hash)
            .map_or((0, 0), |m| (m.down_limit, m.up_limit));
        drop(meta);
        h.set_ratelimits(crate::engine::limits_of(down, up));
    }

    // ---- trackers and checking ----

    pub async fn set_trackers(&self, id: usize, trackers: Vec<String>) -> anyhow::Result<()> {
        let mut clean: Vec<String> = vec![];
        for t in trackers.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            let url = url::Url::parse(t).ok().filter(|u| {
                matches!(u.scheme(), "http" | "https" | "udp") && u.host_str().is_some()
            });
            let url = url.with_context(|| format!("not a tracker address: {t}"))?;
            if !clean.iter().any(|c| *c == url.as_str()) {
                clean.push(url.into());
            }
        }
        if clean.len() > 200 {
            bail!("too many trackers");
        }
        self.reseat(id, None, async |seat| {
            let old = BASE64_STANDARD.decode(&seat.torrent)?;
            seat.torrent = BASE64_STANDARD.encode(bencode::with_trackers(&old, &clean)?);
            Ok(())
        })
        .await
    }

    /// Reads all the files again and downloads what is missing or damaged.
    pub async fn recheck(&self, id: usize) -> anyhow::Result<()> {
        self.reseat(id, None, async |seat| {
            seat.have = None;
            Ok(())
        })
        .await
    }

    /// Takes the torrent out, lets `change` do its work, and puts it back, changed or not.
    /// While its files are being checked that is an error, unless there is somebody who can wait
    /// and be stopped.
    async fn reseat(
        &self,
        id: usize,
        patient: Option<&Progress>,
        change: impl AsyncFnOnce(&mut Seat) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let (_one_at_a_time, h) = loop {
            let lock = self.seat_lock.lock().await;
            let h = self.handle(id)?;
            if !matches!(h.stats().state, TorrentStatsState::Initializing { .. }) {
                break (lock, h);
            }
            let Some(p) = patient else {
                bail!("wait until the files are checked");
            };
            if p.stop.load(Relaxed) {
                bail!("cancelled");
            }
            drop((lock, h));
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        let as_it_was = self.describe(&h);
        let paused = h.is_paused();
        if !matches!(
            h.stats().state,
            TorrentStatsState::Paused | TorrentStatsState::Error
        ) {
            self.session.pause(&h).await?;
        }
        let have = self.api.api_dump_haves(TorrentIdOrHash::Id(id)).ok();
        let (torrent, files) = h.with_metadata(|m| {
            let files = m.file_infos.iter().map(|f| f.relative_filename.clone());
            (m.torrent_bytes.clone(), files.collect::<Vec<_>>())
        })?;
        let old = Seat {
            id,
            hash: h.info_hash().as_string(),
            torrent: BASE64_STANDARD.encode(torrent),
            have: have.map(|(bits, _)| BASE64_STANDARD.encode(bits.as_raw_slice())),
            folder: h.output_folder().to_path_buf(),
            from: None,
            files,
            only_files: h.only_files(),
            paused,
        };
        drop(h);
        self.write_note(&old)?;
        // The list shows it as it was, or it would blink.
        self.out.lock().insert(id, as_it_was);
        let gone = self.session.delete(TorrentIdOrHash::Id(id), false).await;
        let mut seat = old.clone();
        let changed = match gone {
            Ok(()) => change(&mut seat).await,
            Err(e) => Err(e),
        };
        let back = match &changed {
            Ok(()) => match self.put_back(&seat).await {
                Ok(()) => Ok(()),
                Err(e) => self.put_back(&old).await.and(Err(e)),
            },
            Err(_) => self.put_back(&old).await,
        };
        self.out.lock().remove(&id);
        changed.and(back)
    }

    fn write_note(&self, seat: &Seat) -> anyhow::Result<()> {
        settings::save(&self.data_dir.join(NOTE), seat).context("cannot write to the disk")
    }

    async fn put_back(&self, seat: &Seat) -> anyhow::Result<()> {
        let torrent = BASE64_STANDARD.decode(&seat.torrent)?;
        if let Some(have) = &seat.have {
            self.write_have(&seat.hash, &BASE64_STANDARD.decode(have)?)?;
        }
        let folder = seat.folder.to_str().context("unsupported folder name")?;
        let options = AddTorrentOptions {
            paused: seat.paused,
            only_files: seat.only_files.clone(),
            overwrite: true,
            output_folder: Some(folder.to_owned()),
            preferred_id: Some(seat.id),
            ..Default::default()
        };
        match self
            .session
            .add_torrent(AddTorrent::from_bytes(torrent), Some(options))
            .await?
        {
            AddTorrentResponse::ListOnly(_) => bail!("unexpected answer from the engine"),
            _ => {
                self.apply_limits(seat.id);
                let _ = fs::remove_file(self.data_dir.join(NOTE));
                Ok(())
            }
        }
    }

    /// Tells the engine which pieces are there. It tries a few of them before it believes it.
    pub(crate) fn write_have(&self, hash: &str, bits: &[u8]) -> io::Result<()> {
        let dir = self.data_dir.join("session");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(format!("{hash}.bitv")), bits)
    }

    /// Roy was killed while a torrent was out. Call once, before anything else.
    pub(crate) async fn finish_interrupted(&self) {
        let note = self.data_dir.join(NOTE);
        if !note.exists() {
            return;
        }
        let mut seat: Seat = settings::load(&note);
        if seat.torrent.is_empty() || self.find(&seat.hash).is_some() {
            let _ = fs::remove_file(note);
            return;
        }
        if let Some(from) = seat.from.take()
            && let Err(e) = rename_all(&from, &seat.folder, &seat.files)
        {
            tracing::warn!("some files stay in {}: {e:#}", from.display());
            let _ = rename_all(&seat.folder, &from, &seat.files);
            seat.folder = from;
        }
        if let Err(e) = self.put_back(&seat).await {
            tracing::error!("cannot put a torrent back: {e:#}");
        }
    }

    // ---- moving ----

    /// Moves the files to another folder. The work goes on in the background, see `tick`.
    pub fn move_to(&self, id: usize, to: &Path) -> anyhow::Result<()> {
        if !to.is_absolute() {
            bail!("the download folder must be a full path");
        }
        let h = self.handle(id)?;
        let hash = h.info_hash().as_string();
        if self.shared.read().contains_key(&hash) {
            bail!("these are your own files, Roy does not move them");
        }
        let mut g = self.meta.lock();
        let m = g.entry(hash).or_default();
        if m.moving.is_some() {
            bail!("this torrent is being moved already");
        }
        m.moving = Some(Moving {
            to: to.to_path_buf(),
            resume: !h.is_paused() && !h.stats().finished,
        });
        drop(g);
        self.save_meta();
        Ok(())
    }

    pub fn cancel_move(&self, id: usize) -> anyhow::Result<()> {
        if let Some(p) = self.copying.lock().get(&id) {
            p.stop.store(true, Relaxed);
            return Ok(());
        }
        let hash = self.handle(id)?.info_hash().as_string();
        if let Some(m) = self.meta.lock().get_mut(&hash) {
            m.moving = None;
        }
        Ok(())
    }

    /// Stops copying one torrent, or all, and waits for it.
    pub(crate) async fn stop_moves(&self, only: Option<usize>) {
        let busy = || {
            let g = self.copying.lock();
            let mut mine = g.iter().filter(|(id, _)| only.is_none_or(|o| o == **id));
            mine.next().map(|(_, p)| p.clone())
        };
        for _ in 0..200 {
            let Some(p) = busy() else { return };
            p.stop.store(true, Relaxed);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// Starts the next move, one at a time so that disks are not torn between them.
    pub(crate) fn follow_moves(self: &Arc<Self>) {
        if !self.copying.lock().is_empty() {
            return;
        }
        let next = {
            let meta = self.meta.lock();
            self.session.with_torrents(|it| {
                for (id, h) in it {
                    let hash = h.info_hash().as_string();
                    let waiting = meta.get(&hash).is_some_and(|m| m.moving.is_some());
                    let s = h.stats().state;
                    if waiting && !matches!(s, TorrentStatsState::Initializing { .. }) {
                        return Some((id, hash));
                    }
                }
                None
            })
        };
        let Some((id, hash)) = next else { return };
        let progress = Arc::new(Progress::default());
        self.copying.lock().insert(id, progress.clone());
        let me = self.clone();
        tokio::spawn(async move {
            let done = me.carry(id, &hash, &progress).await;
            let leaving = me.leaving.load(Relaxed);
            let resume = {
                let mut g = me.meta.lock();
                let m = g.entry(hash).or_default();
                // Roy is closing: the move goes on next time.
                if leaving && done.is_err() {
                    false
                } else {
                    m.moving.take().is_some_and(|m| m.resume)
                }
            };
            me.copying.lock().remove(&id);
            me.save_meta();
            if resume && let Err(e) = me.resume(id).await {
                tracing::warn!("cannot go on after moving: {e:#}");
            }
            match done {
                Ok(()) => me.mark_downloaded(id),
                Err(e) if progress.stop.load(Relaxed) => tracing::info!("not moved: {e:#}"),
                Err(e) => {
                    let name = me.handle(id).ok().and_then(|h| h.name());
                    me.trouble.lock().push(Event::Trouble {
                        name: name.unwrap_or_default(),
                        error: format!("{e:#}"),
                    });
                }
            }
        });
    }

    async fn carry(&self, id: usize, hash: &str, progress: &Arc<Progress>) -> anyhow::Result<()> {
        let moving = self.meta.lock().get(hash).and_then(|m| m.moving.clone());
        let to = moving.context("nowhere to move")?.to;
        // It may be out at this moment, for a new check of its files.
        drop(self.seat_lock.lock().await);
        let files = self.files_of(id).await?;
        let target = match &files.subfolder {
            Some(s) => to.join(s),
            None => to,
        };
        if target == files.root {
            return Ok(());
        }
        fs::create_dir_all(&target)
            .with_context(|| format!("cannot create {}", target.display()))?;
        if fs::canonicalize(&target)? == fs::canonicalize(&files.root)? {
            return Ok(());
        }
        let taken = |f: &&(PathBuf, u64)| target.join(&f.0).symlink_metadata().is_ok();
        if let Some((f, _)) = files.there.iter().find(taken) {
            remove_empty(&target, &[], files.subfolder.is_some());
            bail!("there is a file with this name already: {}", f.display());
        }

        let names: Vec<PathBuf> = files.there.iter().map(|f| f.0.clone()).collect();
        let own_folder = files.subfolder.is_some();
        let same_disk = same_disk(&files.root, &target);
        if !same_disk {
            let need: u64 = files.there.iter().map(|f| f.1).sum();
            if Engine::free_space(&target).is_some_and(|free| free < need) {
                bail!("not enough space there");
            }
            // What is complete no longer changes, so others can go on reading it meanwhile.
            let h = self.handle(id)?;
            if !h.stats().finished && !h.is_paused() {
                self.session.pause(&h).await?;
            }
            drop(h);
            progress.total.store(need, Relaxed);
            let (root, there, p) = (files.root.clone(), files.there.clone(), progress.clone());
            let t = target.clone();
            let copied = tokio::task::spawn_blocking(move || copy_all(&root, &t, &there, &p));
            if let Err(e) = copied.await.context("copying crashed").flatten() {
                drop_parts(&target, &names);
                remove_empty(&target, &names, own_folder);
                return Err(e);
            }
        }

        let root = files.root.clone();
        let switched = self
            .reseat(id, Some(progress), async |seat| {
                seat.folder = target.clone();
                if !same_disk {
                    for f in &names {
                        fs::rename(part(&target.join(f)), target.join(f))?;
                    }
                    return Ok(());
                }
                let mut note = seat.clone();
                note.from = Some(root.clone());
                self.write_note(&note)?;
                if let Err(e) = rename_all(&root, &target, &names) {
                    let _ = rename_all(&target, &root, &names);
                    return Err(e);
                }
                Ok(())
            })
            .await;
        if let Err(e) = switched {
            drop_parts(&target, &names);
            remove_empty(&target, &names, own_folder);
            return Err(e);
        }
        if !same_disk {
            for f in &names {
                // In use by a player, perhaps. A copy too many is better than an error.
                if let Err(e) = fs::remove_file(files.root.join(f)) {
                    tracing::warn!("{} stays in the old folder: {e}", f.display());
                }
            }
        }
        remove_empty(&files.root, &names, own_folder);
        Ok(())
    }

    async fn files_of(&self, id: usize) -> anyhow::Result<Files> {
        let h = self.handle(id)?;
        let root = h.output_folder().to_path_buf();
        let (torrent, names) = h.with_metadata(|m| {
            let real = m.file_infos.iter().filter(|f| !f.attrs.padding);
            let names: Vec<_> = real.map(|f| f.relative_filename.clone()).collect();
            (m.torrent_bytes.clone(), names)
        })?;
        drop(h);
        let subfolder = self.subfolder(torrent).await?;
        let there = names
            .into_iter()
            .filter_map(|f| {
                let m = root.join(&f).symlink_metadata().ok()?;
                m.is_file().then_some((f, m.len()))
            })
            .collect();
        Ok(Files {
            root,
            there,
            subfolder: (!subfolder.as_os_str().is_empty()).then_some(subfolder),
        })
    }
}

fn part(p: &Path) -> PathBuf {
    let mut p = p.as_os_str().to_owned();
    p.push(PART);
    p.into()
}

/// Whether a file can go from one to the other by changing its name alone.
fn same_disk(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
        dev(a).is_some() && dev(a) == dev(b)
    }
    #[cfg(not(unix))]
    {
        // A drive may also be mounted as a folder, which only shows when renaming fails.
        let disk = |p: &Path| {
            fs::canonicalize(p)
                .ok()?
                .components()
                .next()
                .map(|c| c.as_os_str().to_owned())
        };
        let probe = a.join(part(Path::new("probe")));
        let target = b.join(part(Path::new("probe")));
        if disk(a) != disk(b) || fs::write(&probe, "").is_err() {
            return false;
        }
        let ok = fs::rename(&probe, &target).is_ok();
        let _ = fs::remove_file(if ok { target } else { probe });
        ok
    }
}

/// Files that are not there any more have been renamed before, by a run that was cut short.
fn rename_all(from: &Path, to: &Path, files: &[PathBuf]) -> anyhow::Result<()> {
    for f in files {
        let (a, b) = (from.join(f), to.join(f));
        if a.symlink_metadata().is_err() {
            continue;
        }
        if let Some(dir) = b.parent() {
            fs::create_dir_all(dir)?;
        }
        if b.symlink_metadata().is_ok() {
            bail!("there is a file with this name already: {}", f.display());
        }
        fs::rename(&a, &b).with_context(|| format!("cannot move {}", f.display()))?;
    }
    Ok(())
}

fn copy_all(
    from: &Path,
    to: &Path,
    files: &[(PathBuf, u64)],
    progress: &Progress,
) -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let mut buf = vec![0; 1 << 20];
    for (f, size) in files {
        let (a, b) = (from.join(f), part(&to.join(f)));
        if let Some(dir) = b.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut a = fs::File::open(&a).with_context(|| format!("cannot read {}", f.display()))?;
        let mut b = fs::File::create(&b)?;
        let mut copied = 0;
        loop {
            if progress.stop.load(Relaxed) {
                bail!("cancelled");
            }
            let n = a.read(&mut buf)?;
            if n == 0 {
                break;
            }
            b.write_all(&buf[..n])
                .with_context(|| format!("cannot write {}", f.display()))?;
            copied += n as u64;
            progress.done.fetch_add(n as u64, Relaxed);
        }
        if copied != *size {
            bail!("the files changed while being read");
        }
        if let Ok(time) = a.metadata().and_then(|m| m.modified()) {
            let _ = b.set_modified(time);
        }
        b.sync_all()?;
    }
    Ok(())
}

fn drop_parts(target: &Path, files: &[PathBuf]) {
    for f in files {
        let _ = fs::remove_file(part(&target.join(f)));
    }
}

/// Removes the folders these files were in, if nothing else is there. `own` says that `root`
/// itself belongs to the torrent and is not just the place for all downloads.
fn remove_empty(root: &Path, files: &[PathBuf], own: bool) {
    let inside = files.iter().flat_map(|f| f.ancestors().skip(1));
    let mut dirs: Vec<&Path> = inside
        .filter(|d| !d.as_os_str().is_empty())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in dirs {
        let _ = fs::remove_dir(root.join(d));
    }
    if own {
        let _ = fs::remove_dir(root);
    }
}
