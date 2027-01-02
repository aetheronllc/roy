//! Reads the lists of qBittorrent and µTorrent, so that their torrents can go on in Roy.
//! Only reads: their own files are never changed.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use serde::Serialize;

use crate::{
    bencode::{self, Dict, Value},
    engine::{Engine, printable},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Client {
    #[serde(rename = "qBittorrent")]
    QBittorrent,
    #[serde(rename = "µTorrent")]
    UTorrent,
}

/// What another client says about one torrent.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub torrent: Vec<u8>,
    pub trackers: Vec<String>,
    /// Where the files may be, in the order of likelihood: the folder of the torrent itself for
    /// many files, the folder around it for one.
    pub places: Vec<Place>,
    pub paused: bool,
    /// It claims to have everything.
    pub complete: bool,
    /// It claims to have something.
    pub started: bool,
    /// Files that are not wanted, by number.
    pub skipped: Vec<usize>,
    /// What it adds to the names of unfinished files.
    pub suffix: &'static str,
    /// Unix seconds.
    pub added_at: u64,
    pub uploaded: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// The files are right in this folder.
    In(PathBuf),
    /// The files are in the torrent's own folder inside of this one.
    Under(PathBuf),
    /// The only file is exactly this.
    File(PathBuf),
}

/// Folders where the clients keep their lists on this system.
pub fn usual_places() -> Vec<(Client, PathBuf)> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let mut all = vec![];
    let mut add = |c, base: Option<PathBuf>, rest: &str| {
        if let Some(b) = base {
            all.push((c, b.join(rest)));
        }
    };
    use Client::*;
    if cfg!(windows) {
        add(QBittorrent, var("LOCALAPPDATA"), "qBittorrent/BT_backup");
        add(UTorrent, var("APPDATA"), "uTorrent");
        add(UTorrent, var("APPDATA"), "BitTorrent");
    } else if cfg!(target_os = "macos") {
        let support = "Library/Application Support";
        add(
            QBittorrent,
            var("HOME"),
            &format!("{support}/qBittorrent/BT_backup"),
        );
        add(UTorrent, var("HOME"), &format!("{support}/uTorrent"));
    } else {
        add(QBittorrent, var("XDG_DATA_HOME"), "qBittorrent/BT_backup");
        add(
            QBittorrent,
            var("HOME"),
            ".local/share/qBittorrent/BT_backup",
        );
        let flatpak = ".var/app/org.qbittorrent.qBittorrent/data/qBittorrent/BT_backup";
        add(QBittorrent, var("HOME"), flatpak);
    }
    all
}

/// Reads a folder picked by hand, whichever client it belongs to.
pub fn read(folder: &Path) -> Option<(Client, Vec<Record>)> {
    if folder.join("resume.dat").is_file() {
        return Some((Client::UTorrent, utorrent(folder)));
    }
    let found = qbittorrent(folder);
    (!found.is_empty()).then_some((Client::QBittorrent, found))
}

/// Nothing these clients write is anywhere near this size.
const MAX: u64 = 64 << 20;

fn load(path: &Path) -> Option<Vec<u8>> {
    let size = fs::metadata(path).ok()?.len();
    (size <= MAX).then(|| fs::read(path).ok())?
}

fn get<'a, 'b>(d: &'b Dict<'a>, key: &str) -> Option<&'b Value<'a>> {
    d.get(key.as_bytes())
}

fn path_of(v: Option<&Value>) -> Option<PathBuf> {
    let p = PathBuf::from(v?.text()?);
    (!p.as_os_str().is_empty() && p.is_absolute()).then_some(p)
}

fn positive(v: Option<&Value>) -> u64 {
    v.and_then(Value::int).map_or(0, |i| i.max(0) as u64)
}

/// A pair of files for each torrent: `<hash>.torrent` and `<hash>.fastresume`.
fn qbittorrent(folder: &Path) -> Vec<Record> {
    let Ok(dir) = fs::read_dir(folder) else {
        return vec![];
    };
    let mut names: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
    names.retain(|p| p.extension().is_some_and(|e| e == "fastresume"));
    names.sort();
    names
        .iter()
        .filter_map(|p| {
            let torrent = load(&p.with_extension("torrent"))?;
            let resume = load(p)?;
            let v = bencode::parse(&resume).ok()?;
            let d = v.dict()?;
            let trackers = get(d, "trackers").map(Value::list).unwrap_or_default();
            let trackers = trackers.iter().flat_map(|tier| tier.list());
            let pieces = get(d, "pieces").and_then(Value::bytes).unwrap_or_default();
            let priorities = get(d, "file_priority").map(Value::list).unwrap_or_default();
            let skip = priorities.iter().enumerate();
            let skip = skip.filter(|(_, p)| p.int() == Some(0)).map(|(i, _)| i);
            // While it downloads, the files may be in a folder for unfinished ones.
            let save = ["save_path", "qBt-savePath", "qBt-downloadPath"];
            let places = save.iter().filter_map(|k| path_of(get(d, k)));
            let places = places.flat_map(|p| [Place::Under(p.clone()), Place::In(p)]);
            Some(Record {
                torrent,
                trackers: trackers.filter_map(Value::text).collect(),
                places: places.collect(),
                paused: positive(get(d, "paused")) != 0 && positive(get(d, "auto_managed")) == 0,
                complete: !pieces.is_empty() && pieces.iter().all(|p| p & 1 == 1),
                started: pieces.iter().any(|p| p & 1 == 1)
                    || positive(get(d, "total_downloaded")) > 0,
                skipped: skip.collect(),
                suffix: ".!qB",
                added_at: positive(get(d, "added_time")),
                uploaded: positive(get(d, "total_uploaded")),
            })
        })
        .collect()
}

/// One file about all torrents, `resume.dat`, with the torrents beside it.
fn utorrent(folder: &Path) -> Vec<Record> {
    let Some(resume) = load(&folder.join("resume.dat")) else {
        return vec![];
    };
    let Ok(v) = bencode::parse(&resume) else {
        return vec![];
    };
    let Some(all) = v.dict() else { return vec![] };
    all.iter()
        .filter_map(|(name, v)| {
            let d = v.dict()?;
            let name = String::from_utf8_lossy(name);
            if !name.to_lowercase().ends_with(".torrent") {
                return None;
            }
            // join() keeps a full path as it is.
            let torrent = load(&folder.join(&*name))?;
            let trackers = get(d, "trackers").map(Value::list).unwrap_or_default();
            // One byte for each file, 0x80 being "do not download".
            let prio = get(d, "prio").and_then(Value::bytes).unwrap_or_default();
            let skip = prio.iter().enumerate();
            let skip = skip.filter(|(_, p)| **p == 0x80).map(|(i, _)| i);
            let path = path_of(get(d, "path"));
            let places = path.into_iter();
            let places = places.flat_map(|p| [Place::In(p.clone()), Place::File(p)]);
            Some(Record {
                torrent,
                trackers: trackers.iter().filter_map(Value::text).collect(),
                places: places.collect(),
                // 0 is stopped, 3 is paused.
                paused: matches!(get(d, "started").and_then(Value::int), Some(0 | 3)),
                complete: positive(get(d, "completed_on")) > 0,
                started: positive(get(d, "downloaded")) > 0,
                skipped: skip.collect(),
                suffix: ".!ut",
                added_at: positive(get(d, "added_on")),
                uploaded: positive(get(d, "uploaded")),
            })
        })
        .collect()
}

/// Where the files really are.
#[derive(Clone, Debug, PartialEq)]
pub struct Located {
    pub folder: PathBuf,
    /// Files to rename before the start, from and to.
    pub renames: Vec<(PathBuf, PathBuf)>,
    /// Every wanted file is there and has its full size.
    pub whole: bool,
    /// How many of the wanted files are there.
    pub found: usize,
}

/// Looks for the files in each place and takes the one with the most of them. `files` are
/// paths inside of the torrent with sizes, `own` the torrent's own folder, if it has one.
pub fn locate(r: &Record, files: &[(PathBuf, u64)], own: Option<&Path>) -> Option<Located> {
    let mut best: Option<Located> = None;
    for place in &r.places {
        let (folder, only) = match (place, own, files) {
            (Place::Under(p), Some(own), _) => (p.join(own), None),
            (Place::Under(_), None, _) => continue,
            (Place::In(p), ..) => (p.clone(), None),
            (Place::File(p), _, [_]) => match p.parent() {
                Some(dir) => (dir.to_path_buf(), Some(p.clone())),
                None => continue,
            },
            (Place::File(_), ..) => continue,
        };
        let mut l = Located {
            folder,
            renames: vec![],
            whole: true,
            found: 0,
        };
        for (i, (name, size)) in files.iter().enumerate() {
            if r.skipped.contains(&i) {
                continue;
            }
            let right = l.folder.join(name);
            let here = only.clone().unwrap_or_else(|| right.clone());
            let mut unfinished = here.clone().into_os_string();
            unfinished.push(r.suffix);
            let len = |p: &Path| {
                fs::metadata(p)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
            };
            if let Some(n) = len(&here).filter(|n| n <= size) {
                l.found += 1;
                l.whole &= n == *size;
                if here != right {
                    l.renames.push((here, right));
                }
            } else if len(Path::new(&unfinished)).is_some_and(|n| n <= *size) {
                l.found += 1;
                l.whole = false;
                l.renames.push((unfinished.into(), right));
            } else {
                l.whole = false;
            }
        }
        if best.as_ref().is_none_or(|b| l.found > b.found) {
            best = Some(l);
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shape {
    /// The files are where they should be.
    Ready,
    /// Nothing has been downloaded yet.
    Fresh,
    /// The files are gone or were renamed. Roy would download everything again.
    Missing,
    /// In Roy's list already.
    Known,
    /// Not a torrent Roy can work with.
    Broken,
}

/// For the list the user chooses from.
#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    /// For `Engine::import`.
    pub key: usize,
    pub client: Client,
    pub name: String,
    pub size: u64,
    pub folder: PathBuf,
    pub shape: Shape,
    pub paused: bool,
}

pub(crate) struct Ready {
    record: Record,
    at: Located,
    hash: String,
    pieces: usize,
}

impl Engine {
    /// Torrents of other clients on this computer, or in a folder the user has picked.
    pub async fn look_for_others(&self, folder: Option<PathBuf>) -> anyhow::Result<Vec<Candidate>> {
        let picked = folder.is_some();
        let found = tokio::task::spawn_blocking(move || match folder {
            Some(f) => read(&f).into_iter().collect::<Vec<_>>(),
            None => {
                let places = usual_places().into_iter();
                places.filter_map(|(_, p)| read(&p)).collect()
            }
        })
        .await
        .context("reading the files crashed")?;
        if picked && found.is_empty() {
            bail!("no torrents of qBittorrent or uTorrent in this folder");
        }
        let mut list = vec![];
        let mut ready = vec![];
        for (client, records) in found {
            for r in records {
                let key = ready.len();
                let (c, r) = self.look_at(key, client, r).await;
                list.push(c);
                ready.push(r);
            }
        }
        *self.others.lock() = ready;
        Ok(list)
    }

    async fn look_at(
        &self,
        key: usize,
        client: Client,
        record: Record,
    ) -> (Candidate, Option<Ready>) {
        let mut c = Candidate {
            key,
            client,
            name: String::new(),
            size: 0,
            folder: PathBuf::new(),
            shape: Shape::Broken,
            paused: record.paused,
        };
        let Ok((hash, name, files, own, pieces)) = self.read_plan(&record.torrent).await else {
            return (c, None);
        };
        c.name = printable(&name);
        let wanted = files.iter().enumerate();
        let wanted = wanted.filter(|(i, _)| !record.skipped.contains(i));
        c.size = wanted.map(|(_, f)| f.1).sum();
        if self.find(&hash).is_some() {
            c.shape = Shape::Known;
            return (c, None);
        }
        let Some(at) = locate(&record, &files, own.as_deref()) else {
            return (c, None);
        };
        c.folder = at.folder.clone();
        c.shape = match at.found {
            0 if record.started || record.complete => Shape::Missing,
            0 => Shape::Fresh,
            _ => Shape::Ready,
        };
        let ready = Ready {
            record,
            at,
            hash,
            pieces,
        };
        (c, Some(ready))
    }

    /// Takes over one of the torrents found last time.
    pub async fn import(&self, key: usize) -> anyhow::Result<usize> {
        let ready = self.others.lock().get_mut(key).and_then(Option::take);
        let Ready {
            record: r,
            at,
            hash,
            pieces,
        } = ready.context("this torrent is no longer open, add it again")?;
        for (from, to) in &at.renames {
            if to.symlink_metadata().is_err() {
                fs::rename(from, to)
                    .with_context(|| format!("cannot rename {}", from.display()))?;
            }
        }
        let done = r.complete && at.whole;
        if done && r.skipped.is_empty() {
            // Saves reading terabytes again. The engine tries some pieces before it believes this.
            let mut bits = vec![0xff; pieces.div_ceil(8)];
            if let Some(last) = bits.last_mut() {
                *last <<= (8 - pieces % 8) % 8;
            }
            self.write_have(&hash, &bits)?;
        }
        let torrent = if r.trackers.is_empty() {
            r.torrent
        } else {
            bencode::with_trackers(&r.torrent, &r.trackers)?
        };
        let count = self.read_plan(&torrent).await?.2.len();
        let wanted = (0..count).filter(|i| !r.skipped.contains(i)).collect();
        let only = (!r.skipped.is_empty()).then_some(wanted);
        self.add_known(torrent, &at.folder, only, r.paused, |m| {
            m.added_at = r.added_at;
            m.uploaded_before = r.uploaded;
            m.finished_at = done.then_some(r.added_at);
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn torrent(name: &str) -> Vec<u8> {
        format!("d4:infod6:lengthi5e4:name{}:{name}ee", name.len()).into_bytes()
    }

    #[test]
    fn reads_qbittorrent() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("aa.torrent"), torrent("x")).unwrap();
        let save = d.path().join("Кино").to_string_lossy().into_owned();
        let resume = format!(
            "d10:added_timei7e12:auto_managedi0e13:file_priorityli1ei0ei7ee6:pausedi1e\
             6:pieces3:\u{1}\u{1}\u{1}9:save_path{}:{save}14:total_uploadedi99e\
             8:trackersll8:http://ael7:udp://beee",
            save.len()
        );
        fs::write(d.path().join("aa.fastresume"), resume).unwrap();
        fs::write(d.path().join("bb.fastresume"), "d4:junk").unwrap();
        fs::write(d.path().join("cc.fastresume"), "de").unwrap(); // no torrent beside it
        let (client, found) = read(d.path()).unwrap();
        assert_eq!((client, found.len()), (Client::QBittorrent, 1));
        let r = &found[0];
        assert_eq!(r.trackers, ["http://a", "udp://b"]);
        assert_eq!(r.places[0], Place::Under(save.into()));
        assert!(r.paused && r.complete && r.started);
        assert_eq!((&r.skipped[..], r.added_at, r.uploaded), (&[1][..], 7, 99));
    }

    #[test]
    fn reads_utorrent() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("Film.torrent"), torrent("Film.mkv")).unwrap();
        let path = d
            .path()
            .join("D")
            .join("Renamed.mkv")
            .to_string_lossy()
            .into_owned();
        let resume = format!(
            "d10:.fileguard4:abcd12:Film.torrentd8:added_oni5e12:completed_oni6e10:downloadedi5e\
             4:path{}:{path}4:prio1:\u{8}7:startedi2e8:trackersl8:http://ae8:uploadedi3eee",
            path.len()
        );
        fs::write(d.path().join("resume.dat"), resume).unwrap();
        let (client, found) = read(d.path()).unwrap();
        assert_eq!((client, found.len()), (Client::UTorrent, 1));
        let r = &found[0];
        assert!(!r.paused && r.complete && r.skipped.is_empty());
        assert_eq!(r.trackers, ["http://a"]);

        fs::create_dir(d.path().join("D")).unwrap();
        fs::write(&path, "12345").unwrap();
        let l = locate(r, &[("Film.mkv".into(), 5)], None).unwrap();
        assert_eq!(l.folder, d.path().join("D"));
        assert_eq!(l.renames, [(path.into(), d.path().join("D/Film.mkv"))]);
        assert!(l.whole);
    }

    #[test]
    fn finds_the_files() {
        let d = tempfile::tempdir().unwrap();
        let own = d.path().join("save/Album");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("a"), "123").unwrap();
        fs::write(own.join("b.!qB"), "1").unwrap();
        let r = Record {
            torrent: vec![],
            trackers: vec![],
            places: vec![
                Place::Under(d.path().join("elsewhere")),
                Place::In(d.path().join("save")),
                Place::Under(d.path().join("save")),
            ],
            paused: false,
            complete: true,
            started: true,
            skipped: vec![2],
            suffix: ".!qB",
            added_at: 0,
            uploaded: 0,
        };
        let files = [("a".into(), 3), ("b".into(), 9), ("c".into(), 9)];
        let l = locate(&r, &files, Some(Path::new("Album"))).unwrap();
        assert_eq!((&l.folder, l.found, l.whole), (&own, 2, false));
        assert_eq!(l.renames, [(own.join("b.!qB"), own.join("b"))]);
    }
}
