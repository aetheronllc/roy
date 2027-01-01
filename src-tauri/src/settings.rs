//! User settings and small per-torrent bookkeeping, both stored as JSON.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Speeds are bytes per second; 0 means "no limit".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub folder: PathBuf,
    pub down_limit: u32,
    pub up_limit: u32,
    /// Slow mode swaps the limits above for the pair below.
    pub slow: bool,
    pub slow_down: u32,
    pub slow_up: u32,
    /// Turn slow mode on and off by the clock. Minutes since midnight, local time; a period
    /// that ends before it starts goes on past midnight.
    pub slow_auto: bool,
    pub slow_from: u16,
    pub slow_to: u16,
    /// Stop seeding once uploaded / size reaches this. 0 means never.
    pub seed_ratio: f64,
    /// 0 picks a free port on every start.
    pub port: u16,
    pub upnp: bool,
    pub keep_in_tray: bool,
    pub notify: bool,
    pub check_updates: bool,
    /// "system" | "light" | "dark"
    pub theme: String,
    /// "" follows the system language.
    pub lang: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            down_limit: 0,
            up_limit: 0,
            slow: false,
            slow_down: 1024 * 1024,
            slow_up: 128 * 1024,
            slow_auto: false,
            slow_from: 9 * 60,
            slow_to: 18 * 60,
            seed_ratio: 0.0,
            port: 0,
            upnp: true,
            keep_in_tray: true,
            notify: true,
            check_updates: true,
            theme: "system".into(),
            lang: String::new(),
        }
    }
}

impl Settings {
    /// Whether the clock says slow, `minute` being minutes since midnight.
    pub fn slow_at(&self, minute: u16) -> bool {
        let (from, to) = (self.slow_from, self.slow_to);
        if from <= to {
            (from..to).contains(&minute)
        } else {
            minute >= from || minute < to
        }
    }

    /// The (download, upload) limits in force right now.
    pub fn effective_limits(&self) -> (u32, u32) {
        if self.slow {
            (self.slow_down, self.slow_up)
        } else {
            (self.down_limit, self.up_limit)
        }
    }
}

/// What the engine itself does not remember between runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Meta {
    /// Unix seconds.
    pub added_at: u64,
    pub finished_at: Option<u64>,
    /// Set for the user's own files: the folder they are in. Never written to or deleted.
    pub shared: Option<PathBuf>,
    /// Uploaded in earlier runs, before the engine's own counter restarted.
    pub uploaded_before: u64,
    /// The engine's counter when we last looked.
    pub uploaded_now: u64,
}

impl Meta {
    /// Feed the engine's upload counter, which drops to 0 on pause and restart.
    pub fn track_upload(&mut self, counter: u64) -> u64 {
        if counter < self.uploaded_now {
            self.uploaded_before += self.uploaded_now;
        }
        self.uploaded_now = counter;
        self.uploaded_before + counter
    }
}

pub type MetaMap = HashMap<String, Meta>;

/// A missing file gives the default. A damaged one is kept aside as `*.broken`
/// rather than silently overwritten.
pub fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(bytes) = fs::read(path) else {
        return T::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        tracing::warn!("{} is damaged, starting fresh: {e}", path.display());
        let _ = fs::rename(path, path.with_extension("broken"));
        T::default()
    })
}

/// Write to a temporary file, then rename, so a crash never leaves half a file.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_total_survives_counter_resets() {
        let mut m = Meta::default();
        assert_eq!(m.track_upload(100), 100);
        assert_eq!(m.track_upload(250), 250);
        assert_eq!(m.track_upload(0), 250); // paused
        assert_eq!(m.track_upload(0), 250);
        assert_eq!(m.track_upload(40), 290); // resumed
    }

    #[test]
    fn slow_mode_swaps_limits() {
        let mut s = Settings {
            down_limit: 10,
            up_limit: 20,
            slow_down: 1,
            slow_up: 2,
            ..Default::default()
        };
        assert_eq!(s.effective_limits(), (10, 20));
        s.slow = true;
        assert_eq!(s.effective_limits(), (1, 2));
    }

    #[test]
    fn slow_hours() {
        let at = |from, to, minute| {
            Settings {
                slow_from: from,
                slow_to: to,
                ..Default::default()
            }
            .slow_at(minute)
        };
        assert!(!at(540, 1080, 539) && at(540, 1080, 540));
        assert!(at(540, 1080, 1079) && !at(540, 1080, 1080));
        // Past midnight.
        assert!(at(1380, 420, 1439) && at(1380, 420, 0) && at(1380, 420, 419));
        assert!(!at(1380, 420, 420) && !at(1380, 420, 1379));
        assert!(!at(600, 600, 600), "an empty period is never");
    }

    #[test]
    fn damaged_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        fs::write(&p, b"{ nope").unwrap();
        assert_eq!(load::<Settings>(&p), Settings::default());
        assert!(dir.path().join("settings.broken").exists());
    }

    #[test]
    fn unknown_and_missing_fields_are_fine() {
        let s: Settings = serde_json::from_str(r#"{"downLimit": 5, "future": true}"#).unwrap();
        assert_eq!(s.down_limit, 5);
        assert!(s.keep_in_tray);
    }
}
