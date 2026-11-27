// settings.json + shares.json in the config dir. The api key is only kept
// with "remember me". shares.json has ids and labels, never values.
// Both files are 0600 on unix.

use crate::api::{DEFAULT_BASE_URL, KeyKind};
use crate::share::Record;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub base_url: String,
    pub kind: KeyKind,
    pub dark: bool,
    pub seed: [u8; 3],
    pub remember: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    /// vault the shared values are parked in
    pub vault: String,
    pub cleanup: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.into(),
            kind: KeyKind::User,
            dark: true,
            seed: [0x67, 0x50, 0xA4],
            remember: false,
            api_key: String::new(),
            vault: String::new(),
            cleanup: true,
        }
    }
}

pub fn dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("co", "1claw", "share-once").map(|d| d.config_dir().to_path_buf())
}

fn read<T: for<'de> Deserialize<'de> + Default>(name: &str) -> T {
    dir().and_then(|d| std::fs::read_to_string(d.join(name)).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write(name: &str, s: &str) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let p = d.join(name);
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p) {
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
            let _ = f.write_all(s.as_bytes());
        }
    }
    #[cfg(not(unix))]
    let _ = std::fs::write(p, s);
}

impl Settings {
    pub fn load() -> Self {
        read("settings.json")
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            write("settings.json", &s);
        }
    }
}

pub fn load_records() -> Vec<Record> {
    read("shares.json")
}

pub fn save_records(r: &[Record]) {
    if let Ok(s) = serde_json::to_string_pretty(r) {
        write("shares.json", &s);
    }
}
