//! Follows Omarchy's current theme, live.

use gtk::gdk::RGBA;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use serde::Deserialize;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub background: RGBA,
    pub foreground: RGBA,
    pub accent: RGBA,
    pub light: bool,
}

/// Where Omarchy keeps the current theme: under the state directory since version 4, under the configuration before.
fn current_directory() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    [".local/state/omarchy/current", ".config/omarchy/current"].iter().map(|path| home.join(path)).find(|path| path.is_dir())
}

pub fn is_installed() -> bool {
    current_directory().is_some()
}

pub fn palette() -> Option<Palette> {
    read(&current_directory()?.join("theme"))
}

fn read(theme: &Path) -> Option<Palette> {
    #[derive(Deserialize)]
    struct Colors {
        background: String,
        foreground: String,
        accent: String,
        #[serde(default)]
        mode: String,
    }
    let colors: Colors = toml::from_str(&std::fs::read_to_string(theme.join("colors.toml")).ok()?).ok()?;
    let color = |text: &str| RGBA::parse(text).ok();
    Some(Palette {
        background: color(&colors.background)?,
        foreground: color(&colors.foreground)?,
        accent: color(&colors.accent)?,
        // Version 4 says it in the file, version 3 with an empty marker next to it.
        light: colors.mode == "light" || theme.join("light.mode").exists(),
    })
}

/// Calls back shortly after the theme changes. Keep the monitor alive to keep watching.
pub fn watch(changed: impl Fn() + 'static) -> Option<gio::FileMonitor> {
    // `omarchy-theme-set` swaps the whole theme folder and then writes `theme.name`, both in this directory.
    let monitor = gio::File::for_path(current_directory()?).monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE).ok()?;
    let pending = Rc::new(Cell::new(false));
    let changed = Rc::new(changed);
    monitor.connect_changed(move |_, _, _, _| {
        if !pending.replace(true) {
            let (pending, changed) = (pending.clone(), changed.clone());
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                pending.set(false);
                changed();
            });
        }
    });
    Some(monitor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_theme_folder() {
        let dir = std::env::temp_dir().join(format!("dromedary-omarchy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read(&dir), None);
        std::fs::write(dir.join("colors.toml"), "accent = \"#7aa2f7\"\nforeground = \"#a9b1d6\"\nbackground = \"#1a1b26\"\ncolor0 = \"#32344a\"\n").unwrap();
        let dark = read(&dir).unwrap();
        assert!(!dark.light);
        assert_eq!(dark.accent, RGBA::parse("#7aa2f7").unwrap());
        std::fs::write(dir.join("light.mode"), "").unwrap();
        assert!(read(&dir).unwrap().light);
        std::fs::remove_file(dir.join("light.mode")).unwrap();
        for (mode, light) in [("light", true), ("dark", false)] {
            let colors = format!("mode = \"{mode}\"\naccent = \"#798186\"\nbackground = \"#101315\"\nforeground = \"#cacccc\"\n");
            std::fs::write(dir.join("colors.toml"), colors).unwrap();
            assert_eq!(read(&dir).unwrap().light, light);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
