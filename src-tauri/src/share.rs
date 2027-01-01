//! Makes a torrent out of the user's own files.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
};

use anyhow::{Context, bail};
use sha1::{Digest, Sha1};

/// Shared with the UI while hashing, which takes minutes for a big folder.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub stop: AtomicBool,
}

pub struct Made {
    pub torrent: Vec<u8>,
    /// Where the files are, in the sense the engine means it.
    pub folder: PathBuf,
}

/// Left behind by the system, of no use to anyone else.
const JUNK: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];

/// Reads everything under `path` and describes it. Blocking: run it on its own thread.
pub fn make(path: &Path, progress: &Progress) -> anyhow::Result<Made> {
    let path = path
        .canonicalize()
        .with_context(|| format!("cannot read {}", path.display()))?;
    let name = text(path.file_name().context("a whole drive cannot be shared")?)?;
    let single = path.is_file();

    let mut files: Vec<(Vec<String>, PathBuf, u64)> = Vec::new();
    // Symbolic links are not followed: they may lead to things nobody meant to share.
    for entry in walkdir::WalkDir::new(&path).sort_by_file_name() {
        let entry = entry.context("cannot read the folder")?;
        if !entry.file_type().is_file() || JUNK.iter().any(|j| entry.file_name() == *j) {
            continue;
        }
        let inside = entry.path().strip_prefix(&path)?;
        let parts = inside
            .iter()
            .map(text)
            .collect::<anyhow::Result<Vec<_>>>()?;
        let size = entry.metadata()?.len();
        files.push((parts, entry.into_path(), size));
    }
    let total: u64 = files.iter().map(|f| f.2).sum();
    if total == 0 {
        bail!("there is nothing to share here");
    }
    progress.total.store(total, Relaxed);

    let piece = piece_length(total);
    let hashes = hash(&files, piece, progress)?;

    // Keys in a torrent go in alphabetical order.
    let mut t = b"d8:encoding5:UTF-84:infod".to_vec();
    if single {
        t.extend(format!("6:lengthi{total}e").bytes());
    } else {
        t.extend(b"5:filesl");
        for (parts, _, size) in &files {
            t.extend(format!("d6:lengthi{size}e4:pathl").bytes());
            parts.iter().for_each(|p| string(&mut t, p.as_bytes()));
            t.extend(b"ee");
        }
        t.extend(b"e");
    }
    t.extend(b"4:name");
    string(&mut t, name.as_bytes());
    t.extend(format!("12:piece lengthi{piece}e6:pieces").bytes());
    string(&mut t, &hashes);
    t.extend(b"ee");

    let folder = if single {
        path.parent()
            .context("a whole drive cannot be shared")?
            .to_path_buf()
    } else {
        path
    };
    Ok(Made { torrent: t, folder })
}

fn hash(
    files: &[(Vec<String>, PathBuf, u64)],
    piece: u64,
    progress: &Progress,
) -> anyhow::Result<Vec<u8>> {
    let mut hashes = Vec::new();
    let mut sha = Sha1::new();
    let mut room = piece;
    let mut buf = vec![0; 1 << 20];
    for (_, path, size) in files {
        let mut file =
            File::open(path).with_context(|| format!("cannot read {}", path.display()))?;
        let mut left = *size;
        while left > 0 {
            if progress.stop.load(Relaxed) {
                bail!("cancelled");
            }
            let want = (buf.len() as u64).min(room).min(left) as usize;
            let got = file.read(&mut buf[..want])?;
            if got == 0 {
                bail!("the files changed while being read");
            }
            sha.update(&buf[..got]);
            left -= got as u64;
            room -= got as u64;
            progress.done.fetch_add(got as u64, Relaxed);
            if room == 0 {
                hashes.extend_from_slice(&sha.finalize_reset());
                room = piece;
            }
        }
    }
    if room < piece {
        hashes.extend_from_slice(&sha.finalize());
    }
    Ok(hashes)
}

/// Around a thousand pieces, from 64 KB to 16 MB each.
fn piece_length(total: u64) -> u64 {
    (total / 1000).next_power_of_two().clamp(64 << 10, 16 << 20)
}

fn string(out: &mut Vec<u8>, s: &[u8]) {
    out.extend(format!("{}:", s.len()).bytes());
    out.extend_from_slice(s);
}

fn text(s: &std::ffi::OsStr) -> anyhow::Result<String> {
    let s = s
        .to_str()
        .with_context(|| format!("unsupported file name {}", s.display()))?;
    Ok(s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piece_lengths() {
        assert_eq!(piece_length(1), 64 << 10);
        assert_eq!(piece_length(1_000_000_000), 1 << 20);
        assert_eq!(piece_length(1 << 50), 16 << 20);
    }

    #[test]
    fn stops_when_asked() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a"), [0; 100]).unwrap();
        let p = Progress::default();
        p.stop.store(true, Relaxed);
        assert_eq!(make(d.path(), &p).err().unwrap().to_string(), "cancelled");
    }

    #[test]
    fn nothing_to_share() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("empty"), "").unwrap();
        std::fs::write(d.path().join(".DS_Store"), "junk").unwrap();
        assert!(make(d.path(), &Progress::default()).is_err());
        assert!(make(&d.path().join("missing"), &Progress::default()).is_err());
    }
}
