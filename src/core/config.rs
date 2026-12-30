//! `~/.config/dromedary/config.toml` holds what the user chooses (fine to keep in dotfiles: no secrets);
//! `~/.local/state/dromedary/state.toml` holds what the app remembers by itself.

use super::http::parse_base_url;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Navidrome,
    Lidarr,
    Audiobookshelf,
}

impl Service {
    pub const ALL: [Service; 3] = [Service::Navidrome, Service::Lidarr, Service::Audiobookshelf];

    pub fn name(self) -> &'static str {
        match self {
            Service::Navidrome => "Navidrome",
            Service::Lidarr => "Lidarr",
            Service::Audiobookshelf => "Audiobookshelf",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Service::Navidrome => "navidrome",
            Service::Lidarr => "lidarr",
            Service::Audiobookshelf => "audiobookshelf",
        }
    }

    pub fn uses_username(self) -> bool {
        self != Service::Lidarr
    }
}

/// Connection details for one service; the password or API key lives in the keyring.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub url: String,
    pub username: String,
}

impl Server {
    pub fn base_url(&self) -> Option<reqwest::Url> {
        parse_base_url(&self.url)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// On Omarchy, the colors of its current theme; elsewhere the same as `System`.
    #[default]
    Omarchy,
    System,
    Light,
    Dark,
}

/// Desert terracotta, the brand color.
pub const DEFAULT_ACCENT: &str = "#c2571f";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "es", "en", "de" or "nl"; empty follows the system.
    pub language: String,
    pub theme: Theme,
    pub accent: String,
    /// 0 = original quality.
    pub max_bit_rate: u32,
    /// Closing the window while something plays keeps the music going.
    pub keep_playing_on_close: bool,
    pub pinned_playlists: Vec<String>,
    /// Audiobookshelf podcasts that notify about new episodes.
    pub notify_podcasts: Vec<String>,
    /// Announce what plays here to the user's other devices, and show what plays on them.
    pub share_with_devices: bool,
    /// How the other devices call this one. Empty: the host name.
    pub device_name: String,
    pub servers: BTreeMap<Service, Server>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: String::new(),
            theme: Theme::default(),
            accent: DEFAULT_ACCENT.into(),
            max_bit_rate: 0,
            keep_playing_on_close: true,
            pinned_playlists: Vec::new(),
            notify_podcasts: Vec::new(),
            share_with_devices: true,
            device_name: String::new(),
            servers: BTreeMap::new(),
        }
    }
}

/// Another device that the user trusts, known by its public key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paired {
    pub id: String,
    pub name: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub window_width: i32,
    pub window_height: i32,
    pub maximized: bool,
    pub volume: f64,
    pub audio_device: String,
    /// Tells this device from the user's others. Made up the first time it's needed.
    pub device_id: String,
    /// Devices that may control this one.
    pub paired: Vec<Paired>,
    pub search_recents: Vec<String>,
    pub last_station: String,
    pub lidarr_quality: i64,
    pub lidarr_metadata: i64,
    pub lidarr_root: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            window_width: 1200,
            window_height: 800,
            maximized: false,
            volume: 100.0,
            audio_device: "auto".into(),
            device_id: String::new(),
            paired: Vec::new(),
            search_recents: Vec::new(),
            last_station: String::new(),
            lidarr_quality: 0,
            lidarr_metadata: 0,
            lidarr_root: String::new(),
        }
    }
}

/// Where everything is stored. The demo mode swaps in a throwaway root so it never touches real settings.
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
}

static PATHS: OnceLock<Paths> = OnceLock::new();

pub fn paths() -> &'static Paths {
    PATHS.get_or_init(|| {
        let dir = |variable: &str, fallback: &str| {
            std::env::var_os(variable)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback))
                .join("dromedary")
        };
        Paths {
            config: dir("XDG_CONFIG_HOME", ".config"),
            state: dir("XDG_STATE_HOME", ".local/state"),
            data: dir("XDG_DATA_HOME", ".local/share"),
            cache: dir("XDG_CACHE_HOME", ".cache"),
        }
    })
}

fn demo_root() -> PathBuf {
    std::env::temp_dir().join(format!("dromedary-demo-{}", std::process::id()))
}

/// Nothing of the demo stays behind when it closes.
pub fn remove_demo_paths() {
    let _ = std::fs::remove_dir_all(demo_root());
}

pub fn use_demo_paths() {
    let root = demo_root();
    let _ = PATHS.set(Paths { config: root.join("config"), state: root.join("state"), data: root.join("data"), cache: root.join("cache") });
}

/// Writes to a temporary file and renames it, so a crash never leaves a half-written file.
pub fn write_atomic(path: &Path, contents: &[u8], private: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // A dotfiles manager may have symlinked the file: replace its target, not the link.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mut temporary = path.clone().into_os_string();
    temporary.push(".tmp");
    let _ = std::fs::remove_file(&temporary);
    let mode = if private { 0o600 } else { 0o644 };
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&temporary)?;
    file.write_all(contents)?;
    std::fs::rename(&temporary, &path)
}

fn load<T: DeserializeOwned + Default>(path: &Path) -> T {
    let Ok(text) = std::fs::read_to_string(path) else { return T::default() };
    toml::from_str(&text).unwrap_or_else(|error| {
        // Likely a typo from editing by hand: keep the file so the next save doesn't wipe it.
        let backup = path.with_extension("toml.bad");
        eprintln!("dromedary: {}: {error}\nCopied to {}", path.display(), backup.display());
        let _ = std::fs::copy(path, backup);
        T::default()
    })
}

fn save<T: Serialize>(path: &Path, value: &T) {
    let result = toml::to_string_pretty(value).map_err(std::io::Error::other).and_then(|text| write_atomic(path, text.as_bytes(), false));
    if let Err(error) = result {
        eprintln!("dromedary: {}: {error}", path.display());
    }
}

impl Config {
    pub fn load() -> Self {
        load(&paths().config.join("config.toml"))
    }
    pub fn save(&self) {
        save(&paths().config.join("config.toml"), self);
    }
}

impl State {
    pub fn load() -> Self {
        load(&paths().state.join("state.toml"))
    }
    pub fn save(&self) {
        save(&paths().state.join("state.toml"), self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_tolerates_missing_keys() {
        let mut config = Config { theme: Theme::Dark, ..Config::default() };
        config.servers.insert(Service::Navidrome, Server { url: "http://x".into(), username: "luis".into() });
        assert_eq!(toml::from_str::<Config>(&toml::to_string_pretty(&config).unwrap()).unwrap(), config);
        let partial: Config = toml::from_str("max_bit_rate = 320").unwrap();
        assert_eq!(partial, Config { max_bit_rate: 320, ..Config::default() });
    }

    #[test]
    fn writes_through_symlinks_and_restricts_private_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("dromedary-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (real, link) = (dir.join("real.toml"), dir.join("link.toml"));
        std::fs::write(&real, "old").unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_atomic(&link, b"new", true).unwrap();
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
