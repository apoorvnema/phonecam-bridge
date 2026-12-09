//! What the app remembers between runs: camera settings and Wi-Fi phones. A small JSON file in
//! the OS config folder. A missing or broken file just means defaults.

use crate::pipeline::StreamSettings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A phone the user connected over Wi-Fi (`ip:port`), reconnected automatically while it's around.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownDevice {
    pub addr: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    #[serde(default)]
    pub settings: StreamSettings,
    #[serde(default)]
    pub known_wifi: Vec<KnownDevice>,
}

impl Stored {
    pub fn remember(&mut self, addr: &str, model: Option<String>) -> bool {
        match self.known_wifi.iter_mut().find(|k| k.addr == addr) {
            Some(k) if model.is_none() || k.model == model => false,
            Some(k) => {
                k.model = model;
                true
            }
            None => {
                self.known_wifi.push(KnownDevice {
                    addr: addr.to_owned(),
                    model,
                });
                true
            }
        }
    }

    pub fn forget(&mut self, addr: &str) -> bool {
        let before = self.known_wifi.len();
        self.known_wifi.retain(|k| k.addr != addr);
        before != self.known_wifi.len()
    }
}

pub struct Store {
    path: Option<PathBuf>,
}

impl Store {
    /// `None`: keep everything in memory only (tests, or no config folder).
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Stored {
        self.path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data: &Stored) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(path, &serde_json::to_vec_pretty(data).unwrap_or_default()) {
            tracing::warn!(error = %e, path = %path.display(), "could not save settings");
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remember_and_forget() {
        let mut s = Stored::default();
        assert!(s.remember("192.168.1.23:5555", None));
        assert!(!s.remember("192.168.1.23:5555", None), "no change");
        assert!(s.remember("192.168.1.23:5555", Some("Pixel Test".into())));
        assert_eq!(s.known_wifi.len(), 1);
        assert!(s.forget("192.168.1.23:5555"));
        assert!(!s.forget("192.168.1.23:5555"));
    }

    #[test]
    fn round_trips_through_a_file() {
        let dir = std::env::temp_dir().join(format!("pcb-store-test-{}", std::process::id()));
        let store = Store::new(Some(dir.join("settings.json")));
        assert_eq!(
            store.load(),
            Stored::default(),
            "missing file means defaults"
        );
        let mut data = Stored::default();
        data.settings.camera = "front".into();
        data.remember("10.0.0.5:5555", Some("Pixel Test".into()));
        store.save(&data);
        assert_eq!(store.load(), data);
        std::fs::write(dir.join("settings.json"), "not json").unwrap();
        assert_eq!(
            store.load(),
            Stored::default(),
            "broken file means defaults"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
