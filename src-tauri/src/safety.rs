//! Torrents come from strangers. What in them is safe to open, what deserves a warning, and
//! how to tell the system that a file is not the user's own.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::Serialize;

/// Kinds of files that are only ever shown or played. Everything else, above all anything
/// that could run, opens as a folder. A list of dangerous kinds would never be complete.
const SHOWN: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "mov", "webm", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg",
    "vob", "ogv", "3gp", "mp3", "flac", "m4a", "m4b", "aac", "ogg", "oga", "opus", "wav", "wma",
    "ape", "aiff", "alac", "wv", "mka", "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff",
    "avif", "heic", "txt", "nfo", "srt", "ass", "ssa", "sub", "vtt", "pdf", "epub", "fb2", "mobi",
    "azw3", "djvu", "cbz", "cbr",
];

/// Kinds that run when opened. Only for warnings, so it does not have to be complete.
const PROGRAMS: &[&str] = &[
    "exe", "msi", "msp", "msix", "appx", "com", "scr", "pif", "bat", "cmd", "ps1", "vbs", "vbe",
    "js", "jse", "wsf", "wsh", "hta", "lnk", "reg", "cpl", "msc", "jar", "docm", "xlsm", "pptm",
    "app", "pkg", "dmg", "command", "sh", "run", "desktop", "deb", "rpm", "appimage", "apk",
];

/// Name and kind. Windows drops dots and spaces at the end: "a.exe. " is "a.exe" to it.
fn split_kind(name: &str) -> Option<(&str, String)> {
    let name = name.trim_end_matches(['.', ' ']);
    let (stem, kind) = name.rsplit_once('.')?;
    Some((stem, kind.to_lowercase()))
}

pub fn safe_to_open(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    split_kind(&name).is_some_and(|(_, k)| SHOWN.contains(&k.as_str())) && !path.is_symlink()
}

/// Whether opening this folder just shows what is in it. Torrents name their own folders, and
/// "Film.app" is a program to macOS, while "Film.{...}" can be anything to Windows.
pub fn plain_folder(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    !(cfg!(target_os = "macos") && name.contains('.')) && !name.contains('{')
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    /// Runs when opened. Normal for software, strange for a film.
    Program,
    /// A program that pretends to be something else: "film.mkv.exe".
    Disguised,
}

pub fn risk(path: &Path) -> Option<Risk> {
    // "Film.app" is a folder, and to macOS a program.
    let parts = path.iter().map(|p| p.to_string_lossy());
    parts
        .filter_map(|name| name_risk(&name))
        .max_by_key(|r| *r as u8)
}

fn name_risk(name: &str) -> Option<Risk> {
    let (stem, kind) = split_kind(name)?;
    if !PROGRAMS.contains(&kind.as_str()) {
        return None;
    }
    let second = split_kind(stem).map(|(_, k)| k);
    // "index.ts.js" is ordinary for source code.
    let fake_kind = second.is_some_and(|k| k != "ts" && SHOWN.contains(&k.as_str()));
    // Pushes the real kind out of sight.
    let gap = stem.contains("     ");
    let turned = crate::engine::printable(name) != name;
    Some(if fake_kind || gap || turned {
        Risk::Disguised
    } else {
        Risk::Program
    })
}

/// Ends the name of a disguised program on the disk, where nothing opens it by accident.
///
/// Leaving such a file out is not enough: data comes in pieces that do not stop where a file
/// ends, so a small one arrives together with its neighbour.
const BLOCKED: &str = ".blocked";

pub fn stored_name(path: PathBuf) -> PathBuf {
    if risk(&path) != Some(Risk::Disguised) {
        return path;
    }
    let mut p = path.into_os_string();
    p.push(BLOCKED);
    p.into()
}

/// What `stored_name` was made from.
pub fn name_in_torrent(path: &Path) -> PathBuf {
    let plain = path.to_str().and_then(|p| p.strip_suffix(BLOCKED));
    match plain.map(Path::new) {
        Some(p) if risk(p) == Some(Risk::Disguised) => p.to_path_buf(),
        _ => path.to_path_buf(),
    }
}

/// Tells the system that the file came from the internet, as browsers do. Then SmartScreen on
/// Windows and Gatekeeper on macOS look at a program before it first runs, and Office opens
/// documents in protected view.
#[cfg(windows)]
pub fn mark_downloaded(path: &Path) -> io::Result<()> {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n")
}

#[cfg(target_os = "macos")]
pub fn mark_downloaded(path: &Path) -> io::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    xattr::set(
        path,
        "com.apple.quarantine",
        format!("0081;{now:x};Roy;").as_bytes(),
    )
}

/// Linux has no such mark. Files are not executable there unless the user makes them so.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn mark_downloaded(_: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disguised_programs_do_not_open() {
        let s = |n: &str| stored_name(n.into());
        assert_eq!(s("Film/a.mkv.exe"), Path::new("Film/a.mkv.exe.blocked"));
        assert_eq!(risk(&s("Film/a.mkv.exe")), None);
        assert!(!safe_to_open(&s("Film/a.mkv.exe")));
        for same in ["Film/a.mkv", "setup.exe", "notes.blocked"] {
            assert_eq!(s(same), Path::new(same));
            assert_eq!(name_in_torrent(Path::new(same)), Path::new(same));
        }
        assert_eq!(name_in_torrent(&s("a.mkv.exe")), Path::new("a.mkv.exe"));
    }

    #[test]
    fn warns_about_programs_and_disguises() {
        let r = |n: &str| risk(Path::new(n));
        for n in [
            "Film/film.mkv",
            "a.iso",
            "readme.txt",
            "no kind",
            "src/index.d.ts",
            ".exe files",
        ] {
            assert_eq!(r(n), None, "{n}");
        }
        for n in [
            "Game/setup.exe",
            "setup.v1.2.EXE",
            "a.msi. ",
            "src/index.ts.js",
            "Roy.app/Contents/x",
        ] {
            assert_eq!(r(n), Some(Risk::Program), "{n}");
        }
        for n in [
            "Film/film.mkv.exe",
            "photo.JPG.scr",
            "film.mp4.lnk",
            "book.pdf   .exe",
            "film                    .exe",
            "film\u{202e}vkm.exe",
            "film.mkv.exe..",
        ] {
            assert_eq!(r(n), Some(Risk::Disguised), "{n}");
        }
    }
}
